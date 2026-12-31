//! What the journal asks of the buffers.
use super::*;

impl Buffers {
    /// Every buffer there is, for the journal: its address, its bytes, whether it is the title's own memory shown in place, and [`Seen::what`]. (Several
    /// can show the same bytes.)
    pub(crate) fn each(&self, mut f: impl FnMut(u64, u64, bool, u64)) {
        for books in &self.books.shards {
            books.lock().unwrap_or_else(|e| e.into_inner()).by_object.values().for_each(|r| f(r.address, r.len, r.shown, r.what.into()));
        }
    }
}

impl Seen {
    /// Its bind bits, from bit 16 on its flags.
    pub(super) fn what(&self) -> u32 {
        u32::from(self.bind) | u32::from(self.flags) << 16
    }
}
