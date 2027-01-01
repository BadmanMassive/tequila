//! Hardware Variable Rate Shading (D3D12 Tier 1 / Tier 2) support primitives, gated behind `LARP_VRS_ALLOW`.
//!
//! Provides capability probing (`D3D12_FEATURE_D3D12_OPTIONS6`), validation and allocation of an `R8_UINT` shading-rate image in
//! `D3D12_BARRIER_LAYOUT_SHADING_RATE_SOURCE` matching a single-mip 2D `R32_UINT` source texture, and `ID3D12GraphicsCommandList5`
//! command-list helpers. Nothing here changes rendering unless a caller explicitly invokes it while `LARP_VRS_ALLOW` is enabled.
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_BARRIER_LAYOUT_SHADING_RATE_SOURCE, D3D12_FEATURE_DATA_D3D12_OPTIONS6, D3D12_FEATURE_D3D12_OPTIONS6,
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC1,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_SHADING_RATE,
    D3D12_SHADING_RATE_1X1, D3D12_SHADING_RATE_COMBINER, D3D12_SHADING_RATE_COMBINER_PASSTHROUGH,
    D3D12_VARIABLE_SHADING_RATE_TIER_1, D3D12_VARIABLE_SHADING_RATE_TIER_2, ID3D12Device, ID3D12Device10,
    ID3D12GraphicsCommandList, ID3D12GraphicsCommandList5, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UINT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

/// Supported hardware VRS tier reported by `D3D12_FEATURE_D3D12_OPTIONS6`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum VrsTier {
    None,
    Tier1,
    Tier2,
}

impl VrsTier {
    pub(crate) const fn from_raw(tier: i32) -> VrsTier {
        if tier >= D3D12_VARIABLE_SHADING_RATE_TIER_2.0 {
            VrsTier::Tier2
        } else if tier >= D3D12_VARIABLE_SHADING_RATE_TIER_1.0 {
            VrsTier::Tier1
        } else {
            VrsTier::None
        }
    }
}

/// Hardware VRS capabilities discovered on the selected D3D12 adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VrsSupport {
    pub(crate) tier: VrsTier,
    pub(crate) tile_size: u32,
    pub(crate) additional_rates: bool,
}

impl Default for VrsSupport {
    fn default() -> VrsSupport {
        VrsSupport { tier: VrsTier::None, tile_size: 0, additional_rates: false }
    }
}

static SUPPORT: OnceLock<VrsSupport> = OnceLock::new();

/// Queries `D3D12_FEATURE_D3D12_OPTIONS6` once for `device`, caches and logs the result.
pub(crate) fn probe(device: &ID3D12Device) -> VrsSupport {
    *SUPPORT.get_or_init(|| {
        let support = query(device);
        match support.tier {
            VrsTier::None => tracing::info!("PC renderer: variable rate shading unavailable on this adapter"),
            VrsTier::Tier1 => tracing::info!(
                "PC renderer: variable rate shading Tier 1 (additional rates: {}; opt-in LARP_VRS_ALLOW)",
                support.additional_rates
            ),
            VrsTier::Tier2 => tracing::info!(
                "PC renderer: variable rate shading Tier 2 (tile {}x{}, additional rates: {}; opt-in LARP_VRS_ALLOW)",
                support.tile_size,
                support.tile_size,
                support.additional_rates
            ),
        }
        support
    })
}

/// Cached VRS capability for the active device (returns [`VrsTier::None`] before [`probe`]).
#[allow(dead_code)]
pub(crate) fn support() -> VrsSupport {
    SUPPORT.get().copied().unwrap_or_default()
}

fn query(device: &ID3D12Device) -> VrsSupport {
    let mut opts = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
    // SAFETY: plain feature-support query into our own stack struct.
    let ok = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS6,
            (&raw mut opts).cast(),
            size_of_val(&opts) as u32,
        )
    }
    .is_ok();
    if !ok {
        return VrsSupport::default();
    }
    VrsSupport {
        tier: VrsTier::from_raw(opts.VariableShadingRateTier.0),
        tile_size: opts.ShadingRateImageTileSize,
        additional_rates: opts.AdditionalShadingRatesSupported.as_bool(),
    }
}

/// True only when the user explicitly opted in via `LARP_VRS_ALLOW`.
#[allow(dead_code)]
pub(crate) fn allowed() -> bool {
    std::env::var("LARP_VRS_ALLOW").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

/// Validates that a source `R32_UINT` shading-rate texture can map cleanly to a D3D12 `R8_UINT` shading-rate image.
#[allow(dead_code)]
pub(crate) fn validate_source(is_2d: bool, mip_levels: u16, array_size: u16, width: u64, height: u32) -> Result<(), &'static str> {
    if !is_2d {
        return Err("shading-rate source must be a 2D texture");
    }
    if mip_levels != 1 || array_size != 1 {
        return Err("shading-rate source must have 1 mip level and 1 array slice");
    }
    if width == 0 || height == 0 {
        return Err("shading-rate source dimensions must be non-zero");
    }
    Ok(())
}

/// Packs a row of `R32_UINT` shading-rate values into `R8_UINT` bytes suitable for a D3D12 shading-rate image.
///
/// Only the low 4 bits (`axis_x << 2 | axis_y`, max 16-rate encoding) are meaningful for base shading rates; invalid high bits are masked off.
/// When `additional_rates` is false, rates beyond `2x2` (`0b0101` = 5) fall back to `1x1` (`0`).
#[allow(dead_code)]
pub(crate) fn pack_rate_row(src: &[u32], additional_rates: bool, dst: &mut Vec<u8>) {
    dst.clear();
    dst.reserve(src.len());
    for &word in src {
        let code = (word & 0x0F) as u8;
        let x = (code >> 2) & 0x03;
        let y = code & 0x03;
        let valid = if additional_rates {
            x <= 2 && y <= 2
        } else {
            x <= 1 && y <= 1
        };
        dst.push(if valid { code } else { D3D12_SHADING_RATE_1X1.0 as u8 });
    }
}

/// Creates a committed `DXGI_FORMAT_R8_UINT` shading-rate image in `D3D12_BARRIER_LAYOUT_SHADING_RATE_SOURCE`.
#[allow(dead_code)]
pub(crate) fn create_shading_rate_image(device: &ID3D12Device, width: u64, height: u32) -> Result<ID3D12Resource, String> {
    validate_source(true, 1, 1, width, height).map_err(str::to_owned)?;
    let device10: ID3D12Device10 = device.cast().map_err(|e| format!("no ID3D12Device10 for shading-rate image: {e}"))?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC1 {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: plain committed resource creation using valid default heap and 2D R8_UINT descriptor.
    unsafe {
        device10.CreateCommittedResource3(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_BARRIER_LAYOUT_SHADING_RATE_SOURCE,
            None,
            None,
            None,
            &mut resource,
        )
    }
    .map_err(|e| format!("CreateCommittedResource3(R8_UINT {width}x{height} shading-rate image): {e}"))?;
    let resource = resource.ok_or_else(|| "CreateCommittedResource3 returned no shading-rate image".to_owned())?;
    let _ = unsafe { resource.SetName(windows::core::w!("shading rate image")) };
    Ok(resource)
}

/// Sets base shading rate and optional combiners on `list` when hardware Tier >= 1.
#[allow(dead_code)]
pub(crate) fn set_shading_rate(
    list: &ID3D12GraphicsCommandList,
    tier: VrsTier,
    rate: D3D12_SHADING_RATE,
    combiners: Option<[D3D12_SHADING_RATE_COMBINER; 2]>,
) -> bool {
    if tier < VrsTier::Tier1 {
        return false;
    }
    let Ok(list5) = list.cast::<ID3D12GraphicsCommandList5>() else { return false };
    let comb = if tier >= VrsTier::Tier2 {
        combiners.unwrap_or([D3D12_SHADING_RATE_COMBINER_PASSTHROUGH, D3D12_SHADING_RATE_COMBINER_PASSTHROUGH])
    } else {
        [D3D12_SHADING_RATE_COMBINER_PASSTHROUGH, D3D12_SHADING_RATE_COMBINER_PASSTHROUGH]
    };
    // SAFETY: valid command list and stack array of 2 combiners.
    unsafe { list5.RSSetShadingRate(rate, Some(comb.as_ptr())) };
    true
}

/// Binds (or clears with `None`) a shading-rate image on `list` when hardware Tier >= 2.
#[allow(dead_code)]
pub(crate) fn set_shading_rate_image(list: &ID3D12GraphicsCommandList, tier: VrsTier, image: Option<&ID3D12Resource>) -> bool {
    if tier < VrsTier::Tier2 {
        return false;
    }
    let Ok(list5) = list.cast::<ID3D12GraphicsCommandList5>() else { return false };
    // SAFETY: valid command list and optional resource kept alive by caller through execution.
    unsafe { list5.RSSetShadingRateImage(image) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_mapping_matches_d3d12_constants() {
        assert_eq!(VrsTier::from_raw(0), VrsTier::None);
        assert_eq!(VrsTier::from_raw(D3D12_VARIABLE_SHADING_RATE_TIER_1.0), VrsTier::Tier1);
        assert_eq!(VrsTier::from_raw(D3D12_VARIABLE_SHADING_RATE_TIER_2.0), VrsTier::Tier2);
    }

    #[test]
    fn validate_source_enforces_single_2d_slice() {
        assert!(validate_source(true, 1, 1, 240, 135).is_ok());
        assert!(validate_source(false, 1, 1, 240, 135).is_err());
        assert!(validate_source(true, 2, 1, 240, 135).is_err());
        assert!(validate_source(true, 1, 2, 240, 135).is_err());
        assert!(validate_source(true, 1, 1, 0, 135).is_err());
        assert!(validate_source(true, 1, 1, 240, 0).is_err());
    }

    #[test]
    fn pack_rate_row_masks_and_clamps_additional_rates() {
        // 0 = 1x1, 1 = 1x2, 4 = 2x1, 5 = 2x2, 6 = 2x4 (additional), 10 = 4x4 (additional), 3 = invalid axis, 0xFF05 = high junk bits
        let src = [0, 1, 4, 5, 6, 10, 3, 0xFF05];
        let mut dst = Vec::new();
        pack_rate_row(&src, false, &mut dst);
        assert_eq!(dst, [0, 1, 4, 5, 0, 0, 0, 5]);
        pack_rate_row(&src, true, &mut dst);
        assert_eq!(dst, [0, 1, 4, 5, 6, 10, 0, 5]);
    }
}
