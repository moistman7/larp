//! Rules for single programs, keyed by hash: what the general forms cannot give a program, and
//! what in its console code justifies the exception. The title is never updated, so a program's
//! code never changes and a rule here is for good. A rule belongs here when only that program
//! needs it; what many programs need is a rule of the translation itself.
//!
//! Three kinds of rule, each with the key available where it is consulted:
//!
//! - Replaced code ([`CODE`]): a stretch of the program's GFX10 code is swapped for other
//!   GFX10 code before the program is decoded (a program may have several such stretches),
//!   on a host of 32-lane waves or on every host as the rule says ([`replace_code`],
//!   consulted from [`crate::native::NativeProgram::patched_code`], which every translation
//!   path builds its IR from). What follows – IR, structurisation, lowering – then treats the
//!   program like any other. The key is the length and FNV-1a of the code, the only bytes
//!   that path holds.
//! - Lowering rules ([`Rules`], [`TABLE`]): what the lowering does differently for the
//!   program ([`rules`], entered in `emit` for every form tried). The key is the first 8
//!   bytes of the BLAKE3 hash of the container's `DXIL` part (the console code and its stage
//!   data): the 16 hex digits whose first 8 the `translate` tool prints as `~code` beside a
//!   container's `#hash`.
//!
//! - Rules by the program's own hash ([`Rule`], [`WHOLE`], [`IDLE_LDS_READS`], and the
//!   lowering lists [`ALIKE`], [`HALF_WAVE_LDS`], [`BATCHED_LANE_READS`], [`COUNTED_VIEWS`],
//!   [`CHOSEN_SAMPLERS`], [`OWN_BARRIERS`], [`ORDERED_VIEWS`], [`EXCHANGED_ADDS`],
//!   [`STRIPPED_GONE`]): a
//!   form chosen for the program in `emit`, or a lowering detail ([`rule`], [`idle_lds_reads`],
//!   [`lowering`], [`stripped_gone`]: the lists' analyses are general, the lists say for which
//!   programs they are on). The key is the hash a program is known by ([`hash`]): the first 16 hex digits of the BLAKE3 of
//!   its container, which the saved shaders, the logs and the crash reports name it with.
//!
//! Containers that differ only around the code share either of the first two keys, so such a
//! rule holds for each of them; a rule of the third kind is for the one container.

use crate::dxbc::{Container, FourCC};
use crate::ir::Reg;

/// A stretch of one program's code replaced by other code.
pub(crate) struct Code {
    /// The key: the length in bytes and the FNV-1a (64-bit) of the program's GFX10 code as
    /// stored, which is what is replaced. (Containers that differ only around the code share a
    /// rule.)
    pub len: usize,
    pub fnv: u64,
    /// The bytes replaced, `from..to`: `words`, then `s_nop` up to `to`.
    pub from: usize,
    pub to: usize,
    pub words: &'static [u32],
    /// Whether the rule holds on every host, or only on one of 32-lane waves (code that has
    /// no form there; a host with the console's waves runs the title's code as it is).
    pub every_host: bool,
}

/// The table.
pub(crate) const CODE: &[Code] = include!("by_hash/code.rs");

/// The replacement of CS_DefragHeap_ComputeRelocations' scan (0xcc..0x5dc), for the two builds
/// of the program in [`CODE`]: see the comment of the first.
const DEFRAG_SCAN: &[u32] = include!("by_hash/defrag_scan.rs");

const S_NOP: u32 = 0xBF80_0000;

/// `LARP_NO_VIGNETTE=1`: entries of [`CODE`]'s kind that leave out the title's vignette (the
/// darkening toward the screen's edges); see the file. Off, they apply to no program, so no
/// translation and no cache key changes ([`rules_for`] digests what [`code_rules`] gives).
/// Ported from the newer public source tree (GPL-3.0-or-later), its `by_hash/no_vignette.rs`,
/// by way of the gimzzy 3.0.0 build (local change).
const NO_VIGNETTE: &[Code] = include!("by_hash/no_vignette.rs");

/// `LARP_NO_VIGNETTE=1`, local change: the vignette in CS_ComputeLuminanceBilateralGrid
/// (fd055897, 2816 bytes), the local-exposure grid built from the colour the composite sees.
/// Its mask's blend toward another image is drawn at the strength of the dword at 0x2c (s98):
/// `s_cmp_lg_u32 s98, 0` at 0x15c sets s[94:95], which the mask's code at 0x444 is skipped
/// without. Made `s_cmp_lg_u32 0, 0`: the path the title itself takes with a strength of 0,
/// as [`NO_VIGNETTE`] makes the composite's, so the composite's luminance finds its own bin.
/// Kept apart from [`NO_VIGNETTE`], whose entries are counted twelve programs at a time.
const NO_VIGNETTE_GRID: &[Code] =
    &[Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x15c, to: 0x160, every_host: true, words: &[0xBF07_8080] }];

/// Local change (F10 Vignette): the scalar loads of the vignette's strengths, each scaled as it
/// is loaded by the slider's value that the host keeps in the last dword of the table of view
/// shifts (`t253`, larp-gpu descriptor/host.rs `LAYER_WORD`; read live, so a change of the
/// slider needs no translation). By the program's code as stored (length, FNV-1a): (the
/// load's byte offset in the code, the SGPR loaded). The twelve composite programs' mask
/// strength (0x26c, loaded twice) and radial overlay's (0x22c), as the replacement of
/// 7c649c422f6208e4 scales them, and CS_ComputeLuminanceBilateralGrid's (fd055897; 0x2c, the
/// strength its local-exposure colour is blended by), so the grid follows the picture. At 0
/// each takes the title's own path with a strength of 0 (`LARP_NO_VIGNETTE=1`'s).
const LAYER_SCALED: &[(usize, u64, &[(usize, u8)])] = &[
    // PS_Composite: 0x40c s11 <- 0x26c, 0x8d8 s11 <- 0x26c, 0x11f8 s27 <- 0x22c.
    (5888, 0x87a3_6d85_8d6f_0e95, &[(0x40c, 11), (0x8d8, 11), (0x11f8, 27)]),
    // PS_CompositeNMB: 0x458 s11 <- 0x26c, 0x920 s11 <- 0x26c, 0x1240 s27 <- 0x22c.
    (5952, 0xd615_4469_48ff_59d1, &[(0x458, 11), (0x920, 11), (0x1240, 27)]),
    // PS_CompositeNoise: 0x414 s11 <- 0x26c, 0x910 s11 <- 0x26c, 0x1270 s27 <- 0x22c.
    (7296, 0x647f_88fb_e0eb_82e7, &[(0x414, 11), (0x910, 11), (0x1270, 27)]),
    // PS_CompositeNMBNoise: 0x460 s11 <- 0x26c, 0x958 s11 <- 0x26c, 0x12b8 s27 <- 0x22c.
    (7360, 0x832f_8a4f_aac4_f4bf, &[(0x460, 11), (0x958, 11), (0x12b8, 27)]),
    // PS_CompositeDM: 0x420 s11 <- 0x26c, 0x8e8 s11 <- 0x26c, 0x1200 s43 <- 0x22c.
    (5888, 0x92cc_9787_45d9_ff21, &[(0x420, 11), (0x8e8, 11), (0x1200, 43)]),
    // PS_CompositeNMBDM: 0x470 s11 <- 0x26c, 0x938 s11 <- 0x26c, 0x1258 s43 <- 0x22c.
    (5952, 0x5d31_187e_e21e_0397, &[(0x470, 11), (0x938, 11), (0x1258, 43)]),
    // PS_CompositeNoiseDM: 0x450 s11 <- 0x26c, 0x948 s11 <- 0x26c, 0x12a8 s27 <- 0x22c.
    (7360, 0x33ee_0c14_5610_ff30, &[(0x450, 11), (0x948, 11), (0x12a8, 27)]),
    // PS_CompositeNMBNoiseDM: 0x49c s11 <- 0x26c, 0x998 s11 <- 0x26c, 0x12f8 s27 <- 0x22c.
    (7424, 0xdb43_9906_ab2e_fc9e, &[(0x49c, 11), (0x998, 11), (0x12f8, 27)]),
    // PS_CompositeMaskedLUTs: 0x414 s11 <- 0x26c, 0x910 s11 <- 0x26c, 0x1848 s27 <- 0x22c.
    (8768, 0x4948_6e8e_ead0_229b, &[(0x414, 11), (0x910, 11), (0x1848, 27)]),
    // PS_CompositeNMBMaskedLUTs: 0x460 s11 <- 0x26c, 0x958 s11 <- 0x26c, 0x1890 s27 <- 0x22c.
    (8832, 0x4d6c_466f_1806_0f0a, &[(0x460, 11), (0x958, 11), (0x1890, 27)]),
    // PS_CompositeDMMaskedLUTs: 0x450 s11 <- 0x26c, 0x948 s11 <- 0x26c, 0x1880 s27 <- 0x22c.
    (8832, 0x39bc_c800_033a_8770, &[(0x450, 11), (0x948, 11), (0x1880, 27)]),
    // PS_CompositeNMBDMMaskedLUTs: 0x49c s11 <- 0x26c, 0x998 s11 <- 0x26c, 0x18d0 s27 <- 0x22c.
    (8896, 0x6946_e105_aa2f_10b3, &[(0x49c, 11), (0x998, 11), (0x18d0, 27)]),
    // CS_ComputeLuminanceBilateralGrid: 0xdc s98 <- 0x2c.
    (2816, 0x7ebe_ae6e_3b6b_3fc3, &[(0xdc, 98)]),
];

/// The [`LAYER_SCALED`] loads of a program's code as stored.
pub(super) fn layer_scaled(code: &[u8]) -> &'static [(usize, u8)] {
    let (len, fnv) = (code.len(), code_key(code));
    LAYER_SCALED.iter().find(|e| e.0 == len && e.1 == fnv).map_or(&[], |e| e.2)
}

/// `LARP_NO_SCREEN_GRADIENT=1`: entries of [`CODE`]'s kind that leave out the title's screen
/// gradient (the dark top and bottom edges) in the twelve composite programs and in the
/// local-exposure grid built from the same colour; see the file. Off, they apply to no program,
/// so no translation and no cache key changes (local change, after sov87/hdr-larp's slider).
const NO_SCREEN_GRADIENT: &[Code] = include!("by_hash/no_screen_gradient.rs");

/// Whether `LARP_NO_SCREEN_GRADIENT=1` (local change); like [`no_vignette`], each listed
/// program's own key takes the entries that apply to it.
pub fn no_screen_gradient() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_NO_SCREEN_GRADIENT").is_some_and(|v| v == "1"))
}

/// The programs of [`NO_VIGNETTE`], in its order: (name, the hash the program is known by), for
/// the run's line ([`no_vignette_summary`]).
const NO_VIGNETTE_NAMES: [(&str, &str); 12] = [
    ("PS_Composite", "7c649c422f6208e4"),
    ("PS_CompositeDM", "bfd618d6a92d6fbd"),
    ("PS_CompositeNMB", "6318f669e4f17d65"),
    ("PS_CompositeNMBDM", "04162eaed327d750"),
    ("PS_CompositeNoise", "21da915f3071c7a5"),
    ("PS_CompositeNoiseDM", "0d516ef9c316e80e"),
    ("PS_CompositeNMBNoise", "5970ee6dbc47ec61"),
    ("PS_CompositeNMBNoiseDM", "edc1d860ca8cdb6f"),
    ("PS_CompositeMaskedLUTs", "be9c4e3519c1360a"),
    ("PS_CompositeDMMaskedLUTs", "7e423c68e6346a24"),
    ("PS_CompositeNMBMaskedLUTs", "31d25b75128c30a0"),
    ("PS_CompositeNMBDMMaskedLUTs", "7a5b7c591df68abf"),
];

/// Per [`NO_VIGNETTE`] entry: its program was looked up this run (a cache key or a
/// translation), and its code was patched by a translation this run (not served from the cache).
static NO_VIGNETTE_SEEN: [std::sync::atomic::AtomicBool; 12] =
    [const { std::sync::atomic::AtomicBool::new(false) }; 12];
static NO_VIGNETTE_PATCHED: [std::sync::atomic::AtomicBool; 12] =
    [const { std::sync::atomic::AtomicBool::new(false) }; 12];

/// Whether `LARP_NO_VIGNETTE=1` (local change). Not a global cache switch: each listed
/// program's own key takes the entry that applies to it ([`rules_for`]).
pub fn no_vignette() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_NO_VIGNETTE").is_some_and(|v| v == "1"))
}

/// Notes `rule` for the run's line when it is a [`NO_VIGNETTE`] entry.
fn note_vignette(rule: &Code, patched: bool) {
    use std::sync::atomic::Ordering;
    // (Twelve programs, several entries each, in the same order: entry i is program i % 12.)
    if let Some(i) = NO_VIGNETTE.iter().position(|c| std::ptr::eq(c, rule)).map(|i| i % NO_VIGNETTE_NAMES.len()) {
        NO_VIGNETTE_SEEN[i].store(true, Ordering::Relaxed);
        if patched {
            NO_VIGNETTE_PATCHED[i].store(true, Ordering::Relaxed);
        }
    }
}

/// `LARP_NO_VIGNETTE=1`: which listed composite programs this run met (by name and hash; each
/// "translated" when a translation this run patched it, "cached" when only its key was taken,
/// its kept translation patched by an earlier run), and how many listed ones it never met. None
/// with the switch off.
pub fn no_vignette_summary() -> Option<String> {
    use std::sync::atomic::Ordering;
    if !no_vignette() {
        return None;
    }
    let mut met = Vec::new();
    for (i, (name, hash)) in NO_VIGNETTE_NAMES.iter().enumerate() {
        if NO_VIGNETTE_SEEN[i].load(Ordering::Relaxed) {
            let how = if NO_VIGNETTE_PATCHED[i].load(Ordering::Relaxed) { "translated" } else { "cached" };
            met.push(format!("{name} {hash} ({how})"));
        }
    }
    let never = NO_VIGNETTE_NAMES.len() - met.len();
    Some(format!(
        "no vignette (LARP_NO_VIGNETTE=1): composite programs matched and patched this run {} of {}: [{}]; listed never seen {never}",
        met.len(),
        NO_VIGNETTE_NAMES.len(),
        met.join(", ")
    ))
}

/// The rules of [`CODE`] (and, switched on, [`NO_VIGNETTE`]) for a program's GFX10 code as
/// stored, on this host, in the table's order: a program may have several, each a stretch of
/// its own.
fn code_rules(code: &[u8]) -> impl Iterator<Item = &'static Code> {
    let (len, fnv) = (code.len(), code_key(code));
    let opt_in: &[Code] = if no_vignette() { NO_VIGNETTE } else { &[] };
    let grid: &[Code] = if no_vignette() { NO_VIGNETTE_GRID } else { &[] };
    let no_gradient: &[Code] = if no_screen_gradient() { NO_SCREEN_GRADIENT } else { &[] };
    CODE.iter()
        .chain(opt_in)
        .chain(grid)
        .chain(no_gradient)
        .filter(|r| r.every_host || super::host_uses_wave32())
        .filter(move |r| r.len == len && r.fnv == fnv)
}

/// `code` (a program's GFX10 code as stored) with what [`CODE`] replaces in that program on
/// this host.
pub(crate) fn replace_code(code: &mut [u8]) {
    let rules: Vec<&Code> = code_rules(code).collect();
    for rule in rules {
        note_vignette(rule, true);
        let words = rule.words.iter().copied().chain(std::iter::repeat(S_NOP));
        for (at, word) in (rule.from..rule.to).step_by(4).zip(words) {
            code[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
}

/// The FNV-1a (64-bit) of a program's code as stored: with the code's length, the key of a
/// [`Code`] rule.
pub fn code_key(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What is overridden for one program. The default overrides nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Rules {
    /// `ds_swizzle_b32` gives 0 for a source lane outside EXEC, as the ISA has it (the
    /// instruction reads `thread_valid[j] ? data[j] : 0`), where every lane of the wave walks
    /// the code and EXEC is each lane's guard. Without the rule a swizzle reads whatever the
    /// source lane's register holds.
    pub swizzle_exec: bool,
    /// Registers whose values coming into a join over one of its edges the console never
    /// reads ([`Unread`]): the lowering takes those edges for dead (`Lower::live_edges`), so a
    /// value without a host form there stops nothing. The entry's comment says why no lane
    /// that comes that way reads them.
    pub unread: &'static [Unread],
}

/// Registers no lane carries to a read over one edge into a join: the join's and the
/// predecessor's block, each by the offset of its first instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unread {
    pub join: usize,
    pub from: usize,
    pub regs: &'static [Reg],
}

/// (code hash, the saved container and the program's name, what is overridden).
const TABLE: &[(u64, &str, Rules)] = include!("by_hash/rules.rs");

/// The key of the program in `c`: see the module notes. None without a `DXIL` part.
fn key(c: &Container) -> Option<u64> {
    let code = c.part(FourCC::DXIL)?.data;
    let hash = blake3::hash(code);
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    Some(u64::from_be_bytes(first))
}

/// The rules of the program in `c`.
pub(super) fn rules(c: &Container) -> Rules {
    let Some(key) = key(c) else {
        return Rules::default();
    };
    let Some(row) = TABLE.iter().find(|row| row.0 == key) else {
        return Rules::default();
    };
    row.2
}

thread_local! {
    /// The rules of the program being emitted on this thread ([`enter`]).
    static CURRENT: std::cell::Cell<Rules> =
        const { std::cell::Cell::new(Rules { swizzle_exec: false, unread: &[] }) };
}

/// Restores the rules that held before [`enter`] when dropped.
pub(super) struct Entered(Rules);

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Makes `rules` the current ones on this thread until the result is dropped: the lowering
/// reads them ([`current`]) for every form of the program it tries.
pub(super) fn enter(rules: Rules) -> Entered {
    Entered(CURRENT.replace(rules))
}

/// The rules of the program being emitted on this thread; none outside [`enter`].
pub(super) fn current() -> Rules {
    CURRENT.get()
}

thread_local! {
    /// The hash of the program being emitted on this thread ([`enter_hash`]).
    static HASH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Restores the hash that held before [`enter_hash`] when dropped.
pub(super) struct EnteredHash(u64);

impl Drop for EnteredHash {
    fn drop(&mut self) {
        HASH.set(self.0);
    }
}

/// Makes `hash` ([`hash`]) the current program's on this thread until the result is dropped.
pub(super) fn enter_hash(hash: u64) -> EnteredHash {
    EnteredHash(HASH.replace(hash))
}

/// The hash of the program being emitted on this thread; 0 outside [`enter_hash`].
pub(super) fn current_hash() -> u64 {
    HASH.get()
}

/// What is done differently for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form. For a program whose wave is its unit of work (a tile, a probe):
    /// each half-wave on its own would compute half-tile results.
    WaveWide,
    /// A console wave64 compute program on a host of 32-lane waves: before any other form
    /// for such a host, the program as the console runs it with every thread carrying two
    /// console lanes (`lane_pairs` in the parent module). A host wave then is a whole console
    /// wave and gives the wave-wide values itself: no group barrier, no group memory but the
    /// dword the host waves count themselves with. The entry's comment names the wave-wide
    /// values and why each half-wave's own would be wrong.
    LanePairs,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: before any approximate form, the program as the console runs it. The
    /// per-lane branches around its wave-wide values are taken by the whole console wave
    /// (`widen` in the parent module, on the program with every skip left in), and the two
    /// host waves exchange those values through group memory. The entry's comment names the
    /// wave-wide values and why each half-wave's own would be wrong.
    ///
    /// Unlike [`Rule::WaveWide`] it is tried after the exact forms, with the resources
    /// (waterfall proofs) tracked on the per-lane form of the program and with the lowering's
    /// rules for console branches (`lower::with_console_branches`: lane loops kept whole in
    /// their regions, values made of scalars read without an exchange).
    ConsoleBranches,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form – and its first-lane reads of values made of scalars alone
    /// given as what each thread's scalars make (`lower::with_made`, `made`), with no
    /// exchange. For a program whose wave is its unit of work: each half-wave on its own would
    /// compute half-wave results.
    ///
    /// Not `emit`'s own wave-wide form, which starts from the program with its skips left
    /// out: there a wave with no lane in EXEC walks into loops the console never enters with
    /// EXEC empty, and a loop left by a VCC test (`s_cbranch_vccz` back while no lane's compare
    /// holds) never ends, since no lane's compare can hold. It runs to the iteration limit
    /// with every group barrier inside it, which is what stood on the card in four runs
    /// (`ptfx_CS_lightAtlas_Sprite`, 0x3898..0x612c, entered with the skip at 0x377c gone).
    WaveWideMade,
    /// A console wave64 compute program on a host of 32-lane waves whose only wave-wide values
    /// are the allocation idiom's (`lower::wave_local` proves it, or the rule does nothing):
    /// before any other form, each host wave as a wave of its own (`lower::with_local_waves`).
    /// Each host wave counts its own lanes and reserves its own slots with its own atomic add:
    /// no group barrier and no group memory but the dword the host waves count themselves with.
    /// For a program whose first form translates, with the two host waves exchanging lane masks
    /// and the reservation's base through group memory, and loses one host wave's slots on a
    /// host: the entry's comment says what was seen.
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("by_hash/whole.rs");

/// Programs whose LDS reads stay inside the group's memory in the lanes outside EXEC
/// (`lower::with_idle_lds_reads`). Each of them runs on a host of 32-lane waves in a form that
/// leaves skips or early-outs out, so that every lane walks to the group barriers its LDS
/// accesses need; the lanes the console keeps out of a region then stand at its `ds_read`s
/// with whatever their address registers last held (the places of each program with its
/// entries).
// The same holds for every program that reads LDS under a guard; the rule is by hash only so
// that the other programs' translations stay as they are.
const IDLE_LDS_READS: &[u64] = include!("by_hash/idle_lds_reads.rs");

/// Whether the program in `c` is one of [`IDLE_LDS_READS`].
pub(super) fn idle_lds_reads(c: &Container) -> bool {
    idle_lds_reads_of(hash(c))
}

fn idle_lds_reads_of(h: u64) -> bool {
    IDLE_LDS_READS.contains(&h)
}

/// Programs that are one console wave per group and keep wave-uniform data in VGPRs: the
/// lowering asks [`super::alike`] what every lane of the console wave holds alike and which
/// blocks the wave reaches together, instead of the plainer `lower::lane_uniform` and
/// `lower::all_lane_blocks`. A first-lane read of a value alike in every lane is then the
/// lane's own value (no exchange), and a branch on such values is one the wave takes
/// together (the two host waves can meet behind it).
const ALIKE: &[u64] = include!("by_hash/alike.rs");

/// Programs whose LDS is read and written in one lane-branch region that only lanes of one
/// half of the console wave enter (`lower::lds_meetings` with the lane's number): one host wave
/// holds all of them, and the halves meet before and after the region.
const HALF_WAVE_LDS: &[u64] = include!("by_hash/half_wave_lds.rs");

/// Programs whose lane reads (`v_readlane_b32` at a lane of the other host wave, in a block
/// every lane runs) that stand together in one block share their two group barriers, one LDS
/// dword each (`Lower::lane_reads`).
const BATCHED_LANE_READS: &[u64] = include!("by_hash/batched_lane_reads.rs");

/// Programs that load a 4-dword buffer view from their table only to read its record count
/// (dword 2) as a number, and use the view for nothing else (`Lower::descriptor_data`): the
/// count is the host view's size over the stride of the program's used-resource entry, as for
/// a view an instruction uses.
const COUNTED_VIEWS: &[u64] = include!("by_hash/counted_views.rs");

/// Programs whose immediate sampler is one of two constants by the branch the wave took
/// (`Lower::chosen_samplers`): each constant gets a static sampler of its own, the sample is made
/// with each at the same place and coordinates, and each channel is taken from the sample of the
/// edge the wave came into the join by. The host has no sampler handle that control flow picks
/// (neither a phi nor a select of handles), so the program does not translate otherwise. What
/// the console code does, and the places of each program: with the entries.
const CHOSEN_SAMPLERS: &[u64] = include!("by_hash/chosen_samplers.rs");

/// Programs of several console waves per group, on a host of 32-lane waves, whose LDS needs no
/// barrier beyond the console's own when each host wave runs as a wave of its own (local waves,
/// `lower::with_local_waves`): between two of the console's `s_barrier`s, every LDS dword that
/// one lane writes and another lane reads is touched only by atomics, or by one lane alone. The
/// two host waves of a console wave then keep every order the program relies on without the
/// group barriers a console wave split in two otherwise gets before its LDS accesses
/// (`lower::lds_meetings`), and the wave-wide values are the allocation idiom's, whose
/// reservation may be an atomic add on a counter in LDS (`lower::wave_local`), shared by the
/// whole group as a buffer counter is by every group. These programs' local waves reserve no
/// exchange dwords. (The host waves' own count, `wave_base`, keeps its barrier in the prologue.)
///
/// The number is the LDS the program's own arrays take, in dwords (the console allocates in
/// 512-byte steps): the dword the host waves count themselves with (`wave_base`) goes after it,
/// inside the 32 KiB a host group may have. Every form of the program gets its LDS cut to that
/// number, so the program must not reach past it: say in the entry what bounds its addresses.
const OWN_BARRIERS: &[(u64, u32)] = include!("by_hash/own_barriers.rs");

/// Pixel programs whose unordered views are all rasterizer ordered on the console (its
/// primitive-ordered section, which waits for the earlier overlapping waves before it reads
/// and writes them): every UAV handle of the program is declared rasterizer ordered
/// (`Shader::heap_handle`). What in the console code shows which views the section orders:
/// with the entries.
const ORDERED_VIEWS: &[u64] = include!("by_hash/ordered_views.rs");

/// Compute programs whose LDS atomic adds (`ds_add_u32`, `ds_add_rtn_u32`) are emitted as a
/// compare-exchange loop on the dword (`lower::Lower::lds_exchanged_add`) instead of an
/// `atomicrmw add`: the same value stored, the same old value returned, for a host driver that
/// refuses the pipeline of the program with the atomic add. What the program adds and what
/// the driver refuses: with the entries.
const EXCHANGED_ADDS: &[u64] = include!("by_hash/exchanged_adds.rs");

/// The lowering details switched on for one program. The default switches nothing on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lowering {
    /// [`ALIKE`].
    pub alike: bool,
    /// [`HALF_WAVE_LDS`].
    pub halves: bool,
    /// [`BATCHED_LANE_READS`].
    pub batch: bool,
    /// [`COUNTED_VIEWS`].
    pub counted: bool,
    /// [`CHOSEN_SAMPLERS`].
    pub chosen_samplers: bool,
    /// [`OWN_BARRIERS`]: the dwords of LDS the program's own arrays take.
    pub own_barriers: Option<u32>,
    /// [`ORDERED_VIEWS`].
    pub ordered_views: bool,
    /// [`EXCHANGED_ADDS`].
    pub exchanged_adds: bool,
    /// Table view containing a scalar unsigned UAV: user-data index and table dword.
    pub uint_buffer: Option<(u8, u32)>,
    /// [`LAYER_SCALED`]: set by the caller from the program's code (local change).
    pub layer_scaled: &'static [(usize, u8)],
    /// Table view of a constant-cost local shadow final atlas (Atlas B) whose
    /// console 6+2 `sqrt(v)` byte stores are repacked to linear visibility
    /// (`(round(63 * v) << 2) | class`): user-data index and table dword.
    pub linear_shadow_atlas_b: Option<(u8, u32)>,
}

/// The lowering details of the program in `c`.
pub(super) fn lowering(c: &Container) -> Lowering {
    lowering_of(hash(c))
}

fn lowering_of(h: u64) -> Lowering {
    Lowering {
        alike: ALIKE.contains(&h),
        halves: HALF_WAVE_LDS.contains(&h),
        batch: BATCHED_LANE_READS.contains(&h),
        counted: COUNTED_VIEWS.contains(&h),
        chosen_samplers: CHOSEN_SAMPLERS.contains(&h),
        own_barriers: OWN_BARRIERS.iter().find(|e| e.0 == h).map(|e| e.1),
        ordered_views: ORDERED_VIEWS.contains(&h),
        exchanged_adds: EXCHANGED_ADDS.contains(&h),
        // The shadow and raster classifiers access packed tile flags through R32_UINT.
        uint_buffer: matches!(h, 0x9991e29feaa26e3e | 0x67353810417f6c19 | 0x4e9b58cc637d9272)
            .then_some((4, 480)),
        layer_scaled: &[],
        // CS_TraceShadowRays_ScreenSpaceOnly{FullRes,Checkerboard} write Atlas A
        // (+0x140, dword 80) and final Atlas B (+0x160, dword 88) directly while
        // bypassing the PoissonDisc denoisers. Repack Atlas B to linear visibility
        // so TL_PS_* (which reads byte / 255) and next-frame history reads match
        // the 7 HLSL replacements (#2806, #3096).
        linear_shadow_atlas_b: matches!(h, 0xeb9a_057a_81d1_8c42 | 0xe6ac_855a_4cdd_b16d)
            .then_some((5, 88)),
    }
}

thread_local! {
    /// The lowering details of the program being emitted on this thread ([`enter_lowering`]).
    static LOWERING: std::cell::Cell<Lowering> =
        const { std::cell::Cell::new(Lowering {
            alike: false,
            halves: false,
            batch: false,
            counted: false,
            chosen_samplers: false,
            own_barriers: None,
            ordered_views: false,
            exchanged_adds: false,
            uint_buffer: None,
            layer_scaled: &[],
            linear_shadow_atlas_b: None,
        }) };
}

/// Restores the details that held before [`enter_lowering`] when dropped.
pub(super) struct EnteredLowering(Lowering);

impl Drop for EnteredLowering {
    fn drop(&mut self) {
        LOWERING.set(self.0);
    }
}

/// Makes `l` the current details on this thread until the result is dropped: the lowering
/// reads them ([`current_lowering`]) for every form of the program it tries.
pub(super) fn enter_lowering(l: Lowering) -> EnteredLowering {
    EnteredLowering(LOWERING.replace(l))
}

/// The lowering details of the program being emitted on this thread; none outside
/// [`enter_lowering`].
pub(super) fn current_lowering() -> Lowering {
    LOWERING.get()
}

/// Programs whose stripped forms (`ir::without_early_outs`, `ir::without_skips`, alone or under
/// the wave-wide branches) keep each `s_cbranch_execz` they leave out as a mark, and keep a wave
/// that has no lane left there from what the console does not run behind it (`ir::gone_on`,
/// `lower::Lower::gone`): at an early-out it ends; behind a skip it loads and stores nothing and
/// leaves every loop at its next test. What in the console code asks for it: with the entries.
///
/// Keyed by hash so that no other program reaches the code: CS_ClusterLightsWorldSpace
/// (d3e5b737ea7cc150), whose APPROXIMATE local-waves form also leaves early-outs out, chose
/// another form with it and stays as it was.
pub(super) const STRIPPED_GONE: &[u64] = include!("by_hash/stripped_gone.rs");

/// Whether the program in `c` is one of [`STRIPPED_GONE`].
pub(super) fn stripped_gone(c: &Container) -> bool {
    stripped_gone_of(hash(c))
}

fn stripped_gone_of(h: u64) -> bool {
    STRIPPED_GONE.contains(&h)
}

/// The hash `c` is known by, as a number (its 16 hex digits).
pub(super) fn hash(c: &Container) -> u64 {
    let h = blake3::hash(c.raw);
    u64::from_be_bytes(h.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// The rule for the program in `c`, if it has one.
pub(super) fn rule(c: &Container) -> Option<Rule> {
    rule_of(hash(c))
}

fn rule_of(h: u64) -> Option<Rule> {
    WHOLE.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// [`rules_for`] of a program no table names.
pub const NO_RULES: [u8; 32] = [0; 32];

/// The rules by hash that apply to the program in `container`, as one digest of their values
/// (not of their source text, so that a comment or the order of a table's entries changes
/// nothing): what each lookup above gives for it, the same lookups [`super::translate`]
/// consults, and the [`super::sites`] entry ([`super::sites::feed`]), each in a canonical
/// encoding behind a tag of its own; [`NO_RULES`] when none applies. The shader cache keys
/// each translation on it (`larp-gpu` `shader_cache`), and the tables' data files
/// (`by_hash/`, `sites/`) are not among the translator's sources ([`crate::sources`]): an
/// entry edited, added or removed changes the key of the programs it applies to and of no
/// other. What an entry's fields mean is this file's and the lowering's code, which are.
pub fn rules_for(container: &[u8]) -> [u8; 32] {
    let Ok(c) = Container::parse(container) else {
        return NO_RULES;
    };
    let h = hash(&c);
    let mut f = Feed(blake3::Hasher::new());
    let mut any = false;
    // [`CODE`], by the code of the program `translate` builds from
    // (`NativeProgram::patched_code`), on this host
    let program = super::translated_program(&c).ok();
    for rule in program.iter().flat_map(|p| code_rules(&p.code)) {
        note_vignette(rule, false);
        let Code { len, fnv, from, to, words, every_host } = rule;
        f.u64(1);
        f.usize(*len);
        f.u64(*fnv);
        f.usize(*from);
        f.usize(*to);
        f.list(words, |f, &w| f.u32(w));
        f.bool(*every_host);
        any = true;
    }
    // [`LAYER_SCALED`] (local change), by the code as stored
    for p in &program {
        let scaled = layer_scaled(&p.code);
        if !scaled.is_empty() {
            f.u64(3);
            f.list(scaled, |f, &(at, sgpr)| {
                f.usize(at);
                f.u32(u32::from(sgpr));
            });
            any = true;
        }
    }
    // [`TABLE`], by the code's key
    let r = rules(&c);
    if r != Rules::default() {
        let Rules { swizzle_exec, unread } = r;
        f.u64(2);
        f.bool(swizzle_exec);
        f.list(unread, |f, u| {
            let Unread { join, from, regs } = u;
            f.usize(*join);
            f.usize(*from);
            f.list(regs, |f, &r| f.reg(r));
        });
        any = true;
    }
    // [`WHOLE`]
    if let Some(rule) = rule_of(h) {
        f.u64(3);
        f.u64(match rule {
            Rule::WaveWide => 0,
            Rule::LanePairs => 1,
            Rule::ConsoleBranches => 2,
            Rule::WaveWideMade => 3,
            Rule::LocalWaves => 4,
        });
        any = true;
    }
    // the lowering lists
    let l = lowering_of(h);
    if l != Lowering::default() {
        feed_lowering(l, &mut f);
        any = true;
    }
    if idle_lds_reads_of(h) {
        f.u64(5);
        any = true;
    }
    if stripped_gone_of(h) {
        f.u64(6);
        any = true;
    }
    // (tag 7)
    any |= super::sites::feed(h, &mut f);
    if any { *f.0.finalize().as_bytes() } else { NO_RULES }
}

/// The encoding [`rules_for`] digests: every number as 8 bytes little-endian, a list with its
/// length first, a choice by a number of its own.
pub(super) struct Feed(blake3::Hasher);

fn feed_lowering(l: Lowering, f: &mut Feed) {
    let Lowering {
        alike,
        halves,
        batch,
        counted,
        chosen_samplers,
        own_barriers,
        ordered_views,
        exchanged_adds,
        uint_buffer,
        linear_shadow_atlas_b,
        layer_scaled: _,
    } = l;
    f.u64(4);
    for on in [alike, halves, batch, counted, chosen_samplers] {
        f.bool(on);
    }
    match own_barriers {
        None => f.u64(0),
        Some(dwords) => {
            f.u64(1);
            f.u32(dwords);
        }
    }
    f.bool(ordered_views);
    f.bool(exchanged_adds);
    if let Some((user_data, dword)) = uint_buffer {
        f.u64(8);
        f.u64(u64::from(user_data));
        f.u32(dword);
    }
    if let Some((user_data, dword)) = linear_shadow_atlas_b {
        f.u64(9);
        f.u64(u64::from(user_data));
        f.u32(dword);
    }
}

impl Feed {
    pub(super) fn u64(&mut self, v: u64) {
        self.0.update(&v.to_le_bytes());
    }

    pub(super) fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    pub(super) fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }

    pub(super) fn u8(&mut self, v: u8) {
        self.u64(u64::from(v));
    }

    pub(super) fn bool(&mut self, v: bool) {
        self.u64(u64::from(v));
    }

    pub(super) fn reg(&mut self, r: Reg) {
        match r {
            Reg::S(n) => {
                self.u64(0);
                self.u8(n);
            }
            Reg::Scc => self.u64(1),
            Reg::V(n) => {
                self.u64(2);
                self.u8(n);
            }
        }
    }

    pub(super) fn list<T>(&mut self, items: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            each(self, item);
        }
    }
}

#[cfg(test)]
mod tests {
    /// Every vignette strength load is listed for the 13 programs, 3 in each composite.
    #[test]
    fn layer_scaled_loads_cover_the_composites_and_the_grid() {
        assert_eq!(LAYER_SCALED.len(), 13);
        assert_eq!(LAYER_SCALED.iter().filter(|e| e.2.len() == 3).count(), 12);
        assert!(LAYER_SCALED.iter().all(|e| e.2.iter().all(|&(at, _)| at % 4 == 0 && at < e.0)));
    }

    /// Every screen-gradient entry swaps one 4-byte multiply in place, 6 in each of 13 programs.
    #[test]
    fn screen_gradient_entries_are_six_single_words_a_program() {
        let mut per: std::collections::HashMap<(usize, u64), usize> = Default::default();
        for c in NO_SCREEN_GRADIENT {
            assert_eq!((c.to - c.from, c.words.len()), (4, 1));
            assert!(c.to <= c.len && c.from % 4 == 0);
            *per.entry((c.len, c.fnv)).or_default() += 1;
        }
        assert_eq!(per.len(), 13);
        assert!(per.values().all(|&n| n == 6));
    }

    use super::*;

    /// Each program once per table: of a hash [`TABLE`], [`WHOLE`] or [`OWN_BARRIERS`] names
    /// twice only the first entry would be read, and a list that names one twice holds a copy
    /// meant for another program. ([`CODE`] may hold several stretches of one program's code.)
    /// The tables are grouped by program family, not sorted; lookups and [`rules_for`] do not
    /// depend on the order.
    #[test]
    fn tables_name_each_program_once() {
        let tables: [(&str, Vec<u64>); 12] = [
            ("TABLE", TABLE.iter().map(|e| e.0).collect()),
            ("WHOLE", WHOLE.iter().map(|e| e.0).collect()),
            ("OWN_BARRIERS", OWN_BARRIERS.iter().map(|e| e.0).collect()),
            ("IDLE_LDS_READS", IDLE_LDS_READS.to_vec()),
            ("ALIKE", ALIKE.to_vec()),
            ("HALF_WAVE_LDS", HALF_WAVE_LDS.to_vec()),
            ("BATCHED_LANE_READS", BATCHED_LANE_READS.to_vec()),
            ("COUNTED_VIEWS", COUNTED_VIEWS.to_vec()),
            ("CHOSEN_SAMPLERS", CHOSEN_SAMPLERS.to_vec()),
            ("ORDERED_VIEWS", ORDERED_VIEWS.to_vec()),
            ("EXCHANGED_ADDS", EXCHANGED_ADDS.to_vec()),
            ("STRIPPED_GONE", STRIPPED_GONE.to_vec()),
        ];
        for (name, table) in tables {
            let mut seen = std::collections::HashSet::new();
            let twice: Vec<String> = table
                .iter()
                .filter(|&&h| !seen.insert(h))
                .map(|h| format!("{h:016x}"))
                .collect();
            assert!(twice.is_empty(), "{name} names {twice:?} more than once");
        }
    }

    #[test]
    fn linear_shadow_atlas_b_targets_both_screenspace_writers_and_affects_digest() {
        for hash in [0xeb9a_057a_81d1_8c42, 0xe6ac_855a_4cdd_b16d] {
            let l = lowering_of(hash);
            assert_eq!(l.linear_shadow_atlas_b, Some((5, 88)), "hash {hash:016x}");
        }
        assert_eq!(lowering_of(0).linear_shadow_atlas_b, None);

        let digest_of = |l: Lowering| {
            let mut f = Feed(blake3::Hasher::new());
            feed_lowering(l, &mut f);
            *f.0.finalize().as_bytes()
        };
        let base = digest_of(Lowering::default());
        let atlas_b = digest_of(Lowering {
            linear_shadow_atlas_b: Some((5, 88)),
            ..Lowering::default()
        });
        let uint_buf = digest_of(Lowering {
            uint_buffer: Some((5, 88)),
            ..Lowering::default()
        });
        assert_ne!(atlas_b, base);
        assert_ne!(atlas_b, uint_buf);
        assert_ne!(atlas_b, NO_RULES);
    }
}
