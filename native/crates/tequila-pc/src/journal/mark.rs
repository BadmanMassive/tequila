//! The key that marks a moment, for whoever reads the journal: Insert, or what `TEQUILA_JOURNAL_KEY` says (`f1` to `f12`, `insert`, `none`). A mark is a
//! record, and beside the journal a picture of the window as it was right after: whole, for in a half
//! one the noise of shadows and reflections is not what the player saw. On level 4 a burst follows it ([`super::burst`]).
//!
//! Taking the picture holds one frame up (`render::screen` waits until the card is through, to copy it): the summary puts that frame down to the mark.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, OnceLock};
use std::time::Instant;

use tequila_journal::{kinds, note, wants};

use crate::render::{frames, pictures};

const F1: u8 = 0x70;
const INSERT: u8 = 0x2D;
/// Two presses closer than this are one, in milliseconds.
const APART: u64 = 1000;

/// The journal's file, by which the pictures are named, and when it began.
static JOURNAL: OnceLock<(PathBuf, Instant)> = OnceLock::new();
static MARKS: AtomicU64 = AtomicU64::new(0);
/// When the last one was, in milliseconds since the beginning, and one more. Nought: there was none.
static LAST: AtomicU64 = AtomicU64::new(0);

pub(super) fn begins(journal: &Path) {
    let _ = JOURNAL.set((journal.to_owned(), Instant::now()));
}

/// Windows' number for what the variable says; none: no key marks anything.
fn key(said: Option<&str>) -> Option<u8> {
    let said = said.map(|said| said.trim().to_ascii_lowercase()).filter(|said| !said.is_empty());
    match said.as_deref() {
        None | Some("insert" | "ins") => Some(INSERT),
        Some(said) => said.strip_prefix('f')?.parse().ok().filter(|n| (1..=12).contains(n)).map(|n: u8| F1 - 1 + n),
    }
}

/// Whether this key is the one, while there is a journal. (Else it stays everybody else's.)
pub(crate) fn is_key(vk: usize) -> bool {
    static KEY: LazyLock<Option<u8>> = LazyLock::new(|| key(std::env::var("TEQUILA_JOURNAL_KEY").ok().as_deref()));
    wants::<kinds::Mark>() && KEY.is_some_and(|key| usize::from(key) == vk)
}

/// Whether a press at `now` is one of its own, after the one at `last` (both as in [`LAST`]).
fn is_new(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= APART
}

/// The key went down. On the window's thread, which nothing here holds up.
pub(crate) fn pressed() {
    let Some((journal, began)) = JOURNAL.get() else { return };
    let now = began.elapsed().as_millis() as u64 + 1;
    if !is_new(LAST.load(Relaxed), now) {
        return;
    }
    LAST.store(now, Relaxed);
    let mark = MARKS.fetch_add(1, Relaxed) + 1;
    // (The record first: should the picture go wrong, the file has the moment.)
    note!(Mark { mark, pictured: 1 });
    super::burst::asked(mark);
    pictures::keep(&picture(journal, mark), frames::so_far() + 1, false);
    crate::panels::brief(&format!("Marked ({mark})"));
}

/// In the lab two frames behind a mark are written down whole, with all pictures they are made of ([`crate::render::contact_sheet`]): what differs between
/// the two, while the camera stands still, flickers.
pub(super) fn sheets(mark: u64) {
    let Some((journal, _)) = JOURNAL.get() else { return };
    for which in ["a", "b"] {
        crate::render::contact_sheet(&journal.with_extension(format!("mark-{mark}{which}")));
    }
}

fn picture(journal: &Path, mark: u64) -> PathBuf {
    journal.with_extension(format!("mark-{mark}.png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_insert_or_one_of_the_row_above() {
        assert_eq!([None, Some(" "), Some("Insert"), Some("f2"), Some("F12")].map(key), [Some(0x2D), Some(0x2D), Some(0x2D), Some(0x71), Some(0x7B)]);
        assert_eq!([Some("none"), Some("f13"), Some("f0"), Some("x")].map(key), [None; 4]);
    }

    #[test]
    fn a_key_held_or_hit_twice_is_one_mark() {
        assert_eq!([is_new(0, 1), is_new(1, 900), is_new(1, 1001), is_new(5000, 5001)], [true, false, true, false]);
    }

    #[test]
    fn a_picture_lies_beside_its_journal() {
        assert_eq!(picture(Path::new("j/journal-2026-12-30-200256.tqj"), 2), Path::new("j/journal-2026-12-30-200256.mark-2.png"));
    }
}
