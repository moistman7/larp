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
//!   [`BOUNDED_SCALAR_READS`], [`ROUNDED_POINT_SAMPLES`], [`STRIPPED_GONE`]): a
//!   form chosen for the program in `emit`, or a lowering detail ([`rule_of`], [`idle_lds_reads`],
//!   [`lowering_of`], [`stripped_gone`]: the lists' analyses are general, the lists say for which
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
    layer_scaled_for_key(code.len(), code_key(code))
}

/// [`layer_scaled`] of a program whose code has `len` bytes and [`code_key`] `fnv`.
fn layer_scaled_for_key(len: usize, fnv: u64) -> &'static [(usize, u8)] {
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
    code_rules_for_key(code.len(), code_key(code))
}

/// [`code_rules`] of a program whose code has `len` bytes and [`code_key`] `fnv`.
fn code_rules_for_key(len: usize, fnv: u64) -> impl Iterator<Item = &'static Code> {
    let opt_in: &[Code] = if no_vignette() { NO_VIGNETTE } else { &[] };
    let grid: &[Code] = if no_vignette() { NO_VIGNETTE_GRID } else { &[] };
    let no_gradient: &[Code] = if no_screen_gradient() { NO_SCREEN_GRADIENT } else { &[] };
    let wave32 = super::host_uses_wave32();
    CODE.iter()
        .chain(opt_in)
        .chain(grid)
        .chain(no_gradient)
        .filter(move |r| r.every_host || wave32)
        .filter(move |r| r.len == len && r.fnv == fnv)
}

/// LDS a program takes that its console header does not give it: what a [`CODE`] entry of the
/// same program needs beyond the console's allocation. The key is the [`CODE`] one (the length
/// and FNV-1a of the code as stored), so the size goes with the code that needs it. (From Nerr
/// 5.1's reflection fix, global illumination high and ultra.)
const LDS_BYTES: &[(usize, u64, u32)] = &[
    // CS_TemporalResolve2_Opaque_FrameStatistics: the 192-entry cache of its [`CODE`] entries
    // (12-byte entries at 4..2308, 4-byte ones at 2308..3076, the counter at 0).
    (8512, 0x425f_4f8e_ab8c_7578, 3584),
    // CS_TemporalResolve1_Alpha: the same cache in its [`CODE`] entries.
    (9728, 0x4a91_3b36_d8c4_f41d, 3584),
];

/// The LDS bytes [`LDS_BYTES`] gives the program whose GFX10 code as stored is `code`, if any.
pub(crate) fn lds_bytes(code: &[u8]) -> Option<u32> {
    let (len, fnv) = (code.len(), code_key(code));
    LDS_BYTES.iter().find(|e| e.0 == len && e.1 == fnv).map(|e| e.2)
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

pub(super) fn idle_lds_reads_of(h: u64) -> bool {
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

/// Programs whose point samples through an immediate sampler that rounds (truncation bit clear)
/// move their coordinates up by 1/512 of a texel, half the 1/256 grid read back on PC RDNA2 (the
/// console's own is not measured), so the host reads the texel that grid rounds to at an edge
/// (`lower`, `point_rounds`). Each entry's comment says which samples read at texel edges and
/// what reading the texel before them breaks.
const ROUNDED_POINT_SAMPLES: &[u64] = include!("by_hash/rounded_point_samples.rs");
/// Programs whose scalar buffer reads (`s_buffer_load_dword*`) of a table's SRV at an offset
/// the code computes must stop at the title's view (`Lower::smem`): each such entry is taken
/// as a slot alone (`HostShader::slot_views`), so the host binds a raw view with the title's
/// bounds and D3D12 gives zero past it, as the console's range check does. Elsewhere the
/// entry may be served from the whole-heap view (`BYTES_IN_HEAP`), which keeps the view's
/// start but not its end. What the program reads past its view: with the entries.
const BOUNDED_SCALAR_READS: &[u64] = include!("by_hash/bounded_scalar_reads.rs");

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
    /// [`ROUNDED_POINT_SAMPLES`].
    pub rounded_points: bool,
    /// [`BOUNDED_SCALAR_READS`].
    pub bounded_scalar_reads: bool,
    /// Table view containing a scalar unsigned UAV: user-data index and table dword.
    pub uint_buffer: Option<(u8, u32)>,
    /// [`LAYER_SCALED`]: set by the caller from the program's code (local change).
    pub layer_scaled: &'static [(usize, u8)],
    /// Table view of a constant-cost local shadow final atlas (Atlas B) whose
    /// console 6+2 `sqrt(v)` byte stores are repacked to linear visibility
    /// (`(round(63 * v) << 2) | class`): user-data index and table dword.
    pub linear_shadow_atlas_b: Option<(u8, u32)>,
    /// [`PAIR_SYNCED`]: the two host waves of a console wave meet each other, not the
    /// group, where the translation makes them meet (`Lower::pair_meet`).
    pub pair_sync: bool,
}

#[cfg(test)]
thread_local! {
    /// What [`lowering_of`] gives every program on this thread instead ([`set_test_lowering`]).
    static TEST_LOWERING: std::cell::Cell<Option<Lowering>> = const { std::cell::Cell::new(None) };
}

/// Makes [`lowering_of`] give `l` for every program on this thread (None: by hash again); returns
/// what held before.
#[cfg(test)]
pub(super) fn set_test_lowering(l: Option<Lowering>) -> Option<Lowering> {
    TEST_LOWERING.replace(l)
}

pub(super) fn lowering_of(h: u64) -> Lowering {
    #[cfg(test)]
    if let Some(l) = TEST_LOWERING.get() {
        return l;
    }
    Lowering {
        alike: ALIKE.contains(&h),
        halves: HALF_WAVE_LDS.contains(&h),
        batch: BATCHED_LANE_READS.contains(&h),
        counted: COUNTED_VIEWS.contains(&h),
        chosen_samplers: CHOSEN_SAMPLERS.contains(&h),
        own_barriers: OWN_BARRIERS.iter().find(|e| e.0 == h).map(|e| e.1),
        ordered_views: ORDERED_VIEWS.contains(&h),
        exchanged_adds: EXCHANGED_ADDS.contains(&h),
        rounded_points: ROUNDED_POINT_SAMPLES.contains(&h),
        bounded_scalar_reads: BOUNDED_SCALAR_READS.contains(&h),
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
        pair_sync: PAIR_SYNCED.contains(&h),
    }
}

/// Local change (from Nerr 2026.12.10-r6-rc-phys1ks): #432's six tiled sun-shadow programs.
/// In their stripped form a console wave can leave early while the group's other waves go on
/// to more group barriers, which D3D12 leaves undefined; it drew blocks of light around
/// characters with RT on (`fa0bd10a` on an RTX 4090 / 617.42, Windows). Every barrier outside
/// the entry block becomes a meeting of the two 32-lane host waves of one console wave
/// (`Lower::pair_meet`), as proposed in #432's discussion.
const PAIR_SYNCED: [u64; 6] = [
    0xf133e35efed2a48a, // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    0x20b78ee12ecdb57d, // CS_ShadowRenderTiledCascadesCBPPPC
    0xce79e9eba7ae0348, // CS_ShadowRenderTiledCascadesPPPC
    0xfa0bd10a35bfef3c, // CS_ShadowRenderTiledMiscAlphaPPPC
    0x922e1d0ee1e19a85, // CS_ShadowRenderTiledCascadesAlphaCB
    0xbe6ce5d849d51127, // CS_ShadowRenderTiledCascadesCB
];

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
            rounded_points: false,
            bounded_scalar_reads: false,
            uint_buffer: None,
            layer_scaled: &[],
            linear_shadow_atlas_b: None,
            pair_sync: false,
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

pub(super) fn stripped_gone_of(h: u64) -> bool {
    STRIPPED_GONE.contains(&h)
}

/// The hash `c` is known by, as a number (its 16 hex digits).
pub(super) fn hash(c: &Container) -> u64 {
    let h = blake3::hash(c.raw);
    u64::from_be_bytes(h.as_bytes()[..8].try_into().expect("8 bytes"))
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_RULE: std::cell::Cell<Option<Rule>> = const { std::cell::Cell::new(None) };
}

pub(super) fn rule_of(h: u64) -> Option<Rule> {
    #[cfg(test)]
    if let Some(rule) = TEST_RULE.get() {
        return Some(rule);
    }
    rule_for_host(h, super::host_nvidia())
}

fn rule_for_host(h: u64, nvidia: bool) -> Option<Rule> {
    // CS_ShadowRenderTiledCascadesAlphaCB chooses a filter for the whole console wave.
    // On NVIDIA keep both halves in that decision when targeting 32-lane waves.
    if h == 0x922e_1d0e_e1e1_9a85 && nvidia {
        return Some(Rule::LanePairs);
    }
    WHOLE.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// [`rules_for`] of a program no table names.
pub const NO_RULES: [u8; 32] = [0; 32];

fn scoped_digest(cell: &'static std::sync::OnceLock<[u8; 32]>, text: &'static str) -> &'static [u8; 32] {
    cell.get_or_init(|| *blake3::hash(text.as_bytes()).as_bytes())
}

fn scoped_rayquery_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_RAYQUERY)
}

fn scoped_alike_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_ALIKE)
}

fn scoped_own_bits_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_OWN_BITS)
}

fn scoped_sites_plan_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_SITES_PLAN)
}

fn scoped_pairs_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_PAIRS)
}

fn scoped_intersect_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_INTERSECT)
}

fn scoped_perm_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_PERM)
}

fn scoped_counted_digest() -> &'static [u8; 32] {
    static DIGEST: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    scoped_digest(&DIGEST, crate::SCOPED_COUNTED)
}

pub(super) fn tag13_gate(program: &crate::native::NativeProgram, host_wave32: bool) -> bool {
    host_wave32
        && program.wave64
        && matches!(
            program.io,
            crate::native::StageIo::Cs(cs) if cs.threads.iter().product::<u32>() > 32
        )
}

/// The rules by hash and optional subsystem sources that apply to `container`,
/// as one digest (tags 1–7 for rules/tables, and tags 11–17 for scoped
/// subsystems: `rayquery.rs` + `sites/plan.rs` for `sites`, `alike.rs` for
/// `ALIKE`, `own_bits.rs` for wave64 CS > 32 threads on wave32 hosts,
/// `bitcode/pairs.rs` for `Rule::LanePairs` on wave64 CS targeting wave32,
/// `intersect.rs` for BVH ops, `lower/perm.rs` for `v_perm_b32`/`v_movrel*`,
/// and `counted.rs` for backward branches); [`NO_RULES`] when none applies.
pub fn rules_for(container: &[u8]) -> [u8; 32] {
    let Ok(c) = Container::parse(container) else {
        return NO_RULES;
    };
    let h = hash(&c);
    let program = super::translated_program(&c).ok();
    let r = rules(&c);
    let may_retry_wave32 = super::lower::host_runs_wave64() && !super::host_uses_wave32();
    host_rules_digest(h, program.as_ref(), r, may_retry_wave32)
}

/// [`rules_digest`] on this host. `may_retry_wave32`: the host's widest waves are 64 lanes
/// and it runs waves of 32 too (AMD RDNA), so `translate` may translate a program once more
/// with the forms for 32 lanes (`lower::with_forced_wave32`). The rules and scoped sources
/// that retry runs through (the 32-lane CODE rules, `own_bits.rs`, `bitcode/pairs.rs`) are
/// then in the digest as well, or an edit to them alone would serve the retried programs a
/// translation made before it. The digest is the host's own wherever the two agree.
fn host_rules_digest(
    h: u64,
    program: Option<&crate::native::NativeProgram>,
    r: Rules,
    may_retry_wave32: bool,
) -> [u8; 32] {
    let code = program.and_then(|p| Some((u32::try_from(p.code.len()).ok()?, code_key(&p.code))));
    cached_rules_digest(h, code, ProgramFacts::of(program), r, may_retry_wave32)
}

fn cached_rules_digest(
    h: u64,
    code: Option<CodeKey>,
    facts: ProgramFacts,
    r: Rules,
    may_retry_wave32: bool,
) -> [u8; 32] {
    let digest = |host_wave32| rules_digest_with_scoped(
        h, code, facts, r, host_wave32,
        scoped_rayquery_digest(), scoped_sites_plan_digest(), scoped_alike_digest(),
        scoped_own_bits_digest(), scoped_pairs_digest(), scoped_intersect_digest(),
        scoped_perm_digest(), scoped_counted_digest(),
        #[cfg(test)]
        None,
    );
    let own = digest(super::host_uses_wave32());
    if !may_retry_wave32 {
        return own;
    }
    let forced = super::lower::with_forced_wave32(|| digest(true));
    if forced == own {
        return own;
    }
    let mut both = blake3::Hasher::new();
    both.update(&own);
    both.update(&forced);
    *both.finalize().as_bytes()
}

/// The `(length, [`code_key`])` of a program's code as stored, which picks its [`CODE`] rules.
pub type CodeKey = (u32, u64);

/// What the scoped tags 13–17 of [`rules_for`] read of the program `translate` builds from,
/// beside its hash and the host. A pure function of the container and the host's wave size,
/// so the shader cache (`larp-gpu` `shader_cache`), whose key holds both, keeps it with a
/// translation and checks a warm entry's rules with it ([`rules_for_with_code`]) without
/// decoding the program again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramFacts {
    own_bits: bool,
    pairs_target: bool,
    bvh: bool,
    perm: bool,
    backward_branch: bool,
}

impl ProgramFacts {
    /// Of no program: every scoped source that could apply does (`CodeFeatures::ALL`).
    const UNKNOWN: Self = Self { own_bits: false, pairs_target: true, bvh: true, perm: true, backward_branch: true };

    /// Keep wave32 eligibility even on a wave64 host that may retry.
    pub fn of(program: Option<&crate::native::NativeProgram>) -> Self {
        let Some(p) = program else { return Self::UNKNOWN };
        let features = crate::gfx10::scan_features(&p.patched_code());
        Self {
            own_bits: tag13_gate(p, true),
            pairs_target: p.stage == crate::native::HwStage::Cs && p.wave64,
            bvh: features.bvh,
            perm: features.perm_or_indexed_vgpr,
            backward_branch: features.backward_branch,
        }
    }

    /// As 5 bits, for a cache entry.
    pub fn bits(self) -> u8 {
        u8::from(self.own_bits)
            | u8::from(self.pairs_target) << 1
            | u8::from(self.bvh) << 2
            | u8::from(self.perm) << 3
            | u8::from(self.backward_branch) << 4
    }

    /// Of [`Self::bits`]; `None` for bits it never sets.
    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits < 1 << 5).then_some(Self {
            own_bits: bits & 1 != 0,
            pairs_target: bits & 1 << 1 != 0,
            bvh: bits & 1 << 2 != 0,
            perm: bits & 1 << 3 != 0,
            backward_branch: bits & 1 << 4 != 0,
        })
    }
}

/// Whether an explicit program rule takes precedence over the scalar-load skip retry.
pub(super) fn has_program_rules(c: &Container, program: &crate::native::NativeProgram) -> bool {
    let h = hash(c);
    rules(c) != Rules::default()
        || rule_of(h).is_some()
        || lowering_of(h) != Lowering::default()
        || idle_lds_reads_of(h)
        || stripped_gone_of(h)
        || super::sites::listed(h)
        || code_rules(&program.code).next().is_some()
}

/// The digest of the rules of tags 2–7 alone (the tables, [`WHOLE`], the lowering lists and
/// the [`super::sites`] entry): what the program's hash picks, known without its code. The
/// shader cache keys on it; [`rules_for_with_code`] gives the full digest.
pub(crate) fn static_rules_for(c: &Container, h: u64) -> [u8; 32] {
    let mut f = Feed(blake3::Hasher::new());
    let (any, _) = feed_static(h, rules(c), &mut f, &mut |_| {});
    if any { *f.0.finalize().as_bytes() } else { NO_RULES }
}

/// [`rules_for`] of the program in `c` (hash `h`) from what the shader cache keeps of it:
/// its [`CodeKey`] and [`ProgramFacts`].
pub(crate) fn rules_for_with_code(c: &Container, h: u64, code: Option<CodeKey>, facts: ProgramFacts) -> [u8; 32] {
    let retry = super::lower::host_runs_wave64() && !super::host_uses_wave32();
    cached_rules_digest(h, code, facts, rules(c), retry)
}

#[cfg(test)]
fn rules_digest(
    h: u64,
    program: Option<&crate::native::NativeProgram>,
    r: Rules,
    host_wave32: bool,
    #[cfg(test)] tags: Option<&mut Vec<u64>>,
) -> [u8; 32] {
    let code = program.and_then(|p| Some((u32::try_from(p.code.len()).ok()?, code_key(&p.code))));
    rules_digest_with_scoped(
        h,
        code,
        ProgramFacts::of(program),
        r,
        host_wave32,
        scoped_rayquery_digest(),
        scoped_sites_plan_digest(),
        scoped_alike_digest(),
        scoped_own_bits_digest(),
        scoped_pairs_digest(),
        scoped_intersect_digest(),
        scoped_perm_digest(),
        scoped_counted_digest(),
        #[cfg(test)]
        tags,
    )
}

/// Tags 2–7 into `f`, each tag also to `log`: whether any applies, and whether the
/// [`super::sites`] entry does.
fn feed_static(h: u64, r: Rules, f: &mut Feed, log: &mut dyn FnMut(u64)) -> (bool, bool) {
    let mut any = false;
    let mut tag = |f: &mut Feed, t: u64| {
        f.u64(t);
        log(t);
    };
    // [`TABLE`], by the code's key
    if r != Rules::default() {
        let Rules { swizzle_exec, unread } = r;
        tag(f, 2);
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
        tag(f, 3);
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
        tag(f, 4);
        feed_lowering_fields(l, f);
        any = true;
    }
    if idle_lds_reads_of(h) {
        tag(f, 5);
        any = true;
    }
    if stripped_gone_of(h) {
        tag(f, 6);
        any = true;
    }
    // (tag 7)
    let has_site = super::sites::feed(h, f);
    if has_site {
        log(7);
        any = true;
    }
    (any, has_site)
}

#[allow(clippy::too_many_arguments)]
fn rules_digest_with_scoped(
    h: u64,
    code: Option<CodeKey>,
    facts: ProgramFacts,
    r: Rules,
    host_wave32: bool,
    scoped_rayquery: &[u8; 32],
    scoped_sites_plan: &[u8; 32],
    scoped_alike: &[u8; 32],
    scoped_own_bits: &[u8; 32],
    scoped_pairs: &[u8; 32],
    scoped_intersect: &[u8; 32],
    scoped_perm: &[u8; 32],
    scoped_counted: &[u8; 32],
    #[cfg(test)] mut tags: Option<&mut Vec<u64>>,
) -> [u8; 32] {
    let mut f = Feed(blake3::Hasher::new());
    let mut any = false;
    let mut log = |_t: u64| {
        #[cfg(test)]
        if let Some(log) = tags.as_deref_mut() {
            log.push(_t);
        }
    };
    macro_rules! push_tag {
        ($tag:expr) => {{
            f.u64($tag);
            log($tag);
        }};
    }
    // [`CODE`], by the code of the program `translate` builds from
    // (`NativeProgram::patched_code`), on this host
    for rule in code.into_iter().flat_map(|(len, fnv)| code_rules_for_key(len as usize, fnv)) {
        note_vignette(rule, false);
        let Code { len, fnv, from, to, words, every_host } = rule;
        push_tag!(1);
        f.usize(*len);
        f.u64(*fnv);
        f.usize(*from);
        f.usize(*to);
        f.list(words, |f, &w| f.u32(w));
        f.bool(*every_host);
        any = true;
    }
    // [`LAYER_SCALED`] (local change), by the code as stored
    if let Some((len, fnv)) = code {
        let scaled = layer_scaled_for_key(len as usize, fnv);
        if !scaled.is_empty() {
            f.u64(3);
            f.list(scaled, |f, &(at, sgpr)| {
                f.usize(at);
                f.u32(u32::from(sgpr));
            });
            any = true;
        }
    }
    let (fed, has_site) = feed_static(h, r, &mut f, &mut log);
    any |= fed;
    // (tag 11 for scoped `emit/rayquery.rs` and `emit/sites/plan.rs`)
    if has_site {
        push_tag!(11);
        f.bytes(scoped_rayquery);
        f.bytes(scoped_sites_plan);
    }
    if lowering_of(h).alike {
        push_tag!(12);
        f.bytes(scoped_alike);
        any = true;
    }
    if host_wave32 && facts.own_bits {
        push_tag!(13);
        f.bytes(scoped_own_bits);
        any = true;
    }
    if host_wave32 && rule_of(h) == Some(Rule::LanePairs) && facts.pairs_target {
        push_tag!(14);
        f.bytes(scoped_pairs);
        any = true;
    }
    if facts.bvh {
        push_tag!(15);
        f.bytes(scoped_intersect);
        any = true;
    }
    if facts.perm {
        push_tag!(16);
        f.bytes(scoped_perm);
        any = true;
    }
    if facts.backward_branch || has_site {
        push_tag!(17);
        f.bytes(scoped_counted);
        any = true;
    }
    if any { *f.0.finalize().as_bytes() } else { NO_RULES }
}

/// The encoding [`rules_for`] digests: every number as 8 bytes little-endian, a list with its
/// length first, a choice by a number of its own.
pub(super) struct Feed(blake3::Hasher);

fn feed_lowering_fields(l: Lowering, f: &mut Feed) {
    let Lowering {
        alike,
        halves,
        batch,
        counted,
        chosen_samplers,
        own_barriers,
        ordered_views,
        exchanged_adds,
        rounded_points,
        uint_buffer,
        layer_scaled: _,
        linear_shadow_atlas_b,
        pair_sync,
        bounded_scalar_reads,
    } = l;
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
    // (fed only when on, so the keys of the programs listed before it stay as they were)
    if rounded_points {
        f.u64(9);
    }
    // Local change: tag 10 here, as 9 is `rounded_points`' in this build (#3854 uses 9 upstream).
    if let Some((user_data, dword)) = linear_shadow_atlas_b {
        f.u64(10);
        f.u64(u64::from(user_data));
        f.u32(dword);
    }
    // Local change: tag 11 (Nerr uses 9, taken here by `rounded_points`).
    if pair_sync {
        f.u64(11);
    }
    // Local change: tag 12 (rc.4 #3261 uses 9, taken here by `rounded_points`); only when on.
    if bounded_scalar_reads {
        f.u64(12);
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
            Reg::ModeIeee => self.u64(3),
        }
    }

    pub(super) fn list<T>(&mut self, items: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            each(self, item);
        }
    }

    pub(super) fn bytes(&mut self, v: &[u8]) {
        self.usize(v.len());
        self.0.update(v);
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

    /// Each program [`ROUNDED_POINT_SAMPLES`] names gets the move in its lowering details, and
    /// a program it does not name does not.
    /// Each [`LDS_BYTES`] entry goes with [`CODE`] entries of the same program (the reflections'
    /// temporal resolves, Nerr 5.1), in whole dwords within D3D12's 32 KiB of group memory.
    #[test]
    fn lds_bytes_go_with_code_entries_of_their_program() {
        assert!(!LDS_BYTES.is_empty());
        for &(len, fnv, bytes) in LDS_BYTES {
            assert!(CODE.iter().any(|c| c.len == len && c.fnv == fnv), "{fnv:016x}");
            assert!(bytes % 4 == 0 && bytes <= 32 * 1024, "{fnv:016x}: {bytes}");
        }
        assert_eq!(lds_bytes(&[0u8; 16]), None);
    }

    #[test]
    fn rounded_point_samples_reach_the_lowering() {
        assert!(!ROUNDED_POINT_SAMPLES.is_empty());
        for &h in ROUNDED_POINT_SAMPLES {
            assert!(lowering_of(h).rounded_points, "{h:016x}");
        }
        assert!(!lowering_of(0).rounded_points);
    }

    /// [`rules_digest_with_scoped`] of `program`, as [`rules_digest`] derives its code key
    /// and facts.
    #[allow(clippy::too_many_arguments)]
    fn scoped_of_program(
        h: u64,
        program: Option<&crate::native::NativeProgram>,
        r: Rules,
        host_wave32: bool,
        scoped_rayquery: &[u8; 32],
        scoped_sites_plan: &[u8; 32],
        scoped_alike: &[u8; 32],
        scoped_own_bits: &[u8; 32],
        scoped_pairs: &[u8; 32],
        scoped_intersect: &[u8; 32],
        scoped_perm: &[u8; 32],
        scoped_counted: &[u8; 32],
        tags: Option<&mut Vec<u64>>,
    ) -> [u8; 32] {
        let code = program.and_then(|p| Some((u32::try_from(p.code.len()).ok()?, code_key(&p.code))));
        rules_digest_with_scoped(
            h,
            code,
            ProgramFacts::of(program),
            r,
            host_wave32,
            scoped_rayquery,
            scoped_sites_plan,
            scoped_alike,
            scoped_own_bits,
            scoped_pairs,
            scoped_intersect,
            scoped_perm,
            scoped_counted,
            tags,
        )
    }

    #[test]
    fn program_facts_round_trip_through_their_bits() {
        for bits in 0..1u8 << 5 {
            assert_eq!(ProgramFacts::from_bits(bits).map(ProgramFacts::bits), Some(bits));
        }
        assert_eq!(ProgramFacts::from_bits(1 << 5), None);
    }

    /// Each program once per table: of a hash [`TABLE`], [`WHOLE`] or [`OWN_BARRIERS`] names
    /// twice only the first entry would be read, and a list that names one twice holds a copy
    /// meant for another program. ([`CODE`] may hold several stretches of one program's code.)
    /// The tables are grouped by program family, not sorted; lookups and [`rules_for`] do not
    /// depend on the order.
    #[test]
    fn tables_name_each_program_once() {
        let tables: [(&str, Vec<u64>); 14] = [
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
            ("ROUNDED_POINT_SAMPLES", ROUNDED_POINT_SAMPLES.to_vec()),
            ("BOUNDED_SCALAR_READS", BOUNDED_SCALAR_READS.to_vec()),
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
    fn scoped_and_core_sources_are_disjoint_and_unparsed_rules_stay_empty() {
        let core = crate::sources();
        let scoped = crate::scoped_sources();
        let aux = crate::aux_sources();
        assert!(!core.is_empty());
        assert_eq!(scoped.len(), 8);
        assert_eq!(aux.len(), 8);
        for s in scoped {
            assert!(!core.contains(s), "scoped source leaked into core sources");
            assert!(!aux.contains(s), "scoped source overlapped aux sources");
        }
        for s in aux {
            assert!(!core.contains(s), "aux source leaked into core sources");
        }
        assert_eq!(rules_for(b"not-a-dxbc"), NO_RULES);
    }

    fn cs_program(wave64: bool, threads: [u32; 3]) -> crate::native::NativeProgram {
        crate::native::NativeProgram {
            stage: crate::native::HwStage::Cs,
            wave64,
            vgprs: 0,
            layout: Vec::new(),
            used: Vec::new(),
            io: crate::native::StageIo::Cs(crate::native::ComputeIo { rsrc2: 0, threads }),
            code: 0xBF81_0000u32.to_le_bytes().to_vec(),
        }
    }

    /// On a host of 64-lane waves that may retry a program with the forms for 32 lanes
    /// (AMD RDNA), the scoped sources that retry runs (`own_bits.rs` for a wave64 CS of
    /// more than 32 threads) reach the program's digest; without the retry, as before.
    #[test]
    fn retry_with_wave32_forms_keys_what_the_retry_runs() {
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0002;
        let p = cs_program(true, [64, 1, 1]);
        let own = host_rules_digest(UNLISTED, Some(&p), Rules::default(), false);
        assert_eq!(own, NO_RULES, "a wave64 host alone runs no 32-lane forms for it");
        let retried = host_rules_digest(UNLISTED, Some(&p), Rules::default(), true);
        let facts = ProgramFacts::from_bits(ProgramFacts::of(Some(&p)).bits()).unwrap();
        let code = Some((p.code.len() as u32, code_key(&p.code)));
        assert_eq!(cached_rules_digest(UNLISTED, code, facts, Rules::default(), true), retried);
        assert_ne!(retried, own, "the retry runs own_bits.rs, which must reach the key");
        let forced = rules_digest(UNLISTED, Some(&p), Rules::default(), true, None);
        assert_ne!(retried, forced, "both forms are keyed, not only the retry's");
        // A program the 32-lane forms treat the same keeps its digest.
        let small = cs_program(true, [32, 1, 1]);
        assert_eq!(
            host_rules_digest(UNLISTED, Some(&small), Rules::default(), true),
            host_rules_digest(UNLISTED, Some(&small), Rules::default(), false)
        );
    }

    #[test]
    fn tag13_gate_respects_wave64_cs_threads_and_host() {
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0001;
        assert_eq!(rule_of(UNLISTED), None);
        for threads in [[64, 1, 1], [8, 8, 1], [128, 1, 1]] {
            let p = cs_program(true, threads);
            let mut tags = Vec::new();
            let d = rules_digest(UNLISTED, Some(&p), Rules::default(), true, Some(&mut tags));
            assert!(tags.contains(&13), "threads {threads:?} on wave32 host must emit tag 13");
            assert_ne!(d, NO_RULES);

            tags.clear();
            let d_off = rules_digest(UNLISTED, Some(&p), Rules::default(), false, Some(&mut tags));
            assert!(!tags.contains(&13), "wave64 host must not emit tag 13");
            assert_eq!(d_off, NO_RULES);
        }

        let small = cs_program(true, [32, 1, 1]);
        let mut tags = Vec::new();
        let d_small = rules_digest(UNLISTED, Some(&small), Rules::default(), true, Some(&mut tags));
        assert!(!tags.contains(&13));
        assert_eq!(d_small, NO_RULES);

        let w32 = cs_program(false, [64, 1, 1]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&w32), Rules::default(), true, Some(&mut tags));
        assert!(!tags.contains(&13));

        for stage in [crate::native::HwStage::Ps, crate::native::HwStage::Vs] {
            let mut gfx = cs_program(true, [64, 1, 1]);
            gfx.stage = stage;
            gfx.io = crate::native::StageIo::None;
            tags.clear();
            let _ = rules_digest(UNLISTED, Some(&gfx), Rules::default(), true, Some(&mut tags));
            assert!(!tags.contains(&13), "{stage:?} must not emit tag 13");
        }
    }

    #[test]
    fn tag13_includes_local_waves() {
        // `0x1aa247ed3653b616` has `Rule::LocalWaves` which falls back to `own_bits::find`.
        const H: u64 = 0x1aa247ed3653b616;
        assert_eq!(rule_of(H), Some(Rule::LocalWaves));
        let p = cs_program(true, [128, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(H, Some(&p), Rules::default(), true, Some(&mut tags));
        assert!(tags.contains(&3));
        assert!(tags.contains(&13), "LocalWaves fallback must keep tag 13");
    }

    #[test]
    fn tag12_iff_alike() {
        let p = cs_program(true, [32, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(ALIKE[0], Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&4));
        assert!(tags.contains(&12), "ALIKE entry must emit tag 12: {tags:?}");

        tags.clear();
        let _ = rules_digest(0xDEAD_BEEF_CAFE_0002, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&12));
    }

    #[test]
    fn tag11_iff_sites() {
        let h_site = super::super::sites::first_table_hash();
        let p = cs_program(false, [64, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(h_site, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(
            tags.contains(&7) && tags.contains(&11) && tags.contains(&17),
            "sites entry must emit tags 7, 11, and 17: {tags:?}"
        );

        tags.clear();
        let _ = rules_digest(0xDEAD_BEEF_CAFE_0003, Some(&p), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&7) && !tags.contains(&11) && !tags.contains(&17));
    }

    #[test]
    fn tags_14_to_17_gate_by_rule_and_code_features() {
        let to_bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0004;

        // Tag 14: Rule::LanePairs only on wave64 CS targeting wave32 host.
        let h_pairs = WHOLE
            .iter()
            .find(|(_, r)| *r == Rule::LanePairs)
            .expect("LanePairs rule entry")
            .0;
        let cs64 = cs_program(true, [64, 1, 1]);
        let mut tags = Vec::new();
        let _ = rules_digest(h_pairs, Some(&cs64), Rules::default(), true, Some(&mut tags));
        assert!(tags.contains(&14), "LanePairs wave64 CS on wave32 must emit tag 14: {tags:?}");
        tags.clear();
        let _ = rules_digest(h_pairs, Some(&cs64), Rules::default(), false, Some(&mut tags));
        assert!(!tags.contains(&14), "wave64 host must not emit tag 14: {tags:?}");

        // Tag 15: BVH opcode (`image_bvh64_intersect_ray`: MIMG op 0xE7 => bit 7 in bit 0).
        let mut p_bvh = cs_program(false, [64, 1, 1]);
        p_bvh.code = to_bytes(&[0xF000_0000 | (0x67u32 << 18) | 1, 0x0000_0000, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_bvh), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&15) && !tags.contains(&16) && !tags.contains(&17), "{tags:?}");

        // Tag 16: v_perm_b32 / v_movrel*.
        let mut p_perm = cs_program(false, [64, 1, 1]);
        p_perm.code = to_bytes(&[0xD400_0000 | (0x344 << 16), 0x0402_0000, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_perm), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&16) && !tags.contains(&15) && !tags.contains(&17), "{tags:?}");

        // Tag 17: backward branch.
        let mut p_loop = cs_program(false, [64, 1, 1]);
        p_loop.code = to_bytes(&[0x0600_0200, 0xBF82_FFFE, 0xBF81_0000]);
        tags.clear();
        let _ = rules_digest(UNLISTED, Some(&p_loop), Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&17) && !tags.contains(&15) && !tags.contains(&16), "{tags:?}");

        // None program fails closed on code feature tags (15..=17).
        tags.clear();
        let _ = rules_digest(UNLISTED, None, Rules::default(), false, Some(&mut tags));
        assert!(tags.contains(&15) && tags.contains(&16) && tags.contains(&17), "{tags:?}");
    }

    #[test]
    fn flipping_each_scoped_digest_changes_only_matching_programs() {
        let to_bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0011;
        let h_site = super::super::sites::first_table_hash();
        let h_alike = ALIKE[0];
        let h_pairs = WHOLE.iter().find(|(_, r)| *r == Rule::LanePairs).unwrap().0;

        let p_plain = cs_program(false, [64, 1, 1]);
        let p_own_off = cs_program(true, [32, 1, 1]);
        let p_own_on = cs_program(true, [64, 1, 1]);
        let p_pairs = {
            let mut p = cs_program(true, [32, 1, 1]);
            p.code = vec![0x00, 0x00, 0x81, 0xBF]; // s_endpgm
            p
        };
        let mut p_bvh = cs_program(false, [64, 1, 1]);
        p_bvh.code = to_bytes(&[0xF000_0000 | (0x67u32 << 18) | 1, 0x0000_0000, 0xBF81_0000]);
        let mut p_perm = cs_program(false, [64, 1, 1]);
        p_perm.code = to_bytes(&[0xD400_0000 | (0x344 << 16), 0x0402_0000, 0xBF81_0000]);
        let mut p_loop = cs_program(false, [64, 1, 1]);
        p_loop.code = to_bytes(&[0x0600_0200, 0xBF82_FFFE, 0xBF81_0000]);

        let base: [[u8; 32]; 8] = std::array::from_fn(|i| [0x10 + i as u8; 32]);
        let eval = |d: &[[u8; 32]; 8]| -> Vec<[u8; 32]> {
            vec![
                scoped_of_program(h_site, Some(&p_plain), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(h_alike, Some(&p_own_off), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(UNLISTED, Some(&p_own_on), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(h_pairs, Some(&p_pairs), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(UNLISTED, Some(&p_bvh), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(UNLISTED, Some(&p_perm), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(UNLISTED, Some(&p_loop), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
                scoped_of_program(UNLISTED, Some(&p_plain), Rules::default(), true, &d[0], &d[1], &d[2], &d[3], &d[4], &d[5], &d[6], &d[7], None),
            ]
        };

        let ref_out = eval(&base);
        // Expected changed indices when each scoped module digest flips:
        // 0:rayquery -> [0], 1:sites/plan -> [0], 2:alike -> [1], 3:own_bits -> [2],
        // 4:pairs -> [3], 5:intersect -> [4], 6:perm -> [5], 7:counted -> [0, 6]
        let expected: [&[usize]; 8] = [&[0], &[0], &[1], &[2], &[3], &[4], &[5], &[0, 6]];
        for (slot, want_changed) in expected.iter().enumerate() {
            let mut mutated = base;
            mutated[slot][0] ^= 1;
            let got = eval(&mutated);
            for (idx, (g, r)) in got.iter().zip(ref_out.iter()).enumerate() {
                assert_eq!(
                    g != r,
                    want_changed.contains(&idx),
                    "slot {slot} flip mismatched at program index {idx}"
                );
            }
        }
    }

    /// #3683's three-bucket flip test, kept beside #3875's eight-bucket one (merge of
    /// both): the other five scoped digests are held fixed.
    #[test]
    fn flipping_rayquery_alike_own_bits_changes_only_matching_programs() {
        const UNLISTED: u64 = 0xDEAD_BEEF_CAFE_0010;
        let h_site = super::super::sites::first_table_hash();
        let h_alike = ALIKE[0];
        let p_w32 = cs_program(false, [64, 1, 1]);
        let p_own_off = cs_program(true, [32, 1, 1]);
        let p_own_on = cs_program(true, [64, 1, 1]);

        let d_rq0 = [0x11u8; 32];
        let d_al0 = [0x22u8; 32];
        let d_ob0 = [0x33u8; 32];
        let flip = |mut d: [u8; 32]| {
            d[0] ^= 1;
            d
        };
        let compute = |h, p: &crate::native::NativeProgram, hw32, rq: &[u8; 32], al: &[u8; 32], ob: &[u8; 32]| {
            let k = [0x44u8; 32];
            scoped_of_program(h, Some(p), Rules::default(), hw32, rq, &k, al, ob, &k, &k, &k, &k, None)
        };
        let baseline = [
            compute(h_site, &p_w32, true, &d_rq0, &d_al0, &d_ob0),
            compute(h_alike, &p_own_off, true, &d_rq0, &d_al0, &d_ob0),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &d_al0, &d_ob0),
            compute(UNLISTED, &p_w32, true, &d_rq0, &d_al0, &d_ob0),
        ];

        let after_rq = [
            compute(h_site, &p_w32, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(h_alike, &p_own_off, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(UNLISTED, &p_own_on, true, &flip(d_rq0), &d_al0, &d_ob0),
            compute(UNLISTED, &p_w32, true, &flip(d_rq0), &d_al0, &d_ob0),
        ];
        assert_ne!(after_rq[0], baseline[0]);
        assert_eq!(after_rq[1..], baseline[1..]);

        let after_al = [
            compute(h_site, &p_w32, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(h_alike, &p_own_off, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &flip(d_al0), &d_ob0),
            compute(UNLISTED, &p_w32, true, &d_rq0, &flip(d_al0), &d_ob0),
        ];
        assert_ne!(after_al[1], baseline[1]);
        assert_eq!(after_al[0], baseline[0]);
        assert_eq!(after_al[2..], baseline[2..]);

        let after_ob = [
            compute(h_site, &p_w32, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(h_alike, &p_own_off, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(UNLISTED, &p_own_on, true, &d_rq0, &d_al0, &flip(d_ob0)),
            compute(UNLISTED, &p_w32, true, &d_rq0, &d_al0, &flip(d_ob0)),
        ];
        assert_ne!(after_ob[2], baseline[2]);
        assert_eq!(after_ob[..2], baseline[..2]);
        assert_eq!(after_ob[3], baseline[3]);

        let w64_base = compute(UNLISTED, &p_own_on, false, &d_rq0, &d_al0, &d_ob0);
        let w64_flip = compute(UNLISTED, &p_own_on, false, &d_rq0, &d_al0, &flip(d_ob0));
        assert_eq!(w64_flip, w64_base);
    }

    #[test]
    fn digest_injective_over_tables() {
        let mut all_hashes: Vec<u64> = WHOLE
            .iter()
            .map(|e| e.0)
            .chain(OWN_BARRIERS.iter().map(|e| e.0))
            .chain(IDLE_LDS_READS.iter().copied())
            .chain(ALIKE.iter().copied())
            .chain(HALF_WAVE_LDS.iter().copied())
            .chain(BATCHED_LANE_READS.iter().copied())
            .chain(COUNTED_VIEWS.iter().copied())
            .chain(CHOSEN_SAMPLERS.iter().copied())
            .chain(ORDERED_VIEWS.iter().copied())
            .chain(EXCHANGED_ADDS.iter().copied())
            .chain(ROUNDED_POINT_SAMPLES.iter().copied())
            .chain(STRIPPED_GONE.iter().copied())
            .chain([0x9991e29feaa26e3e, 0x67353810417f6c19, 0x4e9b58cc637d9272])
            .chain([0xeb9a_057a_81d1_8c42, 0xe6ac_855a_4cdd_b16d])
            .chain(super::super::sites::table_hashes())
            .collect();
        all_hashes.sort_unstable();
        all_hashes.dedup();

        let site_digest = |h: u64| -> Option<[u8; 32]> {
            let mut f = Feed(blake3::Hasher::new());
            super::super::sites::feed(h, &mut f).then(|| *f.0.finalize().as_bytes())
        };
        let mut rows: Vec<(u64, [u8; 32])> = all_hashes
            .into_iter()
            .map(|h| (h, rules_digest(h, None, Rules::default(), false, None)))
            .collect();
        for i in 0..rows.len() {
            for j in (i + 1)..rows.len() {
                let (h1, d1) = rows[i];
                let (h2, d2) = rows[j];
                let eq_vals = rule_of(h1) == rule_of(h2)
                    && lowering_of(h1) == lowering_of(h2)
                    && idle_lds_reads_of(h1) == idle_lds_reads_of(h2)
                    && stripped_gone_of(h1) == stripped_gone_of(h2)
                    && site_digest(h1) == site_digest(h2);
                assert_eq!(d1 == d2, eq_vals, "digest equality mismatch for {h1:#018x} vs {h2:#018x}");
            }
        }
        rows.clear();
    }

    #[test]
    fn linear_shadow_atlas_b_targets_both_screenspace_writers_and_affects_digest() {
        let p_plain = cs_program(false, [64, 1, 1]);
        let mut digests = Vec::new();
        for hash in [0xeb9a_057a_81d1_8c42, 0xe6ac_855a_4cdd_b16d] {
            let l = lowering_of(hash);
            assert_eq!(l.linear_shadow_atlas_b, Some((5, 88)), "hash {hash:016x}");
            let mut tags = Vec::new();
            let d = rules_digest(hash, Some(&p_plain), Rules::default(), true, Some(&mut tags));
            assert_eq!(tags, vec![4], "hash {hash:016x} must emit only tag 4 for plain program");
            assert_ne!(d, NO_RULES);
            digests.push(d);
        }
        assert_eq!(digests[0], digests[1]);
        assert_eq!(lowering_of(0).linear_shadow_atlas_b, None);
        assert_eq!(rules_digest(0, Some(&p_plain), Rules::default(), true, None), NO_RULES);
        assert_ne!(
            digests[0],
            rules_digest(0x9991e29feaa26e3e, Some(&p_plain), Rules::default(), true, None)
        );

        let digest_of = |l: Lowering| {
            let mut f = Feed(blake3::Hasher::new());
            f.u64(4);
            feed_lowering_fields(l, &mut f);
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
        assert_eq!(atlas_b, digests[0]);
    }

    /// The decoration blur's two programs, and no other, read their table's SRV with bounds.
    #[test]
    fn bounded_scalar_reads_name_the_decoration_blur_only() {
        for h in [0xfd67_a8f1_ed9d_bd52, 0x99c7_7b68_6a2d_332c] {
            let on = Lowering { bounded_scalar_reads: true, ..Lowering::default() };
            assert_eq!(lowering_of(h), on, "{h:016x}");
        }
        assert!(!lowering_of(0xfd67_a8f1_ed9d_bd53).bounded_scalar_reads);
        assert_eq!(BOUNDED_SCALAR_READS.len(), 2);
    }
}

#[cfg(test)]
mod tiled_shadow_tests {
    use super::{Rule, rule_for_host, stripped_gone_of};

    /// Keep the stripped forms' marks even for programs that try lane pairs first.
    const SHADOWS: [u64; 9] = [
        0xd7db57731ada919b,
        0xb4b0427232707598,
        0xabd7a22106898c66,
        0xf133e35efed2a48a,
        0x20b78ee12ecdb57d,
        0xce79e9eba7ae0348,
        0xfa0bd10a35bfef3c,
        0x922e1d0ee1e19a85,
        0xbe6ce5d849d51127,
    ];

    #[test]
    fn cascades_alpha_pairs_on_nvidia_only() {
        let alpha = 0x922e_1d0e_e1e1_9a85;
        assert_eq!(rule_for_host(alpha, true), Some(Rule::LanePairs));
        assert_eq!(rule_for_host(alpha, false), None);
        for h in SHADOWS.into_iter().filter(|&h| h != alpha) {
            assert_eq!(rule_for_host(h, true), rule_for_host(h, false));
        }
    }

    #[test]
    fn every_shadow_program_is_stripped_gone() {
        for h in SHADOWS {
            assert!(stripped_gone_of(h), "{h:#018x}");
        }
    }
}
