//! What the journal asks of the title's memory on the card.
use super::*;

impl Space {
    /// As [`Self::read`], but the frames' data from where the processor wrote it: the card's copy of it may come later.
    ///
    /// # Safety
    /// As [`Self::read`].
    pub(crate) unsafe fn read_own(&self, address: u64, to: *mut u8, len: u64) -> bool {
        match self.arena.get() {
            // SAFETY: inside the block, which stays; the caller's for the other side.
            Some(b) if address.wrapping_sub(b.address) < b.len && len <= b.address + b.len - address => unsafe {
                std::ptr::copy_nonoverlapping((b.cpu + (address - b.address)) as *const u8, to, len as usize);
                true
            },
            // SAFETY: the caller's.
            _ => unsafe { self.read(address, to, len) },
        }
    }

    /// Bytes of the card's heaps that are dealt out in pieces, how many of them are, and how many are in heaps with nothing in them, for the journal.
    pub(crate) fn holes(&self) -> [u64; 3] {
        let b = self.lock();
        let of = b.heaps.iter().filter(|t| !t.shows.is_empty() && t.heap.as_ref().is_some_and(|heap| heap.local));
        of.fold([0; 3], |[all, used, empty], t| [all + HEAP, used + u64::from(t.used) * GRANULE, empty + if t.used == 0 { HEAP } else { 0 }])
    }

    /// Where the card's addresses lie in the title's, for the journal: from one of the card's on, so many, and the title's there. In order.
    pub(crate) fn addresses(&self) -> Vec<(u64, u64, u64)> {
        let shown = self.shown.iter().filter_map(OnceLock::get).map(|s| (s.va, s.to - s.from, s.from));
        let parts = self.parts.iter().enumerate().filter_map(|(step, p)| Some((step as u64 * STEP, p.get()?)));
        let windows = parts.flat_map(|(from, p)| {
            let of = [&p.window, &p.earlier[0], &p.earlier[1]].into_iter().enumerate();
            of.filter_map(move |(earlier, w)| Some((w.get()?.va, 2 * STEP, from.wrapping_sub(earlier as u64 * GRANULE))))
        });
        let mut all: Vec<_> = shown.chain(windows).collect();
        all.sort_unstable();
        all
    }
}
