//! OptiScaler v10 + `dlssg-to-xefg` + Intel XeSS Multi-Frame Generation (2x–6x) on NVIDIA, AMD, or Intel GPUs.
//! On a GeForce card OptiScaler can also leave the frames to NVIDIA DLSS, or make them with AMD FSR ([`Output`]).
//!
//! Layout placed beside the target executable (`tequila.exe` for Classic, `native/tequila_native.exe` for Native):
//!
//! - `dxgi.dll` (copy of `OptiScaler.dll` — conflict-free with Tequila's `xinput1_4.dll` / `winmm.dll` / `dinput8.dll` / `version.dll` mod proxies)
//! - `OptiScaler.ini` (NVIDIA uses `FGInput=nvngxfg`; AMD/Intel use `FGInput=upscaler` and Streamline's `dlssg` output)
//! - `OptiScaler\libxess_fg.dll` & `OptiScaler\libxell.dll` (reused from Tequila's existing `xess` runtime)
//! - `OptiScaler\custom\dlssg-to-xefg\dlssg\dlssg_to_xefg_intel_is_better.dll` (from `FakeMichau/dlssg-to-xefg`)
//! - with AMD FSR, `OptiScaler\amd_fidelityfx_*_dx12.dll` from the `fsr` runtime in the place of those three; with DLSS none of them
//! - `OptiScaler\.tequila-optiscaler-xefg.txt` (ownership marker listing every file Tequila wrote)
//!
//! Every file written by Tequila is recorded in the marker file. Player-owned `dxgi.dll`, `OptiScaler.ini`, or
//! `OptiScaler\` files are never overwritten or deleted. Turning this mode off removes every marked file and any
//! subdirectories left empty.
//!
//! `OptiScaler.ini` is shared with the player: OptiScaler's own menu (Insert, "Save ini") writes it too. The keys of
//! [`render_ini`] are Tequila's and get its values at every start; all else in the file stays ([`merge_ini`]). When the
//! mode is turned off, a file with anything of the player's is kept as `OptiScaler.saved.ini`, and is back with the mode.

use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

pub const PROXY_DLL: &str = "dxgi.dll";
pub const CONFIG_FILE: &str = "OptiScaler.ini";
/// Where the player's settings wait while the mode is off.
pub const SAVED_CONFIG: &str = "OptiScaler.saved.ini";
pub const OPTI_FOLDER: &str = "OptiScaler";
pub const MARKER_NAME: &str = ".tequila-optiscaler-xefg.txt";
pub const MARKER_HEADER: &str = "# TEQUILA-OPTISCALER-XEFG v1";
pub const XESS_FILES: [&str; 2] = ["libxess_fg.dll", "libxell.dll"];
pub const OPTI_DLL_NAME: &str = "OptiScaler.dll";
pub const PLUGIN_DLL_NAME: &str = "dlssg_to_xefg_intel_is_better.dll";
pub const PLUGIN_REL: &str = "OptiScaler/custom/dlssg-to-xefg/dlssg/dlssg_to_xefg_intel_is_better.dll";
pub const STREAMLINE_FILES: [&str; 6] = ["sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", "nvngx_dlssg.dll"];

/// AMD's files for [`Output::Fsr`], from the `fsr` runtime. OptiScaler looks for them in its own folder (`OptiDllPath`).
pub const FSR_FILES: [&str; 2] = ["amd_fidelityfx_loader_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll"];

/// OptiScaler-F5 (janblade/OptiScaler-F5-DLSSNR-Multipass): OptiScaler v10 with DLSS 5 Neural Rendering. Same settings file,
/// same plugins; it looks for its forwarder and NVIDIA's model beside itself.
pub const F5_RUNTIME_FOLDER: &str = "optiscaler-f5";
pub const F5_FORWARDER: &str = "nvngx.dll_dlssnr.dll";
pub const F5_MODEL: &str = "nvngx_dlssnr.dll";
const F5_FILES: [&str; 2] = [F5_FORWARDER, F5_MODEL];
const F5_SECTION: &str = "DlssNr";
/// What its first start has: on, and before the upscaler, as its guide says to begin. From then on its own menu decides.
const F5_INI: &str = "[DlssNr]\r\nEnabled=true\r\nRunBeforeSR=true\r\n";

pub const MIN_MULTIPLIER: u32 = 2;
pub const MAX_MULTIPLIER: u32 = 6;
pub const DEFAULT_MULTIPLIER: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The game's native DLSS FG request is the input. This also supports NVIDIA RTX 20/30 through MFG-Unlocker.
    NvidiaNative,
    /// Use the upscaler as the input and Streamline DLSSG as the output for AMD and Intel GPUs.
    CrossVendor,
}

pub const fn route_for_vendor(vendor_id: Option<u32>) -> Option<Route> {
    match vendor_id {
        Some(0x10de) => Some(Route::NvidiaNative),
        Some(0x1002 | 0x8086) => Some(Route::CrossVendor),
        _ => None,
    }
}

impl Route {
    /// Whether the native engine keeps its own Streamline. On GeForce OptiScaler gives the multiplier to what the engine
    /// asks of Streamline (`OverrideInterpolationCount`) and to nothing else: a game that asks NGX itself stays at its
    /// own 2x–4x. On AMD and Intel OptiScaler brings a Streamline of its own.
    pub const fn engine_streamline(self) -> bool {
        matches!(self, Self::NvidiaNative)
    }
}

/// What makes the frames behind OptiScaler (the launch option `optiscalerFgOutput`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Output {
    /// Intel XeSS through `dlssg-to-xefg`: on every card, 2x–6x.
    #[default]
    Xess,
    /// Intel XeSS by OptiScaler itself, from what the engine gives Streamline (`FGInput=dlssg`, `FGOutput=xefg`): without
    /// `dlssg-to-xefg` and without NVIDIA's generator. 2x–6x, with OptiScaler-F5 only.
    Xefg,
    /// NVIDIA's own, which OptiScaler only hands on, with its multiplier in the place of the game's.
    Dlss,
    /// AMD FSR: one frame for each of the game's.
    Fsr,
}

impl Output {
    pub const ALL: [Self; 4] = [Self::Xess, Self::Xefg, Self::Dlss, Self::Fsr];

    /// As the config and `LARP_OPTISCALER_FG` have it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Xess => "xess",
            Self::Xefg => "xefg",
            Self::Dlss => "dlss",
            Self::Fsr => "fsr",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Xess => "Intel XeSS FG",
            Self::Xefg => "Intel XeSS FG (Streamline)",
            Self::Dlss => "NVIDIA DLSS FG",
            Self::Fsr => "AMD FSR FG",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|output| output.name() == name)
    }

    /// Whether a start can have it. On AMD and Intel only XeSS: DLSS makes none there, and OptiScaler's way to FSR from the
    /// upscaler's input needs its Hudfix, which is not set up here. DLSS makes none on an RTX 20 or 30 either.
    /// OptiScaler v10 has no more than Intel's own 2x on a GeForce with `xefg`; OptiScaler-F5 can lift that.
    /// The same question as `optiscalerOutputs` in launcher/src/frame-gen.js.
    pub fn works(self, route: Route, gpu: Option<&str>, f5: bool) -> bool {
        match self {
            Self::Xess => true,
            Self::Xefg => route == Route::NvidiaNative && f5,
            Self::Fsr => route == Route::NvidiaNative,
            Self::Dlss => route == Route::NvidiaNative && !gpu.is_some_and(|gpu| ["RTX 20", "RTX 30", "GTX"].iter().any(|old| gpu.contains(old))),
        }
    }

    /// The one a start takes: XeSS where the chosen one does not work.
    pub fn of(name: &str, route: Route, gpu: Option<&str>, f5: bool) -> Self {
        Self::named(name).filter(|output| output.works(route, gpu, f5)).unwrap_or_default()
    }

    /// The highest multiplier. DLSS: what the driver says of an RTX 50 is not known here, and OptiScaler comes down to it.
    pub fn most(self, gpu: Option<&str>) -> u32 {
        match self {
            Self::Xess | Self::Xefg => MAX_MULTIPLIER,
            Self::Fsr => 2,
            Self::Dlss => if gpu.is_some_and(|gpu| gpu.contains("RTX 40")) { 2 } else { MAX_MULTIPLIER },
        }
    }

    /// What OptiScaler calls it (`FGNvngxReplacement`).
    const fn replacement(self) -> &'static str {
        match self {
            Self::Xess => "dlssg-to-xefg",
            // (With `xefg` nothing stands in for NVIDIA's library: it is not asked.)
            Self::Xefg | Self::Dlss => "None",
            Self::Fsr => "FFX",
        }
    }
}

/// Whether a multiplier is in the supported 2x–6x range.
pub const fn valid_multiplier(multiplier: u32) -> bool {
    multiplier >= MIN_MULTIPLIER && multiplier <= MAX_MULTIPLIER
}

/// Verified source paths from Tequila's runtime directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    pub optiscaler_dll: PathBuf,
    pub maker: Maker,
    pub streamline_dir: Option<PathBuf>,
    pub route: Route,
    /// With OptiScaler-F5: its forwarder and the model. `optiscaler_dll` is F5's then.
    pub f5: Option<F5Files>,
}

/// The files that make the frames, for each [`Output`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Maker {
    Xess { plugin_dll: PathBuf, xess_dir: PathBuf },
    Xefg { xess_dir: PathBuf },
    /// The engine brings NVIDIA's itself.
    Dlss,
    Fsr { dir: PathBuf },
}

impl Maker {
    pub const fn output(&self) -> Output {
        match self {
            Self::Xess { .. } => Output::Xess,
            Self::Xefg { .. } => Output::Xefg,
            Self::Dlss => Output::Dlss,
            Self::Fsr { .. } => Output::Fsr,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct F5Files {
    pub forwarder: PathBuf,
    pub model: PathBuf,
}

fn find_file(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|path| path.is_file())
}

fn has_xess_pair(dir: &Path) -> bool {
    XESS_FILES.iter().all(|name| dir.join(name).is_file())
}

/// Runtime cache folder name for `OptiScaler.dll` (kept distinct from `OptiScaler\` because Windows is case-insensitive).
pub const OPTI_RUNTIME_FOLDER: &str = "optiscaler-runtime";

/// Locates `OptiScaler.dll` and what `output` needs: for XeSS `dlssg_to_xefg_intel_is_better.dll` and the `libxess_fg.dll` +
/// `libxell.dll` pair, for FSR AMD's files.
pub fn find_sources(root: &Path, game_dir: &Path, route: Route, output: Output) -> Option<Sources> {
    let optiscaler_dll = find_file([
        root.join(OPTI_RUNTIME_FOLDER).join(OPTI_DLL_NAME),
        game_dir.join("bin").join(OPTI_RUNTIME_FOLDER).join(OPTI_DLL_NAME),
    ])?;
    let maker = find_maker(root, game_dir, output)?;
    let streamline_dir = if route == Route::CrossVendor {
        find_streamline(root, game_dir)
    } else {
        None
    };
    if route == Route::CrossVendor && streamline_dir.is_none() {
        return None;
    }
    Some(Sources {
        optiscaler_dll,
        maker,
        streamline_dir,
        route,
        f5: None,
    })
}

/// The same with OptiScaler-F5 in OptiScaler's place. NVIDIA's signed model runs on RTX 50 alone; the other one on all.
pub fn find_f5_sources(root: &Path, game_dir: &Path, route: Route, rtx50: bool, output: Output) -> Option<Sources> {
    if route != Route::NvidiaNative {
        return None;
    }
    let places = |folder: &str, name: &str| [root.join(folder).join(name), game_dir.join("bin").join(folder).join(name)];
    let optiscaler_dll = find_file(places(F5_RUNTIME_FOLDER, OPTI_DLL_NAME))?;
    let forwarder = find_file(places(F5_RUNTIME_FOLDER, F5_FORWARDER))?;
    let signed = if rtx50 { find_file(places("dlss", F5_MODEL)) } else { None };
    let model = signed.or_else(|| find_file(places("dlss-nr-compat", F5_MODEL)))?;
    let maker = find_maker(root, game_dir, output)?;
    Some(Sources { optiscaler_dll, maker, streamline_dir: None, route, f5: Some(F5Files { forwarder, model }) })
}

fn find_maker(root: &Path, game_dir: &Path, output: Output) -> Option<Maker> {
    Some(match output {
        Output::Xess => {
            let (plugin_dll, xess_dir) = find_plugin_and_xess(root, game_dir)?;
            Maker::Xess { plugin_dll, xess_dir }
        }
        // (What OptiScaler takes in comes from the engine's Streamline alone.)
        Output::Xefg => {
            find_streamline(root, game_dir)?;
            Maker::Xefg { xess_dir: find_xess(root, game_dir)? }
        }
        Output::Dlss => Maker::Dlss,
        Output::Fsr => Maker::Fsr {
            dir: [root.join("fsr"), game_dir.join("bin").join("fsr")]
                .into_iter()
                .find(|dir| FSR_FILES.iter().all(|name| dir.join(name).is_file()))?,
        },
    })
}

fn find_plugin_and_xess(root: &Path, game_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let plugin_dll = find_file([
        root.join("dlssg-to-xefg").join(PLUGIN_DLL_NAME),
        game_dir.join("bin").join("dlssg-to-xefg").join(PLUGIN_DLL_NAME),
    ])?;
    Some((plugin_dll, find_xess(root, game_dir)?))
}

fn find_xess(root: &Path, game_dir: &Path) -> Option<PathBuf> {
    [root.join("xess"), game_dir.join("bin").join("xess")].into_iter().find(|dir| has_xess_pair(dir))
}

fn find_streamline(root: &Path, game_dir: &Path) -> Option<PathBuf> {
    [root.join("streamline"), game_dir.join("bin").join("streamline")]
        .into_iter()
        .find(|dir| STREAMLINE_FILES.iter().all(|name| dir.join(name).is_file()))
}

/// Resolves the relative path from `target_dir` to Tequila's `dlss` folder (`..\dlss` for `native\`, `.\dlss` for root).
pub fn dlss_rel_path(target_dir: &Path) -> &'static str {
    if target_dir.join("dlss").is_dir() {
        ".\\dlss"
    } else if target_dir.parent().is_some_and(|p| p.join("dlss").is_dir())
        || target_dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("native"))
    {
        "..\\dlss"
    } else {
        ".\\dlss"
    }
}

/// Generates `OptiScaler.ini` for OptiScaler v10 at the requested multiplier (2x–6x; FSR has 2x only), with what makes the
/// frames: `dlssg-to-xefg`, or on a GeForce card also DLSS or FSR.
/// Points `NvngxDlssPath` / `NvngxFeaturePath` at Tequila's `dlss` folder so OptiScaler keeps DLSS SR + RR
/// active instead of falling back to FSR 2.1.2 when `nvngx_dlss.dll` is not beside `dxgi.dll`.
pub fn render_ini(multiplier: u32, dlss_rel: &str, route: Route, output: Output) -> String {
    // (On AMD and Intel there is XeSS alone: `Output::works`.)
    let maker = if route == Route::CrossVendor { Output::Xess } else { output };
    let clamped = multiplier.clamp(MIN_MULTIPLIER, maker.most(None));
    let interp = clamped - 1;
    let (upscaler, rr, input, output) = match route {
        Route::NvidiaNative if maker == Output::Xefg => ("dlss", "dlssd", "dlssg", "xefg"),
        Route::NvidiaNative => ("dlss", "dlssd", "nvngxfg", "auto"),
        Route::CrossVendor => ("xess", "auto", "upscaler", "dlssg"),
    };
    let (upscaler, rr) = (format!("Dx12Upscaler={upscaler}"), format!("RRUpscaler={rr}"));
    let (input, output) = (format!("FGInput={input}"), format!("FGOutput={output}"));
    let replacement = format!("FGNvngxReplacement={}", maker.replacement());
    let (count, override_count) = (format!("InterpolationCount={interp}"), format!("OverrideInterpolationCount={interp}"));
    let (dlss_path, feature_path) = (format!("NvngxDlssPath={dlss_rel}"), format!("NvngxFeaturePath={dlss_rel}"));
    let about = match maker {
        Output::Xess => "; Written by TEQUILA for OptiScaler + dlssg-to-xefg Multi-Frame Generation.",
        Output::Xefg => "; Written by TEQUILA for OptiScaler with Streamline input and Intel XeSS Frame Generation.",
        Output::Dlss => "; Written by TEQUILA for OptiScaler with NVIDIA DLSS Frame Generation.",
        Output::Fsr => "; Written by TEQUILA for OptiScaler with AMD FSR Frame Generation.",
    };
    let libraries: &[&str] = match maker {
        Output::Xess | Output::Xefg => &["XeFGPath=.\\OptiScaler\\libxess_fg.dll", "XeLLPath=.\\OptiScaler\\libxell.dll", ""],
        Output::Dlss | Output::Fsr => &[""],
    };
    let mut lines = vec![
        about,
        "; Turning this mode off in the launcher removes these files and restores the folder.",
        "[Upscalers]",
        &upscaler,
        &rr,
        "",
        "[DLSS]",
        "Enabled=true",
        "",
        "[FrameGen]",
        // (`auto` follows the game there: on and off, and the count it asks Streamline for, in whose place OptiScaler puts
        // `[DLSSG] OverrideInterpolationCount`. `true` would go on while the game has it off.)
        if maker == Output::Xefg { "Enabled=auto" } else { "Enabled=true" },
        &input,
        &output,
        &replacement,
        "",
        "[DLSSG]",
        &count,
        &override_count,
        "",
        "[XeFG]",
        &count,
        &override_count,
        "",
        "[Spoofing]",
        "Dxgi=false",
        // (DLSS needs the real thing: told that Windows' GPU scheduling is on where it is off, it would fail later.)
        if maker == Output::Dlss { "SpoofHAGS=false" } else { "SpoofHAGS=true" },
        "",
        "[Libraries]",
        "OptiDllPath=.\\OptiScaler",
        &dlss_path,
        &feature_path,
    ];
    lines.extend(libraries);
    if maker == Output::Xefg {
        // (Intel's library has 2x on a GeForce by itself. OptiScaler-F5's switch for more than that.)
        lines.extend(["[MFGUnlock]", "XeFG=true", ""]);
    }
    lines.extend(["[Log]", "LogToFile=true", "LogLevel=2", "SingleFile=true", ""]);
    lines.join("\r\n")
}

/// A line without the byte order mark a file can begin with (three characters here, see [`read_ini`]).
fn bare(line: &str) -> &str {
    line.trim_start_matches("\u{EF}\u{BB}\u{BF}").trim()
}

/// A line's key and value. None: a section, a comment or nothing. (OptiScaler's reader has no comments behind a value.)
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = bare(line);
    if line.starts_with([';', '#', '[']) {
        return None;
    }
    line.split_once('=').map(|(key, value)| (key.trim(), value.trim()))
}

fn section(line: &str) -> Option<&str> {
    bare(line).strip_prefix('[')?.split_once(']').map(|(name, _)| name.trim())
}

/// Every entry of an ini file with its section.
fn entries(text: &str) -> Vec<(&str, &str, &str)> {
    let mut at = "";
    let mut all = Vec::new();
    for line in text.lines() {
        if let Some(name) = section(line) {
            at = name;
        } else if let Some((key, value)) = entry(line) {
            all.push((at, key, value));
        }
    }
    all
}

/// `current` with the entries of `ours` in it: a value that differs is replaced where it stands, an entry that is not
/// there goes to the end of its section. Other keys, sections, comments, the order and the line ends stay.
///
/// The count is written with OptiScaler's Dynamic MFG on (`[DLSSG] OverrideForceDMFG=true`) as well: OptiScaler does not
/// look at it while that works, and where the card has no Dynamic MFG an old count would be the one that counts.
fn merge_ini(current: &str, ours: &str) -> String {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let eol = if current.contains('\n') && !current.contains("\r\n") { "\n" } else { "\r\n" };
    let wanted = entries(ours);
    let mut there = vec![false; wanted.len()];
    let mut lines: Vec<String> = current.split_inclusive('\n').map(str::to_owned).collect();
    // Each section, and the place behind its last line that is not empty.
    let mut ends: Vec<(String, usize)> = Vec::new();
    let mut at = String::new();
    for (i, line) in lines.iter_mut().enumerate() {
        if let Some(name) = section(line) {
            at = name.to_owned();
            ends.push((at.clone(), i + 1));
        } else if let (false, Some(end)) = (line.trim().is_empty(), ends.last_mut()) {
            end.1 = i + 1;
        }
        let Some((key, value)) = entry(line) else { continue };
        let Some(n) = wanted.iter().position(|(section, name, _)| same(section, &at) && same(name, key)) else { continue };
        there[n] = true;
        if same(value, wanted[n].2) {
            continue;
        }
        let from = line.find('=').expect("an entry has one") + 1;
        let from = from + line[from..].len() - line[from..].trim_start_matches([' ', '\t']).len();
        let end = line.trim_end_matches(['\r', '\n']).len();
        *line = format!("{}{}{}", &line[..from], wanted[n].2, &line[end..]);
    }
    let missing = |name: &str| {
        let lacks = wanted.iter().zip(&there).filter(|((section, ..), there)| !**there && same(section, name));
        lacks.map(|((_, key, value), _)| format!("{key}={value}{eol}")).collect::<String>()
    };
    if let Some(last) = lines.last_mut().filter(|line| !line.ends_with('\n')) {
        last.push_str(eol);
    }
    let mut new = Vec::new();
    for (name, ..) in &wanted {
        if new.contains(name) {
            continue;
        }
        new.push(*name);
        let add = missing(name);
        if add.is_empty() {
            continue;
        }
        if let Some(i) = ends.iter().position(|(section, _)| same(section, name)) {
            // (Behind the line, so that the places of the others stay right.)
            lines[ends[i].1 - 1].push_str(&add);
        } else {
            let gap = if lines.last().is_none_or(|line| line.trim().is_empty()) { "" } else { eol };
            lines.push(format!("{gap}[{name}]{eol}{add}"));
        }
    }
    lines.concat()
}

/// Whether `text` is as Tequila writes it, with nothing of the player's.
fn untouched(text: &str) -> bool {
    (MIN_MULTIPLIER..=MAX_MULTIPLIER).any(|n| {
        [".\\dlss", "..\\dlss"].iter().any(|dlss| {
            let nvidia = Output::ALL.map(|output| (Route::NvidiaNative, output));
            nvidia.into_iter().chain([(Route::CrossVendor, Output::Xess)]).any(|(route, output)| {
                let ours = render_ini(n, dlss, route, output);
                text == ours || text == merge_ini(&ours, F5_INI)
            })
        })
    })
}

/// The settings file in `target_dir`, a character for each byte: a player's path in the PC's own code page is not
/// UTF-8 and has to stay as it is. None: there is none.
fn read_ini(path: &Path) -> Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes.into_iter().map(char::from).collect())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

/// `OptiScaler.ini` has Tequila's values, and keeps what else the player has in it.
/// With `f5` a file that says nothing of Neural Rendering yet gets [`F5_INI`]; an answer that is there stays, `auto` too.
fn update_ini(target_dir: &Path, multiplier: u32, route: Route, output: Output, f5: bool) -> Result<()> {
    let (path, saved) = (target_dir.join(CONFIG_FILE), target_dir.join(SAVED_CONFIG));
    if !path.exists() && saved.is_file() {
        fs::rename(&saved, &path).with_context(|| format!("Restoring {}", path.display()))?;
    }
    let ours = render_ini(multiplier, dlss_rel_path(target_dir), route, output);
    let current = read_ini(&path)?;
    // What `xefg` switched on goes with it: beside `dlssg-to-xefg` two would change Intel's library.
    let left = current
        .as_deref()
        .filter(|text| output != Output::Xefg && output_in(text) == Output::Xefg && !untouched(text))
        .map(|text| merge_ini(text, "[MFGUnlock]\r\nXeFG=auto\r\n"));
    let new = match left.as_deref().or(current.as_deref()) {
        // Not a text (a write cut short, UTF-16): OptiScaler could not read it either. It is put aside.
        Some(text) if text.contains('\0') => {
            fs::rename(&path, &saved).with_context(|| format!("Putting {} aside", path.display()))?;
            ours
        }
        Some(text) if !text.trim().is_empty() && !untouched(text) => merge_ini(text, &ours),
        _ => ours,
    };
    let asked = entries(&new).iter().any(|(at, key, _)| at.eq_ignore_ascii_case(F5_SECTION) && key.eq_ignore_ascii_case("Enabled"));
    let new = if f5 && !asked { merge_ini(&new, F5_INI) } else { new };
    if current.as_deref() != Some(new.as_str()) {
        // (Each character is one byte: Tequila's own text is ASCII.)
        atomic_write(&path, &new.chars().map(|c| c as u8).collect::<Vec<_>>())?;
    }
    Ok(())
}

/// The settings the next start in `dir` will have, and their text: the file in use, or the one that waits for the mode.
pub fn settings_file(dir: &Path) -> (PathBuf, Option<String>) {
    let (path, saved) = (dir.join(CONFIG_FILE), dir.join(SAVED_CONFIG));
    let path = if path.is_file() { path } else { saved };
    let text = read_ini(&path).unwrap_or_default();
    (path, text)
}

/// An entry's value, if it is not left to OptiScaler (`auto`).
pub fn value(text: &str, at: &str, key: &str) -> Option<String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let found = entries(text).into_iter().rfind(|(section, name, _)| same(section, at) && same(name, key))?.2;
    (!found.is_empty() && !same(found, "auto")).then(|| found.to_owned())
}

/// Sets one entry of the player's part of the settings. While the mode is off that is the file which waits for it.
pub fn set_value(dir: &Path, at: &str, key: &str, value: &str) -> Result<()> {
    let (path, text) = settings_file(dir);
    let ours = path.ends_with(SAVED_CONFIG)
        || read_marker(dir)?.is_some_and(|files| files.iter().any(|file| file.eq_ignore_ascii_case(CONFIG_FILE)));
    ensure!(ours, "{} belongs to an OptiScaler that Tequila did not set up", path.display());
    let current = text.unwrap_or_default();
    ensure!(!current.contains('\0'), "{} is not a text", path.display());
    let new = merge_ini(&current, &format!("[{at}]\r\n{key}={value}\r\n"));
    if new != current {
        atomic_write(&path, &new.chars().map(|c| c as u8).collect::<Vec<_>>())?;
    }
    Ok(())
}

/// Brings the settings of an OptiScaler that Tequila set up in `target_dir` before up to date, when the parts to install
/// it again are not all there: the files from last time load with the game all the same. What makes the frames stays too: it
/// is what those files are for.
pub fn refresh_ini(target_dir: &Path, multiplier: u32, route: Route) -> Result<()> {
    let ours = read_marker(target_dir)?.is_some_and(|files| files.iter().any(|file| file.eq_ignore_ascii_case(CONFIG_FILE)));
    if !ours || !target_dir.join(PROXY_DLL).is_file() {
        return Ok(());
    }
    let text = read_ini(&target_dir.join(CONFIG_FILE))?.unwrap_or_default();
    update_ini(target_dir, multiplier, route, output_in(&text), false)
}

/// What a settings file has for the frames.
fn output_in(text: &str) -> Output {
    if value(text, "FrameGen", "FGOutput").is_some_and(|output| output.eq_ignore_ascii_case("xefg")) {
        return Output::Xefg;
    }
    let said = value(text, "FrameGen", "FGNvngxReplacement").unwrap_or_default();
    [Output::Xess, Output::Dlss, Output::Fsr].into_iter().find(|output| output.replacement().eq_ignore_ascii_case(&said)).unwrap_or_default()
}

fn marker_path(target_dir: &Path) -> PathBuf {
    target_dir.join(OPTI_FOLDER).join(MARKER_NAME)
}

fn is_safe_rel(rel: &str) -> bool {
    let path = Path::new(rel);
    !rel.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn read_marker(target_dir: &Path) -> Result<Option<Vec<String>>> {
    let path = marker_path(target_dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
    };
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some(MARKER_HEADER) {
        return Ok(None);
    }
    let files = lines
        .map(str::trim)
        .filter(|line| !line.is_empty() && is_safe_rel(line))
        .map(str::to_owned)
        .collect();
    Ok(Some(files))
}

fn write_marker(target_dir: &Path, files: &[&str]) -> Result<()> {
    let mut text = String::from(MARKER_HEADER);
    text.push_str("\r\n");
    for rel in files {
        text.push_str(rel);
        text.push_str("\r\n");
    }
    atomic_write(&marker_path(target_dir), text.as_bytes())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Path has no parent directory")?;
    fs::create_dir_all(dir)?;
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.persist(path)
        .with_context(|| format!("Writing {}", path.display()))?;
    Ok(())
}

fn same_file_bytes(a: &Path, b: &Path) -> bool {
    let len = |path: &Path| fs::metadata(path).map(|m| m.len()).ok();
    len(a).is_some()
        && len(a) == len(b)
        && matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// The model beside OptiScaler-F5. It has hundreds of MB: a second name for the same file where the drive can do that,
/// else a copy. One with the same size and time is taken to be it, without reading both at every start.
fn place_model(from: &Path, to: &Path) -> Result<()> {
    let about = |path: &Path| fs::metadata(path).and_then(|m| Ok((m.len(), m.modified()?)));
    let source = about(from).with_context(|| format!("Reading {}", from.display()))?;
    if about(to).is_ok_and(|there| there == source) {
        return Ok(());
    }
    remove_if_exists(to)?;
    if fs::hard_link(from, to).is_err() {
        fs::copy(from, to).with_context(|| format!("Writing {}", to.display()))?;
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("Removing {}", path.display())),
    }
}

/// Relative paths Tequila manages inside `target_dir`.
const MANAGED_FILES: [&str; 11] = [
    PROXY_DLL,
    CONFIG_FILE,
    "OptiScaler/libxess_fg.dll",
    "OptiScaler/libxell.dll",
    PLUGIN_REL,
    "OptiScaler/streamline/sl.interposer.dll",
    "OptiScaler/streamline/sl.common.dll",
    "OptiScaler/streamline/sl.dlss_g.dll",
    "OptiScaler/streamline/sl.reflex.dll",
    "OptiScaler/streamline/sl.pcl.dll",
    "OptiScaler/streamline/nvngx_dlssg.dll",
];

/// Of those, the ones only [`Output::Xess`] has, and [`Output::Xefg`] the first two of them.
const XESS_OWN: [&str; 3] = ["OptiScaler/libxess_fg.dll", "OptiScaler/libxell.dll", PLUGIN_REL];
/// [`FSR_FILES`] where OptiScaler looks for them. Only with [`Output::Fsr`].
const FSR_OWN: [&str; 2] = ["OptiScaler/amd_fidelityfx_loader_dx12.dll", "OptiScaler/amd_fidelityfx_framegeneration_dx12.dll"];

/// Empty subdirectories removed bottom-up on cleanup.
const MANAGED_DIRS: [&str; 5] = [
    "OptiScaler/streamline",
    "OptiScaler/custom/dlssg-to-xefg/dlssg",
    "OptiScaler/custom/dlssg-to-xefg",
    "OptiScaler/custom",
    OPTI_FOLDER,
];

/// Installs or updates OptiScaler + what makes its frames + `OptiScaler.ini` in `target_dir`.
///
/// Refuses to overwrite any existing managed file that was not previously recorded in Tequila's marker file,
/// protecting player-owned OptiScaler or proxy installations.
pub fn install(target_dir: &Path, sources: &Sources, multiplier: u32) -> Result<()> {
    ensure!(
        valid_multiplier(multiplier),
        "OptiScaler XeFG multiplier must be between {MIN_MULTIPLIER}x and {MAX_MULTIPLIER}x (got {multiplier}x)"
    );
    ensure!(
        sources.optiscaler_dll.is_file(),
        "Missing {}",
        sources.optiscaler_dll.display()
    );
    match &sources.maker {
        Maker::Xess { plugin_dll, xess_dir } => {
            ensure!(plugin_dll.is_file(), "Missing {}", plugin_dll.display());
            ensure!(has_xess_pair(xess_dir), "{} is missing {} or {}", xess_dir.display(), XESS_FILES[0], XESS_FILES[1]);
        }
        Maker::Xefg { xess_dir } => {
            ensure!(has_xess_pair(xess_dir), "{} is missing {} or {}", xess_dir.display(), XESS_FILES[0], XESS_FILES[1]);
        }
        Maker::Fsr { dir } => {
            ensure!(FSR_FILES.iter().all(|name| dir.join(name).is_file()), "{} is missing {} or {}", dir.display(), FSR_FILES[0], FSR_FILES[1]);
        }
        Maker::Dlss => {}
    }
    let output = sources.maker.output();
    ensure!(output.works(sources.route, None, sources.f5.is_some()), "OptiScaler makes no frames with {} on this card", output.label());
    if sources.route == Route::CrossVendor {
        ensure!(
            sources.streamline_dir.as_ref().is_some_and(|dir| STREAMLINE_FILES.iter().all(|name| dir.join(name).is_file())),
            "Cross-vendor XeFG requires the complete NVIDIA Streamline runtime"
        );
    }

    let owned = read_marker(target_dir)?.unwrap_or_default();
    let is_owned = |rel: &str| owned.iter().any(|entry| entry.eq_ignore_ascii_case(rel));
    let f5_files: &[&str] = if sources.f5.is_some() { &F5_FILES } else { &[] };
    let fsr_files: &[&str] = if output == Output::Fsr { &FSR_OWN } else { &[] };
    let managed: Vec<&str> = MANAGED_FILES
        .iter()
        .filter(|rel| match output {
            Output::Xess => true,
            Output::Xefg => **rel != PLUGIN_REL,
            Output::Dlss | Output::Fsr => !XESS_OWN.contains(rel),
        })
        .chain(fsr_files)
        .chain(f5_files)
        .copied()
        .collect();
    for &rel in &managed {
        let dest = target_dir.join(rel);
        if dest.exists() && !is_owned(rel) {
            anyhow::bail!(
                "Preserving existing player-owned file {} (not managed by Tequila)",
                dest.display()
            );
        }
    }

    // (Back from OptiScaler-F5, or from another maker of the frames: only what was put there for it.)
    for rel in F5_FILES.into_iter().chain(XESS_OWN).chain(FSR_OWN).filter(|rel| is_owned(rel) && !managed.contains(rel)) {
        remove_if_exists(&target_dir.join(rel))?;
    }
    for rel in MANAGED_DIRS {
        let _ = fs::remove_dir(target_dir.join(rel));
    }
    // Write the ownership marker first so a partial install can always be cleanly rolled back.
    write_marker(target_dir, &managed)?;

    let mut copies = vec![(sources.optiscaler_dll.clone(), PROXY_DLL)];
    match &sources.maker {
        Maker::Xess { plugin_dll, xess_dir } => copies.extend([
            (xess_dir.join(XESS_FILES[0]), XESS_OWN[0]),
            (xess_dir.join(XESS_FILES[1]), XESS_OWN[1]),
            (plugin_dll.clone(), PLUGIN_REL),
        ]),
        Maker::Xefg { xess_dir } => copies.extend(XESS_FILES.iter().zip(XESS_OWN).map(|(name, rel)| (xess_dir.join(name), rel))),
        Maker::Fsr { dir } => copies.extend(FSR_FILES.iter().zip(FSR_OWN).map(|(name, rel)| (dir.join(name), rel))),
        Maker::Dlss => {}
    }
    for (from, rel) in &copies {
        let to = target_dir.join(rel);
        if !same_file_bytes(from, &to) {
            atomic_write(&to, &fs::read(from).with_context(|| format!("Reading {}", from.display()))?)?;
        }
    }

    if let Some(streamline_dir) = &sources.streamline_dir {
        for name in STREAMLINE_FILES {
            let rel = format!("OptiScaler/streamline/{name}");
            let from = streamline_dir.join(name);
            let to = target_dir.join(&rel);
            if !same_file_bytes(&from, &to) {
                atomic_write(&to, &fs::read(&from).with_context(|| format!("Reading {}", from.display()))?)?;
            }
        }
    }

    if let Some(f5) = &sources.f5 {
        let to = target_dir.join(F5_FORWARDER);
        if !same_file_bytes(&f5.forwarder, &to) {
            atomic_write(&to, &fs::read(&f5.forwarder).with_context(|| format!("Reading {}", f5.forwarder.display()))?)?;
        }
        place_model(&f5.model, &target_dir.join(F5_MODEL))?;
    }

    update_ini(target_dir, multiplier, sources.route, output, sources.f5.is_some())
}

/// Removes every file listed in Tequila's marker file inside `target_dir`, the marker itself, and any empty
/// subdirectories created for OptiScaler. Does nothing when no Tequila marker is present. An `OptiScaler.ini` with
/// anything of the player's in it becomes [`SAVED_CONFIG`] instead.
///
/// Every file is tried even when one cannot be removed. The error names all that stayed, and the marker is
/// kept so that a later cleanup tries them again.
pub fn cleanup(target_dir: &Path) -> Result<()> {
    let Some(owned) = read_marker(target_dir)? else {
        return Ok(());
    };
    let mut failures: Vec<String> = Vec::new();
    for rel in &owned {
        let path = target_dir.join(rel);
        let outcome = if rel.eq_ignore_ascii_case(CONFIG_FILE) {
            match read_ini(&path) {
                Ok(Some(text)) if !text.trim().is_empty() && !untouched(&text) => {
                    fs::rename(&path, target_dir.join(SAVED_CONFIG))
                        .with_context(|| format!("Keeping {}", path.display()))
                }
                Ok(_) => remove_if_exists(&path),
                Err(error) => Err(error),
            }
        } else {
            remove_if_exists(&path)
        };
        if let Err(error) = outcome {
            failures.push(format!("{error:#}"));
        }
    }
    if failures.is_empty()
        && let Err(error) = remove_if_exists(&marker_path(target_dir))
    {
        failures.push(format!("{error:#}"));
    }
    for rel in MANAGED_DIRS {
        // Only removes the directory when completely empty so player files stay intact.
        let _ = fs::remove_dir(target_dir.join(rel));
    }
    ensure!(
        failures.is_empty(),
        "Could not remove {} OptiScaler file(s), so OptiScaler may still load. Close the game and try again. {}",
        failures.len(),
        failures.join("; ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_owned()];
        while let Some(folder) = stack.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push((path.strip_prefix(dir).unwrap().to_owned(), fs::read(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        target: PathBuf,
        sources: Sources,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            let target = temp.path().join("native");
            fs::create_dir_all(root.join(OPTI_RUNTIME_FOLDER)).unwrap();
            fs::create_dir_all(root.join("dlssg-to-xefg")).unwrap();
            fs::create_dir_all(root.join("xess")).unwrap();
            fs::create_dir_all(&target).unwrap();
            let optiscaler_dll = root.join(OPTI_RUNTIME_FOLDER).join(OPTI_DLL_NAME);
            let plugin_dll = root.join("dlssg-to-xefg").join(PLUGIN_DLL_NAME);
            let xess_dir = root.join("xess");
            fs::write(&optiscaler_dll, b"optiscaler-v10").unwrap();
            fs::write(&plugin_dll, b"dlssg-to-xefg-b34").unwrap();
            fs::write(xess_dir.join("libxess_fg.dll"), b"xess-fg").unwrap();
            fs::write(xess_dir.join("libxell.dll"), b"xell").unwrap();
            Self {
                _temp: temp,
                root,
                target,
                sources: Sources {
                    optiscaler_dll,
                    maker: Maker::Xess { plugin_dll, xess_dir },
                    streamline_dir: None,
                    route: Route::NvidiaNative,
                    f5: None,
                },
            }
        }
    }

    #[test]
    fn render_ini_writes_expected_keys_for_2x_through_6x() {
        for mult in 2..=6u32 {
            let interp = mult - 1;
            let ini = render_ini(mult, "..\\dlss", Route::NvidiaNative, Output::Xess);
            assert!(ini.contains("[Upscalers]\r\nDx12Upscaler=dlss\r\nRRUpscaler=dlssd\r\n"), "{ini}");
            assert!(ini.contains("[DLSS]\r\nEnabled=true\r\n"), "{ini}");
            assert!(ini.contains("[FrameGen]\r\nEnabled=true\r\nFGInput=nvngxfg\r\nFGOutput=auto\r\nFGNvngxReplacement=dlssg-to-xefg\r\n"), "{ini}");
            assert!(ini.contains(&format!("[DLSSG]\r\nInterpolationCount={interp}\r\nOverrideInterpolationCount={interp}\r\n")), "{ini}");
            assert!(ini.contains(&format!("[XeFG]\r\nInterpolationCount={interp}\r\nOverrideInterpolationCount={interp}\r\n")), "{ini}");
            assert!(ini.contains("[Spoofing]\r\nDxgi=false\r\nSpoofHAGS=true\r\n"), "{ini}");
            assert!(ini.contains("OptiDllPath=.\\OptiScaler\r\n"), "{ini}");
            assert!(ini.contains("NvngxDlssPath=..\\dlss\r\n"), "{ini}");
            assert!(ini.contains("NvngxFeaturePath=..\\dlss\r\n"), "{ini}");
            assert!(ini.contains("XeFGPath=.\\OptiScaler\\libxess_fg.dll\r\n"), "{ini}");
            assert!(ini.contains("XeLLPath=.\\OptiScaler\\libxell.dll\r\n"), "{ini}");
        }
        // Out-of-range inputs clamp cleanly.
        assert!(render_ini(1, ".\\dlss", Route::NvidiaNative, Output::Xess).contains("InterpolationCount=1\r\n"));
        assert!(render_ini(9, ".\\dlss", Route::NvidiaNative, Output::Xess).contains("InterpolationCount=5\r\n"));
    }

    #[test]
    fn install_update_and_cleanup_are_fully_reversible() {
        let fx = Fixture::new();
        assert_eq!(find_sources(&fx.root, &fx.root, Route::NvidiaNative, Output::Xess), Some(fx.sources.clone()));

        install(&fx.target, &fx.sources, 3).unwrap();
        assert_eq!(fs::read(fx.target.join(PROXY_DLL)).unwrap(), b"optiscaler-v10");
        assert_eq!(fs::read(fx.target.join("OptiScaler/libxess_fg.dll")).unwrap(), b"xess-fg");
        assert_eq!(fs::read(fx.target.join("OptiScaler/libxell.dll")).unwrap(), b"xell");
        assert_eq!(fs::read(fx.target.join(PLUGIN_REL)).unwrap(), b"dlssg-to-xefg-b34");
        assert!(fs::read_to_string(fx.target.join(CONFIG_FILE)).unwrap().contains("InterpolationCount=2\r\n"));
        assert!(marker_path(&fx.target).is_file());

        // Re-running with the same multiplier is idempotent.
        let before = snapshot(&fx.target);
        install(&fx.target, &fx.sources, 3).unwrap();
        assert_eq!(snapshot(&fx.target), before);

        // Changing multiplier updates OptiScaler.ini without touching DLLs.
        install(&fx.target, &fx.sources, 6).unwrap();
        assert!(fs::read_to_string(fx.target.join(CONFIG_FILE)).unwrap().contains("InterpolationCount=5\r\n"));
        assert!(fs::read_to_string(fx.target.join(CONFIG_FILE)).unwrap().contains("OverrideInterpolationCount=5\r\n"));

        // Invalid multipliers are rejected.
        assert!(install(&fx.target, &fx.sources, 1).is_err());
        assert!(install(&fx.target, &fx.sources, 7).is_err());

        // Cleanup removes every managed file and empty folder.
        cleanup(&fx.target).unwrap();
        assert!(snapshot(&fx.target).is_empty());
        assert!(!fx.target.join(OPTI_FOLDER).exists());
    }

    #[test]
    fn f5_takes_optiscalers_place_and_goes_without_a_trace() {
        let fx = Fixture::new();
        let find = |rtx50| find_f5_sources(&fx.root, &fx.root, Route::NvidiaNative, rtx50, Output::Xess);
        fs::create_dir_all(fx.root.join(F5_RUNTIME_FOLDER)).unwrap();
        fs::write(fx.root.join(F5_RUNTIME_FOLDER).join(OPTI_DLL_NAME), b"optiscaler-f5").unwrap();
        fs::write(fx.root.join(F5_RUNTIME_FOLDER).join(F5_FORWARDER), b"forwarder").unwrap();
        fs::create_dir_all(fx.root.join("dlss")).unwrap();
        fs::write(fx.root.join("dlss").join(F5_MODEL), b"signed").unwrap();
        // The signed model is no use on other cards.
        assert_eq!(find(false), None);
        assert_eq!(find(true).unwrap().f5.unwrap().model, fx.root.join("dlss").join(F5_MODEL));
        fs::create_dir_all(fx.root.join("dlss-nr-compat")).unwrap();
        let compat = fx.root.join("dlss-nr-compat").join(F5_MODEL);
        fs::write(&compat, b"compat model").unwrap();
        assert_eq!(find_f5_sources(&fx.root, &fx.root, Route::CrossVendor, false, Output::Xess), None);
        let f5 = find(false).unwrap();
        assert_eq!(f5.f5.as_ref().unwrap().model, compat);

        let read = |rel: &str| fs::read(fx.target.join(rel)).unwrap();
        let ini = || String::from_utf8(read(CONFIG_FILE)).unwrap();
        install(&fx.target, &f5, 3).unwrap();
        assert_eq!(read(PROXY_DLL), b"optiscaler-f5");
        assert_eq!((read(F5_FORWARDER), read(F5_MODEL)), (b"forwarder".to_vec(), b"compat model".to_vec()));
        assert!(ini().contains("FGNvngxReplacement=dlssg-to-xefg") && ini().ends_with(F5_INI), "{}", ini());
        let before = snapshot(&fx.target);
        install(&fx.target, &f5, 3).unwrap();
        assert_eq!(snapshot(&fx.target), before);
        // Another model is taken over.
        fs::remove_file(&compat).unwrap();
        fs::write(&compat, b"a newer compat model").unwrap();
        install(&fx.target, &f5, 3).unwrap();
        assert_eq!(read(F5_MODEL), b"a newer compat model");

        // With nothing of the player's, all of it goes, and the sources stay.
        cleanup(&fx.target).unwrap();
        assert!(snapshot(&fx.target).is_empty());
        assert_eq!(fs::read(&compat).unwrap(), b"a newer compat model");

        // What F5's menu saved stays: switched off there (or left to F5's own default), it is not switched on again.
        for off in ["Enabled=false", "Enabled=auto"] {
            install(&fx.target, &f5, 3).unwrap();
            fs::write(fx.target.join(CONFIG_FILE), ini().replace("[DlssNr]\r\nEnabled=true", &format!("[DlssNr]\r\n{off}"))).unwrap();
            install(&fx.target, &f5, 4).unwrap();
            assert!(ini().contains(&format!("[DlssNr]\r\n{off}\r\n")) && ini().contains("InterpolationCount=3\r\n"), "{}", ini());
            cleanup(&fx.target).unwrap();
            fs::remove_file(fx.target.join(SAVED_CONFIG)).unwrap();
        }

        // Back to OptiScaler v10: its file again, and F5's two are gone.
        install(&fx.target, &f5, 3).unwrap();
        install(&fx.target, &fx.sources, 3).unwrap();
        assert_eq!(read(PROXY_DLL), b"optiscaler-v10");
        assert!(F5_FILES.iter().all(|rel| !fx.target.join(rel).exists()));

        // A model the player put there is not ours: F5 is refused, v10 never looks at it, and it stays.
        fs::write(fx.target.join(F5_MODEL), b"player's").unwrap();
        assert!(install(&fx.target, &f5, 3).is_err());
        install(&fx.target, &fx.sources, 3).unwrap();
        cleanup(&fx.target).unwrap();
        assert_eq!(read(F5_MODEL), b"player's");
    }

    #[test]
    fn player_owned_files_are_never_overwritten_or_deleted() {
        for existing in [PROXY_DLL, CONFIG_FILE, "OptiScaler/libxess_fg.dll"] {
            let fx = Fixture::new();
            let path = fx.target.join(existing);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"player-owned").unwrap();
            let before = snapshot(&fx.target);
            assert!(install(&fx.target, &fx.sources, 4).is_err(), "{existing} should block overwrite");
            assert_eq!(snapshot(&fx.target), before);
            cleanup(&fx.target).unwrap();
            assert_eq!(snapshot(&fx.target), before);
        }

        // Extra player file inside OptiScaler/ survives cleanup of Tequila's managed files.
        let fx = Fixture::new();
        install(&fx.target, &fx.sources, 2).unwrap();
        let note = fx.target.join("OptiScaler/my-notes.txt");
        fs::write(&note, b"keep me").unwrap();
        cleanup(&fx.target).unwrap();
        assert_eq!(fs::read(&note).unwrap(), b"keep me");
        assert!(!fx.target.join(PROXY_DLL).exists());
        assert!(!fx.target.join(CONFIG_FILE).exists());
        assert!(!fx.target.join(PLUGIN_REL).exists());
    }

    /// What OptiScaler's menu saves: all of its sections, with spaces around `=`, and Dynamic MFG on.
    const SAVED_BY_THE_MENU: &str = "; OptiScaler\n[Upscalers]\nDx12Upscaler = dlss\nRRUpscaler = dlssd\n\n[FrameGen]\n; which one\nEnabled = true\nFGInput = NvngxFG\nFGOutput = auto\nFGNvngxReplacement = dlssg-to-xefg\n\n[DLSSG]\nInterpolationCount = 3\nOverrideInterpolationCount = auto\nOverrideForceDMFG = true\nFramerateTargetDMFG = 60.000000\n\n[Menu]\nShortcutKey = 0x2D\n";

    fn ini(fx: &Fixture) -> String {
        read_ini(&fx.target.join(CONFIG_FILE)).unwrap().unwrap()
    }

    fn value<'a>(text: &'a str, at: &str, key: &str) -> Vec<&'a str> {
        entries(text).into_iter().filter(|e| e.0 == at && e.1 == key).map(|e| e.2).collect()
    }

    #[test]
    fn the_players_dynamic_mfg_is_there_after_the_next_start() {
        let fx = Fixture::new();
        install(&fx.target, &fx.sources, 4).unwrap();
        fs::write(fx.target.join(CONFIG_FILE), SAVED_BY_THE_MENU).unwrap();
        install(&fx.target, &fx.sources, 4).unwrap();
        let after = ini(&fx);
        assert_eq!(value(&after, "DLSSG", "OverrideForceDMFG"), ["true"]);
        assert_eq!(value(&after, "DLSSG", "FramerateTargetDMFG"), ["60.000000"]);
        assert_eq!(value(&after, "DLSSG", "OverrideInterpolationCount"), ["3"]);
        // Every other line of the player's is there, in its order. What the file lacked has come in, once.
        let mut lines = after.lines();
        assert!(SAVED_BY_THE_MENU.lines().filter(|line| !line.starts_with("OverrideInterpolationCount")).all(|line| lines.any(|l| l == line)), "{after}");
        assert!(!after.contains('\r'));
        for (at, key, wanted) in entries(&render_ini(4, "..\\dlss", Route::NvidiaNative, Output::Xess)) {
            let is = value(&after, at, key);
            assert!(is.len() == 1 && is[0].eq_ignore_ascii_case(wanted), "{at} {key}: {is:?}");
        }
        // Nothing is left to write at the start after that: a file set to read-only is no error then.
        let path = fx.target.join(CONFIG_FILE);
        let mut only_read = fs::metadata(&path).unwrap().permissions();
        only_read.set_readonly(true);
        fs::set_permissions(&path, only_read.clone()).unwrap();
        install(&fx.target, &fx.sources, 4).unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        only_read.set_readonly(false);
        fs::set_permissions(&path, only_read).unwrap();
        assert_eq!(ini(&fx), after);
    }

    #[test]
    fn the_multiplier_is_written_with_dynamic_mfg_on_or_off() {
        let ours = render_ini(6, ".\\dlss", Route::NvidiaNative, Output::Xess);
        let off = SAVED_BY_THE_MENU.replace("OverrideForceDMFG = true", "OverrideForceDMFG = false");
        let after = merge_ini(&off, &ours);
        assert_eq!(value(&after, "DLSSG", "OverrideInterpolationCount"), ["5"]);
        assert!(after.contains("OverrideInterpolationCount = 5\n") && after.contains("FramerateTargetDMFG = 60.000000\n"));
        let after = merge_ini(SAVED_BY_THE_MENU, &ours);
        for at in ["DLSSG", "XeFG"] {
            assert_eq!([value(&after, at, "InterpolationCount"), value(&after, at, "OverrideInterpolationCount")], [["5"], ["5"]]);
        }
        assert_eq!(value(&after, "DLSSG", "OverrideForceDMFG"), ["true"]);
    }

    /// 2x to 4x over a change without the mode going off, a start with nothing changed, the mode off and on again, and the
    /// parts gone: every count is the multiplier less one, and the player's own keys stay.
    #[test]
    fn every_count_follows_the_multiplier_and_the_players_keys_stay() {
        let old = "[DLSSG]\nInterpolationCount = 1\nOverrideInterpolationCount = 1\nOverrideForceDMFG = true\n\n[XeFG]\nInterpolationCount = 1\nDebugView = false\n\n[Menu]\nScale = 1.5\n";
        for waits in [false, true] {
            let fx = Fixture::new();
            if waits {
                fs::write(fx.target.join(SAVED_CONFIG), old).unwrap();
            } else {
                install(&fx.target, &fx.sources, 2).unwrap();
                fs::write(fx.target.join(CONFIG_FILE), old).unwrap();
            }
            let holds = |times: u32| {
                let text = ini(&fx);
                let count = (times - 1).to_string();
                for (at, key) in [("DLSSG", "InterpolationCount"), ("DLSSG", "OverrideInterpolationCount"), ("XeFG", "InterpolationCount"), ("XeFG", "OverrideInterpolationCount")] {
                    assert_eq!(value(&text, at, key), [count.as_str()], "{at} {key} at {times}x: {text}");
                }
                assert_eq!(value(&text, "Menu", "Scale"), ["1.5"]);
                assert_eq!(value(&text, "XeFG", "DebugView"), ["false"]);
            };
            for times in [3, 2, 4, 3, 3] {
                install(&fx.target, &fx.sources, times).unwrap();
                holds(times);
            }
            cleanup(&fx.target).unwrap();
            refresh_ini(&fx.target, 2, Route::NvidiaNative).unwrap();
            assert!(!fx.target.join(CONFIG_FILE).exists(), "nothing is written while the mode is off");
            install(&fx.target, &fx.sources, 4).unwrap();
            holds(4);
            refresh_ini(&fx.target, 3, Route::NvidiaNative).unwrap();
            holds(3);
        }
    }

    #[test]
    fn cleanup_tries_every_file_and_reports_all_that_stayed() {
        let fx = Fixture::new();
        install(&fx.target, &fx.sources, 2).unwrap();
        // A directory in a file's place cannot be removed as a file.
        for rel in [PROXY_DLL, "OptiScaler/libxess_fg.dll"] {
            fs::remove_file(fx.target.join(rel)).unwrap();
            fs::create_dir(fx.target.join(rel)).unwrap();
        }

        let error = format!("{:#}", cleanup(&fx.target).unwrap_err());
        assert!(error.contains("Could not remove 2 "), "{error}");
        assert!(error.contains(PROXY_DLL) && error.contains("libxess_fg.dll"), "{error}");
        for rel in [CONFIG_FILE, "OptiScaler/libxell.dll", PLUGIN_REL] {
            assert!(!fx.target.join(rel).exists(), "{rel} should be removed despite earlier failures");
        }
        assert!(marker_path(&fx.target).is_file(), "the marker stays so cleanup can be retried");

        for rel in [PROXY_DLL, "OptiScaler/libxess_fg.dll"] {
            fs::remove_dir(fx.target.join(rel)).unwrap();
        }
        cleanup(&fx.target).unwrap();
        assert!(!fx.target.join(OPTI_FOLDER).exists());
    }

    #[test]
    fn merging_changes_values_in_place_and_twice_is_once() {
        let ours = "[A]\r\nX=1\r\nY=2\r\n[B]\r\nZ=3\r\n";
        for (before, after) in [
            ("", "[A]\r\nX=1\r\nY=2\r\n\r\n[B]\r\nZ=3\r\n"),
            // Another section's key of the same name is another key. A comment is none.
            ("[C]\nX=9\n;X=8\n\n[a]\n;X=7\nx =  0", "[C]\nX=9\n;X=8\n\n[a]\n;X=7\nx =  1\nY=2\n\n[B]\nZ=3\n"),
            // The reader takes the last of two.
            ("[A]\r\nX=5\r\nX=6\r\nY=2\r\n\r\n[B]\r\nZ=3\r\nmine\r\n", "[A]\r\nX=1\r\nX=1\r\nY=2\r\n\r\n[B]\r\nZ=3\r\nmine\r\n"),
        ] {
            assert_eq!(merge_ini(before, ours), after);
            assert_eq!(merge_ini(after, ours), after);
        }
        let whole = render_ini(3, ".\\dlss", Route::NvidiaNative, Output::Xess);
        assert_eq!(merge_ini(&whole, &whole), whole);
    }

    #[test]
    fn the_players_settings_wait_while_the_mode_is_off() {
        let fx = Fixture::new();
        install(&fx.target, &fx.sources, 4).unwrap();
        fs::write(fx.target.join(CONFIG_FILE), SAVED_BY_THE_MENU).unwrap();
        install(&fx.target, &fx.sources, 4).unwrap();
        let with = snapshot(&fx.target);
        cleanup(&fx.target).unwrap();
        assert_eq!(snapshot(&fx.target).into_iter().map(|f| f.0).collect::<Vec<_>>(), [PathBuf::from(SAVED_CONFIG)]);
        // Twice off is off, and the mode comes back with all of it.
        cleanup(&fx.target).unwrap();
        install(&fx.target, &fx.sources, 4).unwrap();
        assert_eq!(snapshot(&fx.target), with);
    }

    #[test]
    fn a_file_that_is_no_text_is_put_aside_and_other_code_pages_stay() {
        let fx = Fixture::new();
        install(&fx.target, &fx.sources, 2).unwrap();
        let path = fx.target.join(CONFIG_FILE);
        fs::write(&path, [0; 40]).unwrap();
        install(&fx.target, &fx.sources, 2).unwrap();
        assert!(untouched(&ini(&fx)));
        assert_eq!(fs::read(fx.target.join(SAVED_CONFIG)).unwrap(), [0; 40]);

        // An empty one is written anew. A path in the PC's own code page, and a byte order mark, are kept byte by byte.
        fs::write(&path, b"\r\n").unwrap();
        install(&fx.target, &fx.sources, 2).unwrap();
        assert!(untouched(&ini(&fx)));
        let players = b"\xEF\xBB\xBF[Menu]\r\nFont=C:\\Pol\xEDcia\\a.ttf\r\n";
        fs::write(&path, players).unwrap();
        install(&fx.target, &fx.sources, 2).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(players));
        assert_eq!(value(&ini(&fx), "Menu", "Font").len(), 1);

        // One that cannot be read (here a folder) is an error, not a new file.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(install(&fx.target, &fx.sources, 2).is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn the_geforce_route_overrides_the_multiplier_through_the_engines_streamline() {
        let ini = render_ini(3, "..\\dlss", Route::NvidiaNative, Output::Xess);
        assert!(ini.contains("OverrideInterpolationCount=2\r\n"), "{ini}");
        assert!(Route::NvidiaNative.engine_streamline(), "the override has no other way in");
    }

    #[test]
    fn find_sources_requires_all_three_runtimes() {
        let fx = Fixture::new();
        fs::remove_file(fx.root.join("xess").join("libxell.dll")).unwrap();
        assert_eq!(find_sources(&fx.root, &fx.root, Route::NvidiaNative, Output::Xess), None);
    }

    #[test]
    fn cross_vendor_route_needs_and_installs_streamline_and_uses_upscaler_input() {
        let fx = Fixture::new();
        assert_eq!(route_for_vendor(Some(0x10de)), Some(Route::NvidiaNative));
        assert_eq!(route_for_vendor(Some(0x1002)), Some(Route::CrossVendor));
        assert_eq!(route_for_vendor(Some(0x8086)), Some(Route::CrossVendor));
        assert_eq!(route_for_vendor(None), None);
        assert_eq!(route_for_vendor(Some(0x1234)), None);
        assert!(!Route::CrossVendor.engine_streamline(), "OptiScaler brings its own");
        assert_eq!(find_sources(&fx.root, &fx.root, Route::CrossVendor, Output::Xess), None, "no partial Streamline installs");

        let streamline = fx.root.join("streamline");
        fs::create_dir_all(&streamline).unwrap();
        for name in STREAMLINE_FILES {
            fs::write(streamline.join(name), name.as_bytes()).unwrap();
        }
        let sources = find_sources(&fx.root, &fx.root, Route::CrossVendor, Output::Xess).unwrap();
        assert_eq!(sources.streamline_dir.as_deref(), Some(streamline.as_path()));
        assert_eq!(sources.route, Route::CrossVendor);
        let ini = render_ini(4, "..\\dlss", Route::CrossVendor, Output::Xess);
        assert!(ini.contains("Dx12Upscaler=xess\r\nRRUpscaler=auto\r\n"), "{ini}");
        assert!(ini.contains("FGInput=upscaler\r\nFGOutput=dlssg\r\nFGNvngxReplacement=dlssg-to-xefg\r\n"), "{ini}");
        assert!(ini.contains("Dxgi=false\r\n"), "{ini}");
        install(&fx.target, &sources, 4).unwrap();
        for name in STREAMLINE_FILES {
            assert_eq!(fs::read(fx.target.join("OptiScaler/streamline").join(name)).unwrap(), name.as_bytes());
        }
        cleanup(&fx.target).unwrap();
        assert!(!fx.target.join("OptiScaler/streamline").exists());
    }

    /// The same choices as `optiscalerOutputs` in launcher/src/frame-gen.js.
    #[test]
    fn an_output_that_does_not_work_on_the_card_gives_way_to_xess() {
        let (nvidia, other) = (Route::NvidiaNative, Route::CrossVendor);
        let (rtx50, rtx40, rtx30) = (Some("NVIDIA GeForce RTX 5070"), Some("NVIDIA GeForce RTX 4060"), Some("NVIDIA GeForce RTX 3060 Ti"));
        for output in Output::ALL {
            assert_eq!(Output::named(output.name()), Some(output));
            assert_eq!(Output::of(output.name(), nvidia, rtx50, true), output);
            assert_eq!(Output::of(output.name(), nvidia, rtx40, true), output);
            assert_eq!(Output::of(output.name(), other, Some("AMD Radeon RX 9070"), false), Output::Xess);
        }
        assert_eq!([rtx50, rtx30].map(|gpu| [false, true].map(|f5| Output::of("xefg", nvidia, gpu, f5))), [[Output::Xess, Output::Xefg]; 2], "OptiScaler-F5 alone has it");
        assert_eq!(["dlss", "fsr", "xess", "nukems"].map(|name| Output::of(name, nvidia, rtx30, false)), [Output::Xess, Output::Fsr, Output::Xess, Output::Xess]);
        assert_eq!([rtx50, rtx40, rtx30].map(|gpu| Output::ALL.map(|output| output.most(gpu))), [[6, 6, 6, 2], [6, 6, 2, 2], [6, 6, 6, 2]]);
    }

    #[test]
    fn each_output_has_its_own_words_and_counts() {
        for (output, replacement, hags, counts) in [(Output::Xess, "dlssg-to-xefg", "true", "5"), (Output::Dlss, "None", "false", "5"), (Output::Fsr, "FFX", "true", "1")] {
            let text = render_ini(6, "..\\dlss", Route::NvidiaNative, output);
            assert_eq!(value(&text, "FrameGen", "FGInput"), ["nvngxfg"]);
            assert_eq!(value(&text, "FrameGen", "FGNvngxReplacement"), [replacement]);
            assert_eq!(value(&text, "Spoofing", "SpoofHAGS"), [hags]);
            assert_eq!(value(&text, "DLSSG", "OverrideInterpolationCount"), [counts]);
            assert_eq!(value(&text, "Libraries", "XeFGPath").len(), usize::from(output == Output::Xess));
            assert!(value(&text, "MFGUnlock", "XeFG").is_empty());
            assert!(untouched(&text) && untouched(&merge_ini(&text, F5_INI)), "{text}");
            assert_eq!(output_in(&text), output);
            assert_eq!(render_ini(6, "..\\dlss", Route::CrossVendor, output), render_ini(6, "..\\dlss", Route::CrossVendor, Output::Xess));
        }
    }

    /// DLSS upscales, what the engine gives Streamline goes in, Intel's library makes the frames, and the multiplier is the
    /// launcher's: with nothing else in between.
    #[test]
    fn streamline_goes_into_intels_library_without_the_plugin() {
        let fx = Fixture::new();
        for (folder, name) in [(F5_RUNTIME_FOLDER, OPTI_DLL_NAME), (F5_RUNTIME_FOLDER, F5_FORWARDER), ("dlss-nr-compat", F5_MODEL)] {
            fs::create_dir_all(fx.root.join(folder)).unwrap();
            fs::write(fx.root.join(folder).join(name), name).unwrap();
        }
        let find = |output| find_f5_sources(&fx.root, &fx.root, Route::NvidiaNative, false, output);
        assert_eq!(find(Output::Xefg), None, "without the engine's Streamline nothing goes in");
        fs::create_dir_all(fx.root.join("streamline")).unwrap();
        for name in STREAMLINE_FILES {
            fs::write(fx.root.join("streamline").join(name), name).unwrap();
        }
        // (The plugin is not asked for.)
        let (plugin, direct) = (find(Output::Xess).unwrap(), find(Output::Xefg).unwrap());
        fs::remove_file(fx.root.join("dlssg-to-xefg").join(PLUGIN_DLL_NAME)).unwrap();
        assert_eq!(find(Output::Xefg).as_ref(), Some(&direct));
        fs::write(fx.root.join("dlssg-to-xefg").join(PLUGIN_DLL_NAME), b"plugin").unwrap();

        for times in 2..=6u32 {
            install(&fx.target, &plugin, times).unwrap();
            assert!(fx.target.join(PLUGIN_REL).is_file());
            install(&fx.target, &direct, times).unwrap();
            let text = ini(&fx);
            let count = (times - 1).to_string();
            for (at, key, wanted) in [
                ("Upscalers", "Dx12Upscaler", "dlss"), ("Upscalers", "RRUpscaler", "dlssd"),
                ("FrameGen", "Enabled", "auto"), ("FrameGen", "FGInput", "dlssg"), ("FrameGen", "FGOutput", "xefg"), ("FrameGen", "FGNvngxReplacement", "None"),
                ("DLSSG", "OverrideInterpolationCount", count.as_str()), ("XeFG", "InterpolationCount", count.as_str()), ("MFGUnlock", "XeFG", "true"),
                ("DlssNr", "Enabled", "true"),
            ] {
                assert_eq!(value(&text, at, key), [wanted], "{at} {key} at {times}x: {text}");
            }
            assert!(!fx.target.join(OPTI_FOLDER).join("custom").exists(), "nobody else stands between them");
            assert!(!fx.target.join("OptiScaler/streamline").exists(), "the engine's Streamline is the one in use");
            assert!(XESS_FILES.iter().all(|name| fx.target.join(OPTI_FOLDER).join(name).is_file()));
            assert!(untouched(&text) && output_in(&text) == Output::Xefg);
        }

        // A file the player chose this way in by hand keeps it, their keys stay, and the multiplier is the launcher's.
        let players = "[FrameGen]\nEnabled = true\nFGInput = DLSSG\nFGOutput = XeFG\nFGNvngxReplacement = auto\n\n[DLSSG]\nOverrideInterpolationCount = auto\n\n[XeFG]\nInterpolationCount = 1\nDebugView = false\n\n[MFGUnlock]\nXeFG = auto\nRTX40 = auto\n\n[DlssNr]\nEnabled = false\n";
        fs::write(fx.target.join(CONFIG_FILE), players).unwrap();
        install(&fx.target, &direct, 5).unwrap();
        let text = ini(&fx);
        assert!(text.contains("FGInput = DLSSG\nFGOutput = XeFG\n") && text.contains("DebugView = false\n") && text.contains("[DlssNr]\nEnabled = false\n"), "{text}");
        assert_eq!([value(&text, "DLSSG", "OverrideInterpolationCount"), value(&text, "XeFG", "InterpolationCount")], [["4"], ["4"]]);
        // Back to the plugin: F5's own switch for Intel's library goes off with it.
        install(&fx.target, &plugin, 5).unwrap();
        let text = ini(&fx);
        assert_eq!([value(&text, "MFGUnlock", "XeFG"), value(&text, "FrameGen", "FGInput"), value(&text, "FrameGen", "Enabled")], [["auto"], ["nvngxfg"], ["true"]]);
        // One the player turned on beside another output is theirs.
        fs::write(fx.target.join(CONFIG_FILE), text.replace("XeFG = auto", "XeFG = detect")).unwrap();
        install(&fx.target, &plugin, 5).unwrap();
        assert_eq!(value(&ini(&fx), "MFGUnlock", "XeFG"), ["detect"]);

        // OptiScaler v10 does not take it.
        assert!(install(&fx.target, &Sources { f5: None, ..direct }, 2).is_err());
    }

    #[test]
    fn changing_the_output_leaves_nothing_of_the_last_one() {
        let fx = Fixture::new();
        let find = |output| find_sources(&fx.root, &fx.root, Route::NvidiaNative, output);
        assert_eq!(find(Output::Fsr), None, "AMD's files are not there yet");
        fs::create_dir_all(fx.root.join("fsr")).unwrap();
        for name in FSR_FILES {
            fs::write(fx.root.join("fsr").join(name), name).unwrap();
        }
        let there = |rels: &[&str]| rels.iter().filter(|rel| fx.target.join(rel).exists()).count();
        for output in [Output::Xess, Output::Fsr, Output::Dlss, Output::Fsr, Output::Xess, Output::Dlss, Output::Xess] {
            let sources = find(output).unwrap();
            install(&fx.target, &sources, 4).unwrap();
            assert_eq!(there(&XESS_OWN), if output == Output::Xess { 3 } else { 0 }, "{output:?}");
            assert_eq!(there(&FSR_OWN), if output == Output::Fsr { 2 } else { 0 }, "{output:?}");
            assert_eq!(ini(&fx), render_ini(4, dlss_rel_path(&fx.target), Route::NvidiaNative, output));
            let before = snapshot(&fx.target);
            install(&fx.target, &sources, 4).unwrap();
            assert_eq!(snapshot(&fx.target), before);
            // With parts missing at the next start, the files that are there keep their maker.
            refresh_ini(&fx.target, 3, Route::NvidiaNative).unwrap();
            assert_eq!(output_in(&ini(&fx)), output);
        }

        // The player's own keys stay over a change, and only ours are others.
        fs::write(fx.target.join(CONFIG_FILE), SAVED_BY_THE_MENU).unwrap();
        install(&fx.target, &find(Output::Fsr).unwrap(), 4).unwrap();
        let text = ini(&fx);
        assert_eq!(value(&text, "FrameGen", "FGNvngxReplacement"), ["FFX"]);
        assert_eq!(value(&text, "DLSSG", "OverrideInterpolationCount"), ["1"]);
        assert_eq!(value(&text, "DLSSG", "FramerateTargetDMFG"), ["60.000000"]);
        cleanup(&fx.target).unwrap();
        assert_eq!(snapshot(&fx.target).len(), 1, "the player's settings alone");
        fs::remove_file(fx.target.join(SAVED_CONFIG)).unwrap();

        // A file of the player's in the place of one of AMD's blocks FSR, and no other.
        let own = fx.target.join(FSR_OWN[1]);
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(&own, b"player's").unwrap();
        assert!(install(&fx.target, &find(Output::Fsr).unwrap(), 2).is_err());
        install(&fx.target, &find(Output::Dlss).unwrap(), 2).unwrap();
        cleanup(&fx.target).unwrap();
        assert_eq!(fs::read(&own).unwrap(), b"player's");

        // No other card is given what does not work there.
        let wrong = Sources { route: Route::CrossVendor, ..find(Output::Dlss).unwrap() };
        assert!(install(&fx.target, &wrong, 2).is_err());
    }

    /// TEQUILA_OPTI_ROOT: a folder with the real runtimes, which is only read. TEQUILA_OPTI_INI: a player's settings to begin with.
    #[test]
    #[ignore = "needs the real runtimes"]
    fn every_output_with_the_real_runtimes_beside_a_players_settings() {
        let root = PathBuf::from(std::env::var_os("TEQUILA_OPTI_ROOT").unwrap());
        let players = std::env::var_os("TEQUILA_OPTI_INI").map(|path| read_ini(Path::new(&path)).unwrap().unwrap()).unwrap_or_default();
        let gpu = Some("NVIDIA GeForce RTX 4060");
        for f5 in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let target = temp.path().join("native");
            fs::create_dir_all(&target).unwrap();
            fs::write(target.join(SAVED_CONFIG), players.chars().map(|c| c as u8).collect::<Vec<_>>()).unwrap();
            let none = Path::new("");
            for output in Output::ALL.into_iter().chain(Output::ALL.into_iter().rev()).filter(|output| output.works(Route::NvidiaNative, gpu, f5)) {
                let sources = if f5 { find_f5_sources(&root, none, Route::NvidiaNative, false, output) } else { find_sources(&root, none, Route::NvidiaNative, output) };
                install(&target, &sources.expect("all of its files"), 3.min(output.most(gpu))).unwrap();
                let text = read_ini(&target.join(CONFIG_FILE)).unwrap().unwrap();
                let now = ["Enabled", "FGInput", "FGOutput", "FGNvngxReplacement"].map(|key| value(&text, "FrameGen", key).concat());
                let counts = ["DLSSG", "XeFG"].map(|at| value(&text, at, "OverrideInterpolationCount").concat());
                println!("F5 {f5} {:<28} {now:?} counts {counts:?} HAGS {:?} MFGUnlock.XeFG {:?}", output.label(), value(&text, "Spoofing", "SpoofHAGS"), value(&text, "MFGUnlock", "XeFG"));
                println!("    {:?}", read_marker(&target).unwrap().unwrap().iter().filter(|rel| target.join(rel).is_file()).collect::<Vec<_>>());
                assert_eq!(output_in(&text), output);
                // All of the player's other keys are there, with their values.
                let ours = render_ini(3, ".\\dlss", Route::NvidiaNative, output);
                for (at, key, was) in entries(&players) {
                    let of_ours = entries(&ours).iter().any(|e| e.0.eq_ignore_ascii_case(at) && e.1.eq_ignore_ascii_case(key));
                    assert!(of_ours || (at, key) == ("MFGUnlock", "XeFG") || value(&text, at, key).contains(&was), "{at} {key}");
                }
            }
            cleanup(&target).unwrap();
            assert!(!target.join(PROXY_DLL).exists());
        }
    }
}
