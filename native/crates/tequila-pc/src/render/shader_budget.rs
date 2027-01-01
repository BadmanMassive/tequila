//! How much of NVIDIA's driver shader heap our compiled pipelines may fill, and which to give up when they fill too much.
//!
//! The driver keeps programs in a heap of a configured size ([`DEFAULT_HEAP_BYTES`] if its profile says nothing), and has been seen to crash when
//! a program has more of them than that. What is in the heap cannot be asked for, so all figures here are estimates: the configured limit, and the
//! bytes the caller estimates for each of its pipelines. Neither the driver's code nor its private data is read, so a new driver breaks nothing.
//!
//! Only `27/64` of the heap is budgeted. The rest is room for what the driver compiles again by itself.
//!
//! Nothing here holds or frees an object. [`plan_evictions`] answers with keys; the caller takes those entries out of its maps while it holds its
//! locks, and drops their COM objects after it has released them.
// Nothing calls this until the pipeline cache is wired to it.
#![cfg_attr(not(test), allow(dead_code))]

/// What the driver keeps if its profile says nothing.
pub(super) const DEFAULT_HEAP_BYTES: u64 = 512 << 20;

/// An entry drawn with more recently than this is spared by the first pass.
pub(super) const DEFAULT_IDLE_MS: u64 = 5_000;

/// Rough estimate of driver shader heap bytes per drawn pipeline state (matching `render/pipelines.rs`).
pub(super) const ESTIMATED_STATE_BYTES: u64 = 300_000;

/// Soft limit on resident pipeline states derived from the reported driver shader heap (`heap_mib`), capped by `configured`.
/// Returns `configured` unchanged when `heap_mib` is unknown or zero.
pub(super) fn states_allowed(configured: usize, heap_mib: Option<u32>) -> usize {
    let Some(mib) = heap_mib.filter(|&m| m > 0) else { return configured };
    let allowed = budget_of(u64::from(mib) << 20) / ESTIMATED_STATE_BYTES;
    usize::try_from(allowed).map_or(configured, |n| configured.min(n.max(1)))
}

/// The configured size of the driver's heap: the caller's cap if it gives one, else the profile's setting `0x001ABC0F` in bytes, else
/// [`DEFAULT_HEAP_BYTES`]. `profile_bytes` is 0 if the setting is not there. A cap of 0 turns the budget off.
pub(super) fn heap_limit(cap: Option<u64>, profile_bytes: u32) -> u64 {
    match cap {
        Some(cap) => cap,
        None if profile_bytes != 0 => u64::from(profile_bytes),
        None => DEFAULT_HEAP_BYTES,
    }
}

/// The estimated bytes our pipelines may fill of a heap of `max_bytes`: `27/64` of its whole KiB.
pub(super) const fn budget_of(max_bytes: u64) -> u64 {
    (max_bytes >> 10).saturating_mul(432)
}

/// `bytes * times / over`, without overflow on the way.
fn part(bytes: u64, times: u64, over: u64) -> u64 {
    u64::try_from(u128::from(bytes) * u128::from(times) / u128::from(over)).unwrap_or(u64::MAX)
}

/// The marks of a budget, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Watermarks {
    /// `7/8`: above it idle entries go.
    pub(super) low: u64,
    /// The whole budget: where the second pass stops.
    pub(super) high: u64,
    /// `17/16`: above it even entries just drawn with go.
    pub(super) ceiling: u64,
    /// `1/64`: how much more there has to be before another plan is tried.
    pub(super) step: u64,
}

impl Watermarks {
    pub(super) fn of(budget: u64) -> Watermarks {
        Watermarks { low: part(budget, 7, 8), high: budget, ceiling: part(budget, 17, 16), step: budget / 64 }
    }
}

/// An entry of the caller's cache.
#[derive(Clone, Copy, Debug)]
pub(super) struct Candidate<K> {
    pub(super) key: K,
    /// The estimate of what it fills of the heap.
    pub(super) bytes: u64,
    pub(super) last_used_ms: u64,
    /// False for what has to stay: pinned, still compiling, or in use by lists the card has not finished.
    pub(super) evictable: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plan<K> {
    /// What to take out, least recently used first within each pass.
    pub(super) evict: Vec<K>,
    /// The estimate of what is left.
    pub(super) usage_after: u64,
    /// Give this to the next call.
    pub(super) retry_floor: u64,
}

/// Which of `candidates` to evict, by least recent use, in two passes:
///
/// 1. those idle for `idle_threshold_ms` or longer, while the usage is above the low mark;
/// 2. if it is still above the ceiling, any evictable one, down to the budget.
///
/// `usage_bytes` counts all entries, also those that may not go. If the usage stays above the low mark, `retry_floor` comes back a step above it
/// (at most the ceiling), and until the usage is above that no plan is made again: so a cache with nothing to give up is not gone through for each
/// new pipeline. Above the ceiling a plan is always made. A budget of 0 evicts nothing.
pub(super) fn plan_evictions<K: Copy>(
    candidates: &[Candidate<K>],
    usage_bytes: u64,
    budget_bytes: u64,
    retry_floor_bytes: u64,
    now_ms: u64,
    idle_threshold_ms: u64,
) -> Plan<K> {
    let marks = Watermarks::of(budget_bytes);
    let mut plan = Plan { evict: Vec::new(), usage_after: usage_bytes, retry_floor: 0 };
    if budget_bytes == 0 || usage_bytes <= marks.low {
        return plan;
    }
    // A floor from a larger budget must not hold back a plan above this one's ceiling.
    let floor = retry_floor_bytes.min(marks.ceiling);
    if usage_bytes <= floor {
        plan.retry_floor = floor;
        return plan;
    }

    // Those of no bytes would free nothing.
    let mut oldest: Vec<&Candidate<K>> = candidates.iter().filter(|c| c.evictable && c.bytes != 0).collect();
    oldest.sort_by_key(|c| c.last_used_ms);

    let mut young = Vec::new();
    for c in oldest {
        if plan.usage_after > marks.low && now_ms.saturating_sub(c.last_used_ms) >= idle_threshold_ms {
            plan.evict.push(c.key);
            plan.usage_after = plan.usage_after.saturating_sub(c.bytes);
        } else {
            young.push(c);
        }
    }
    if plan.usage_after > marks.ceiling {
        for c in young {
            if plan.usage_after <= marks.high {
                break;
            }
            plan.evict.push(c.key);
            plan.usage_after = plan.usage_after.saturating_sub(c.bytes);
        }
    }
    if plan.usage_after > marks.low {
        plan.retry_floor = plan.usage_after.saturating_add(marks.step).min(marks.ceiling);
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks: low 5600, high 6400, ceiling 6800, step 100.
    const BUDGET: u64 = 6400;
    const NOW: u64 = 100_000;

    fn entry(key: u32, bytes: u64, idle_ms: u64) -> Candidate<u32> {
        Candidate { key, bytes, last_used_ms: NOW - idle_ms, evictable: true }
    }

    fn pinned(key: u32, bytes: u64, idle_ms: u64) -> Candidate<u32> {
        Candidate { evictable: false, ..entry(key, bytes, idle_ms) }
    }

    fn plan(candidates: &[Candidate<u32>], usage: u64, floor: u64) -> Plan<u32> {
        plan_evictions(candidates, usage, BUDGET, floor, NOW, DEFAULT_IDLE_MS)
    }

    #[test]
    fn the_budget_is_27_64ths_of_the_configured_heap() {
        assert_eq!(budget_of(DEFAULT_HEAP_BYTES), 226_492_416);
        assert_eq!(budget_of(DEFAULT_HEAP_BYTES), DEFAULT_HEAP_BYTES / 64 * 27);
        assert_eq!(budget_of(1023), 0);
        assert_eq!(budget_of(2047), 432);
        assert_eq!(Watermarks::of(BUDGET), Watermarks { low: 5600, high: 6400, ceiling: 6800, step: 100 });
        assert_eq!(Watermarks::of(u64::MAX).ceiling, u64::MAX);
    }

    #[test]
    fn the_cap_goes_before_the_profile_and_the_profile_before_the_default() {
        assert_eq!(heap_limit(None, 0), DEFAULT_HEAP_BYTES);
        assert_eq!(heap_limit(None, 1 << 30), 1 << 30);
        assert_eq!(heap_limit(Some(256 << 20), 1 << 30), 256 << 20);
        assert_eq!(heap_limit(Some(0), 1 << 30), 0);
    }

    #[test]
    fn nothing_goes_at_or_under_the_low_mark() {
        let all = [entry(1, 5600, 60_000)];
        assert_eq!(plan(&all, 5600, 0), Plan { evict: vec![], usage_after: 5600, retry_floor: 0 });
        // A floor left over from before is forgotten.
        assert_eq!(plan(&all, 5000, 6800).retry_floor, 0);
    }

    #[test]
    fn the_first_pass_takes_the_oldest_until_the_low_mark() {
        let all = [entry(1, 300, 6_000), entry(2, 300, 9_000), entry(3, 300, 7_000), entry(4, 300, 8_000)];
        assert_eq!(plan(&all, 6000, 0), Plan { evict: vec![2, 4], usage_after: 5400, retry_floor: 0 });
    }

    #[test]
    fn an_entry_is_idle_from_the_threshold_on() {
        let all = [entry(1, 500, DEFAULT_IDLE_MS - 1), entry(2, 100, DEFAULT_IDLE_MS)];
        assert_eq!(plan(&all, 6000, 0), Plan { evict: vec![2], usage_after: 5900, retry_floor: 6000 });
        // A use stamped after `now` counts as just now.
        let later = [Candidate { key: 3, bytes: 500, last_used_ms: NOW + 1, evictable: true }];
        assert!(plan(&later, 6000, 0).evict.is_empty());
    }

    #[test]
    fn young_entries_stay_up_to_the_ceiling() {
        let all = [entry(1, 1000, 10), entry(2, 1000, 20)];
        assert_eq!(plan(&all, 6800, 0), Plan { evict: vec![], usage_after: 6800, retry_floor: 6800 });
    }

    #[test]
    fn above_the_ceiling_the_second_pass_goes_down_to_the_budget() {
        let all = [entry(1, 300, 10), entry(2, 300, 30), entry(3, 300, 20), entry(4, 100, 6_000)];
        // The idle one first, then by age until the budget, not on to the low mark.
        assert_eq!(plan(&all, 7000, 0), Plan { evict: vec![4, 2, 3], usage_after: 6300, retry_floor: 6400 });
    }

    #[test]
    fn pinned_and_empty_entries_never_go() {
        let all = [pinned(1, 3000, 90_000), entry(2, 0, 80_000), entry(3, 200, 10), pinned(4, 3000, 10)];
        assert_eq!(plan(&all, 7000, 0), Plan { evict: vec![3], usage_after: 6800, retry_floor: 6800 });
    }

    #[test]
    fn a_budget_of_nought_is_off() {
        let all = [entry(1, 1000, 60_000)];
        let off = plan_evictions(&all, u64::MAX, budget_of(heap_limit(Some(0), 0)), 123, NOW, DEFAULT_IDLE_MS);
        assert_eq!(off, Plan { evict: vec![], usage_after: u64::MAX, retry_floor: 0 });
    }

    #[test]
    fn the_floor_ratchets_up_to_the_ceiling() {
        let stuck = [pinned(1, 7000, 60_000)];
        let first = plan(&stuck, 6000, 0);
        assert_eq!(first.retry_floor, 6100);
        // Not above the floor: no plan, though there is something idle by now, and the floor stays.
        let idle = [entry(2, 500, 60_000)];
        assert_eq!(plan(&idle, 6100, first.retry_floor), Plan { evict: vec![], usage_after: 6100, retry_floor: 6100 });
        assert_eq!(plan(&idle, 6101, first.retry_floor).evict, [2]);
        assert_eq!(plan(&stuck, 6750, 6100).retry_floor, 6800);
        // Above the ceiling the floor is under the usage, so each call tries again.
        assert_eq!(plan(&stuck, 7000, 0).retry_floor, 6800);
        assert_eq!(plan(&idle, 7000, 6800).evict, [2]);
        // Nor does a floor of a larger budget hold a plan back.
        assert_eq!(plan(&idle, 7000, 100_000).evict, [2]);
    }

    #[test]
    fn states_allowed_bounds_configured_limit() {
        assert_eq!(states_allowed(10_000, None), 10_000);
        assert_eq!(states_allowed(10_000, Some(0)), 10_000);
        // 512 MiB -> 27/64 = ~226 MB -> ~754 states at 300 KB each.
        let small = states_allowed(10_000, Some(512));
        assert!(small > 700 && small < 800, "got {small}");
        // Huge heap never raises above caller's configured cap.
        assert_eq!(states_allowed(500, Some(4096)), 500);
    }
}
