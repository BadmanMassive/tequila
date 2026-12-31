//! What the journal hears of the recorder's draws, dispatches and textures.
use super::*;
use crate::render::lives;

/// What a draw's targets are like, the same in every session.
fn shapes(bound: &[Bound]) -> String {
    let to: Vec<String> = bound.iter().map(|b| b.shape()).map(|(w, h, format, layout)| format!("{w}x{h}:f{format}:{layout:?}")).collect();
    if to.is_empty() { "nothing".into() } else { to.join(" ") }
}

/// Work of ours beside the engine's: `says` which it reads and writes, or it only reads them all.
#[inline]
pub(super) fn aside(textures: &[Arc<Tex>], says: Option<(&[Arc<Tex>], &[Arc<Tex>])>) {
    let (reads, writes) = says.unwrap_or((textures, &[]));
    lives::reads_and_writes(reads.iter().map(|t| t.id), writes.iter().map(|t| t.id));
}

/// The same in a list of its own.
#[inline]
pub(super) fn alone(reads: &[u32], writes: &[u32], list: u64) {
    lives::reads_and_writes(reads.iter().copied(), writes.iter().copied());
    lives::closes(list);
}

/// A barrier of the engine's.
#[inline]
pub(super) fn barrier(tex: &Tex, layouts: [u32; 2], sub: [u32; 6]) {
    if lives::watching() {
        lives::barrier(tex.id, layouts, Range::of_barrier(sub, tex) == Range::whole(tex));
    }
}

/// These are drawn into from here on.
#[inline]
pub(super) fn targets(bound: &[Bound]) {
    if lives::watching() {
        bound.iter().for_each(|b| lives::seen(b.tex.id, b.layout != layouts::Layout::DepthRead));
    }
}

/// Entries of the engine's ready tables that a program names. (A view made for this draw alone says itself whose it is.)
#[inline]
pub(super) fn named(views: &Views, run: u32, numbers: &[(u8, u32)], halves: &[(u8, u32)]) {
    if run != NONE && lives::watching() {
        let named = numbers.iter().chain(halves).map(|&(_, e)| e).filter(|e| run.checked_add(*e).is_some_and(|slot| slot < TITLE));
        named.for_each(|e| views.tells(views.of(run + e), false));
    }
}

/// Marks a dispatch by its program, which is the same in every session. (An address may be another pipeline's later.) `false`: the journal does not ask.
pub(super) fn marks_dispatch(clock: &clock::Clock, open: &mut Open, hash: Option<Option<u64>>, name: impl FnOnce() -> String) -> bool {
    let Some(hash) = hash.flatten().filter(|_| clock::tap::lasting()) else { return false };
    // (With the name the game has for it.)
    clock.mark(open, hash, || crate::journal::with_names(name(), [hash]));
    true
}

impl Recorder {
    /// Marks a draw by what it draws into, which is the same in every session, and in a burst by its programs too. `false`: the journal does not ask.
    pub(super) fn marks_draw(&mut self) -> bool {
        if !clock::tap::lasting() {
            return false;
        }
        let (Some(clock), Some(open)) = (clock::running(), &mut self.open) else { return true };
        let (bound, program) = (&self.bound, &self.program);
        let mut kind = DefaultHasher::new();
        bound.iter().for_each(|b| b.shape().hash(&mut kind));
        let kind = kind.finish() | 1 << 63;
        let name = || format!("draws to {}", shapes(bound));
        if let Some((_, program)) = program.as_ref().filter(|_| crate::journal::bursts()) {
            let [_, vertex, pixel] = program.hashes();
            let own = [program.mesh(), vertex, pixel];
            let mut fine = DefaultHasher::new();
            (kind, own).hash(&mut fine);
            let said = || format!("draws {} to {}", crate::journal::with_names(program.names(), own.into_iter().flatten()), shapes(bound));
            clock.mark_fine(open, kind, name, fine.finish() | 1 << 63, said);
        } else {
            clock.mark(open, kind, name);
        }
        true
    }

    /// A draw or a dispatch comes next: in the lab the card is to be through with all before it.
    #[inline]
    pub(super) fn gives(&self) {
        if crate::journal::lab()
            && let Some(open) = &self.open
        {
            crate::journal::lab_before(&open.list);
        }
    }

    /// A draw, if there is a burst.
    #[inline]
    pub(super) fn given_draw(&self, work: &Work) {
        if crate::journal::bursts() || crate::journal::lab() {
            match *work {
                Work::Vertices { count, instances, .. } => self.given(0, Some(count.into()), Some(instances)),
                Work::Indices { count, instances, .. } => self.given(1, Some(count.into()), Some(instances)),
                Work::Groups { count } => self.given(2, Some(count.into()), None),
                Work::Indirect { kind, .. } => self.given(match kind { 0 => 3, 1 => 4, _ => 5 }, None, None),
            }
        }
    }

    /// A dispatch, if there is a burst.
    #[inline]
    pub(super) fn given_dispatch(&self, groups: &[u32], indirect: bool) {
        if crate::journal::bursts() || crate::journal::lab() {
            self.given(6, (!indirect).then(|| groups.iter().map(|&n| u64::from(n)).product()), None);
        }
    }

    /// A dispatch has what it is given.
    ///
    /// # Safety
    /// As [`Self::says`], on the thread that has the context.
    #[inline]
    pub(super) unsafe fn dispatched(&mut self, pipe: Pipe, hash: Option<u64>, groups: u32, indirect: Option<u64>) {
        if lives::of_bytes() {
            lives::dispatched(hash.unwrap_or(0));
        }
        // SAFETY: the caller's.
        unsafe { crate::journal::dispatched(self, pipe, hash, groups, indirect) };
    }

    /// Writes a draw or a dispatch down for the journal's burst: which of its kinds of work, how many of what, and in how many instances.
    #[cold]
    fn given(&self, work: u64, count: Option<u64>, instances: Option<u32>) {
        let (Some(open), Some((_, program))) = (&self.open, &self.program) else { return };
        let [compute, vertex, pixel] = program.hashes();
        let programs = [compute, program.mesh(), vertex, pixel];
        let given = crate::journal::Given { list: open.number, work, count, instances: instances.map(u64::from), programs };
        let forms = || program.forms(&self.r.programs);
        let into = compute.is_none().then(|| {
            let mut key = DefaultHasher::new();
            self.bound.iter().for_each(|b| b.shape().hash(&mut key));
            (key.finish(), || shapes(&self.bound))
        });
        if crate::journal::lab() {
            crate::journal::lab_after(&open.list, &given, forms, into);
        } else {
            crate::journal::given_to_card(&given, forms, into);
        }
    }

    /// The same for a place in the heap of all views, as programs name one.
    ///
    /// # Safety
    /// As [`Self::says`], and the engine has a view there.
    pub(crate) unsafe fn view_bytes(&self, place: u32) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        (place < TITLE).then(|| unsafe { self.r.views.own_bytes_shown(self.first_view() + 32 * u64::from(place)) }).flatten()
    }

    /// See [`Space::read_own`](super::space::Space::read_own).
    ///
    /// # Safety
    /// See there.
    pub(crate) unsafe fn read_own(&self, address: u64, to: *mut u8, len: u64) -> bool {
        // SAFETY: the caller's.
        unsafe { self.r.space.read_own(address, to, len) }
    }
}
