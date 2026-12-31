//! A second in which everything the card is given is written down: each draw and dispatch, each read of a file as it is over, and on one clock when the card
//! was at each part of each list. On level 4, right after a mark ([`super::mark`]). It costs time itself, so the reader leaves it out of what it says of speed.
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tequila_journal::kinds::Drawn;
use tequila_journal::{UNKNOWN, fact, note, wants};

/// For the file: what was given to the card.
pub(super) const WORKS: [&str; 7] =
    ["vertices", "vertices by a list", "groups of meshlets", "vertices, as the card says", "vertices by a list, as the card says", "groups of meshlets, as the card says", "computing"];

/// So long, and no fewer frames than that.
const LASTS: Duration = Duration::from_secs(1);
const FRAMES: u64 = 5;
/// So many frames after the mark it begins: the picture of the mark holds the first ones up.
const AFTER: u32 = 4;
/// So many frames behind its last one the card may still be at its lists.
const BEHIND: u32 = 5;

/// The mark that asked for one, and frames until it begins.
static ASKED: AtomicU64 = AtomicU64::new(0);
static UNTIL: AtomicU32 = AtomicU32::new(0);
static ON: AtomicBool = AtomicBool::new(false);
/// Frames for which the card's times are still wanted; the most there is: as long as it is on.
static CARD: AtomicU32 = AtomicU32::new(0);
/// The one that is on: its mark, since when, and its frames so far.
static NOW: Mutex<Option<(u64, Instant, u64)>> = Mutex::new(None);

pub(super) fn asked(mark: u64) {
    if wants::<Drawn>() {
        UNTIL.store(AFTER, Relaxed);
        ASKED.store(mark, Relaxed);
    }
}

#[inline]
pub(super) fn on() -> bool {
    ON.load(Relaxed)
}

/// Whether the lists the card is through with are to be kept.
#[inline]
pub(super) fn card() -> bool {
    CARD.load(Relaxed) != 0
}

/// A frame of the engine's is over.
pub(super) fn frame() {
    if on() {
        let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((mark, since, frames)) = now.as_mut() else { return };
        *frames += 1;
        if *frames >= FRAMES && since.elapsed() >= LASTS {
            note!(Burst { mark: *mark, frames: *frames, lasted: since.elapsed().as_nanos() as u64 });
            ON.store(false, Relaxed);
            CARD.store(BEHIND, Relaxed);
            super::lab::follows(*mark);
            *now = None;
        }
        return;
    }
    if card() {
        CARD.fetch_sub(1, Relaxed);
    }
    if ASKED.load(Relaxed) != 0 && UNTIL.fetch_sub(1, Relaxed) <= 1 {
        *NOW.lock().unwrap_or_else(PoisonError::into_inner) = Some((ASKED.swap(0, Relaxed), Instant::now(), 0));
        CARD.store(u32::MAX, Relaxed);
        ON.store(true, Relaxed);
        super::near::begins();
    }
}

/// The journal has ended.
pub(super) fn nobody_asks() {
    if card() {
        ON.store(false, Relaxed);
        CARD.store(0, Relaxed);
    }
}

type Numbers = HashMap<(&'static str, u64), u64>;

/// The number of something that has a name in the file; the name is worked out the first time. (Each thread remembers those it has asked for.)
fn number(what: &'static str, key: u64, name: impl FnOnce() -> String) -> u64 {
    static ALL: Mutex<Option<Numbers>> = Mutex::new(None);
    thread_local! { static OWN: RefCell<Numbers> = RefCell::default() }
    if let Some(number) = OWN.with_borrow(|own| own.get(&(what, key)).copied()) {
        return number;
    }
    let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.get_or_insert_default();
    let next = all.len() as u64 + 1;
    let number = *all.entry((what, key)).or_insert(next);
    if number == next {
        fact(&format!("{what} {number}"), &name());
    }
    OWN.with_borrow_mut(|own| own.insert((what, key), number));
    number
}

pub(super) fn key(of: impl Hash) -> u64 {
    let mut key = DefaultHasher::new();
    of.hash(&mut key);
    key.finish()
}

/// Something given to the card.
pub(crate) struct Given {
    /// The list's place, which it has until the card is through with it.
    pub(crate) list: usize,
    /// One of [`WORKS`].
    pub(crate) work: u64,
    pub(crate) count: Option<u64>,
    pub(crate) instances: Option<u64>,
    /// Its programs: compute, mesh, vertex, pixel.
    pub(crate) programs: [Option<u64>; 4],
}

/// The numbers of its programs and of its targets in the file.
pub(super) fn numbers(of: &Given, program: impl FnOnce() -> String, into: Option<(u64, impl FnOnce() -> String)>) -> (u64, u64) {
    (number("drawn by", key(of.programs), program), into.map_or(UNKNOWN, |(key, name)| number("drawn into", key, name)))
}

/// `into`: what tells its targets apart, and what they are.
pub(super) fn given(of: &Given, program: impl FnOnce() -> String, into: Option<(u64, impl FnOnce() -> String)>) {
    let (program, into) = numbers(of, program, into);
    note!(Drawn {
        list: of.list as u64,
        work: of.work,
        program,
        into,
        count: of.count.unwrap_or(UNKNOWN),
        instances: of.instances.unwrap_or(UNKNOWN),
        // SAFETY: a plain question.
        thread: u64::from(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_worked_out_once() {
        let first = number("a test", 1, || "one".into());
        assert_eq!(number("a test", 1, || panic!("it is known")), first);
        assert_ne!(number("a test", 2, || "two".into()), first);
        assert_eq!(std::thread::spawn(|| number("a test", 1, || panic!("also to other threads"))).join().unwrap(), first);
    }
}
