//! Host ray queries in place of the console compiler's inlined structure walks.
//!
//! The title's trace programs are D3D12 inline ray tracing compiled for the console: each
//! query is a walk of the console's own structure format, inlined into the program. The
//! programs listed here by hash have such a walk replaced, at decode time, by synthetic instructions that the lowering turns into a host ray query on a host
//! structure the layer builds (`larp-gpu` `rt`). Everything else of the program is
//! translated as before; a program not listed, or one whose code does not pass every check
//! below, is translated with its walks.
//!
//! A site, in the program's console code (byte offsets):
//! - **E**, the block the walk's loop is entered at from outside it, and **X**, the block
//!   the walk leaves to; **W**, the blocks reachable from E without passing X, is the walk.
//! - the node test in W the walk starts at (`image_bvh64_intersect_ray`, or in the 32-bit
//!   form `image_bvh_intersect_ray` on the top level, with a second one on the bottom level),
//!   whose operands name the ray's registers: t max, origin, direction (the walk changes
//!   them inside W; at E they hold the ray the query was given);
//! - the scalar load of the structure view (an SRV of a ray-tracing structure in a
//!   descriptor table) the walk starts from, and the loads outside W of the structure's
//!   root pointer (header +48), which become the constant 1: a non-empty root, whose
//!   emptiness the host query decides instead;
//! - the query's flags, instance mask and t min (a constant, or a register the walk's
//!   triangle test reads), read from the walk's code; where the walk takes flags per lane
//!   from a register (already in D3D's encoding), that register, whose bits the query's
//!   trace adds to the constant flags;
//! - the registers the code after X reads of what W wrote, each with its meaning;
//! - the loads after X of fields of the committed hit's instance and triangle,
//!   through the node pointers the walk leaves, each with its field;
//! - where the walk runs title code for each non-opaque candidate (a candidate body):
//!   the body's first instruction C and the instruction J where the walk takes over
//!   again, the register whose value decides a commit and the value (or the value it must
//!   not have) that commits, the candidate registers the body reads with their meanings, and
//!   the body's loads of the candidate's fields;
//! - the other sites of a group: sites whose committed hits code after them reads at a join
//!   of their lanes (two for a pair; a near walk, its continuation and the far walk on the
//!   lanes both missed for three), which write the same committed field registers.
//!
//! Checked against the code before anything is replaced ([`plan`]), each by name in the
//! reason a program is left as it was: one entry and one exit; the node tests in W are
//! exactly the listed ones, the first names the listed ray registers and takes its nodes'
//! addresses from the listed view; W stores nothing and exports nothing (LDS writes aside:
//! the walk's stack) and holds no LDS atomic but the exchange that pops that stack; EXEC at
//! X is EXEC at E; every value W defines that is read after it is in a listed register, and
//! a node pointer it leaves is read only by the committed-status test and as the address of
//! listed loads; every memory access outside W whose address comes from a structure view or
//! a node pointer is a listed load, and a field load's bits the query does not give are
//! dropped by each use. A body is entered only at C and left only to J, holds no node test,
//! LDS access, scalar load or cross-lane operation, writes no output, and reads of what the
//! walk defines only the candidate registers; the walk after J takes the candidate's node
//! pointer exactly where the decision register holds the listed commit value. A lane-flags
//! register the walk reads and does not write.
//!
//! A site without a body becomes one query at E. A site with a body
//! becomes a per-lane `Proceed` loop around the body, which stays as it is: E traces the
//! ray, the loop head steps the query, the edge into C gives the candidate registers and
//! fields, J commits where the decision says so, and the edge out to X gives the committed
//! hit's outputs and fields; each listed field load becomes a copy of its field's register.
//!
//! A wave64 program (on a host of 32-lane waves each console wave is two host waves that meet
//! in group barriers and exchange what crosses their halves, `lower.rs`) is substituted as a
//! wave32 one is, with its lane masks read as register pairs: EXEC at X as at E by pairs
//! ([`exec_kept`]), VCC kept as a pair, and the loops over the lanes' values with
//! `s_andn2_wrexec_b64` ([`lane_loop`]). What the substitution leaves is per lane: a query reads
//! and writes only its own lane's registers under its lane's bit of EXEC, so the two halves of
//! a console wave need nothing of each other for it. Refused, by name: a thread group that
//! ends in part of a console wave past 32 threads ([`whole_waves`]); a body run once per
//! instance, or one with a first lane's read that is not a loop over the lanes' values, a
//! resource loop proven per lane, or one the entry makes the lane's own ([`wave64_body_check`],
//! [`Entry::own_lanes`]); and, in the lowering, any meeting of the two host waves inside a
//! site's per-lane candidate loop ([`candidate_loops`]).
//!
//! Diagnostics builds substitute as release builds do; a site with a body there also counts
//! its lanes, candidates, commits and hits into the counters the host reads back
//! ([`SLOT_RT_COUNTS`]), and keeps samples of the hits.
//!
//! (Local: the 64-program table and its machinery are the larp-site-tables-64 release of
//! 2026-12-12, GPL-3.0-or-later, on CNF's; `emit/sites/plan.rs` holds the checks and the edit.)
//!
//! The table holds offsets in the program's code and small constants read from it, as
//! [`crate::emit`]'s rules by hash do; the comments say in words what the code does.

use crate::gfx10::{Encoding, Fields, Instruction};
use crate::ir::{EXEC, Inst, Program, Reg};

mod plan;
pub(crate) use plan::{candidate_loops, note, own_lane_offsets, own_lane_read};

/// `p`, the program in `c`, with its sites substituted when it is listed in
/// [`TABLE`] and every check passes; non-listed programs return `None` before
/// entering [`plan`].
pub fn substituted(c: &crate::Container, native: &crate::NativeProgram, p: &Program) -> Option<Program> {
    substituted_hashed(super::by_hash::hash(c), native, p)
}

/// [`substituted`] for a container whose [`super::by_hash::hash`] is `hash`.
pub(super) fn substituted_hashed(hash: u64, native: &crate::NativeProgram, p: &Program) -> Option<Program> {
    if !listed(hash) {
        return None;
    }
    plan::substituted(hash, native, p)
}

/// Whether the sites with a candidate body count their lanes, candidates, commits and hits
/// and keep samples of the hits ([`SLOT_RT_COUNTS`]; diagnostics builds).
pub fn counted() -> bool {
    cfg!(feature = "diagnostics")
}

/// D3D12 ray flags.
const FORCE_OPAQUE: u32 = 0x1;
const FORCE_NON_OPAQUE: u32 = 0x2;
const ACCEPT_FIRST_HIT_AND_END_SEARCH: u32 = 0x4;
const CULL_BACK_FACING_TRIANGLES: u32 = 0x10;
const CULL_FRONT_FACING_TRIANGLES: u32 = 0x20;
/// (the far sun-shadow walks take it per lane, [`Site::lane_flags`]; the distant shadows'
/// contact rays as a constant)
const CULL_NON_OPAQUE: u32 = 0x80;
const SKIP_PROCEDURAL_PRIMITIVES: u32 = 0x200;

/// The high bit of [`Site::mask`]: its low byte names the SGPR that holds the instance mask
/// at E (the program picks it at run time) instead of being the mask itself.
pub(crate) const MASK_SGPR: u32 = 0x8000_0000;

/// The instance mask held in `s<reg>` at E ([`MASK_SGPR`]).
const fn mask_s(reg: u8) -> u32 {
    MASK_SGPR | reg as u32
}

/// The bit of an element of [`Site::ray`] that makes its low byte name an SGPR: one the walk
/// copies into the node test's register (`v_mov_b32` in the test's block, the last write of
/// that register before the test) and does not write, whose value at E the query takes. A
/// walk whose ray direction is uniform keeps it in scalars and copies it into the test's
/// operands just before the test, after reusing those VGPRs; at E they hold something else.
pub(crate) const RAY_SGPR: u16 = 0x100;

/// The ray element held in `s<reg>` ([`RAY_SGPR`]).
const fn ray_s(reg: u8) -> u16 {
    RAY_SGPR | reg as u16
}

/// The register an element of [`Site::ray`] names.
pub(crate) fn ray_reg(r: u16) -> Reg {
    if r & RAY_SGPR != 0 { Reg::S(r as u8) } else { Reg::V(r as u8) }
}

/// The high bit of [`Site::view`] (above any code offset): the view load reads a descriptor
/// the program picks from the view heap by an index it computes (`RootType::ResourceHeap`), not
/// one at a fixed place of a table. The query traces the structure the heap shows at that
/// slot (`ResourceDescriptorHeap`; the host shows a host top level at each slot the title
/// wrote with a structure view), and takes no structure slot ([`SLOT_RTAS`]). An index past
/// the title's slots traces nothing: a miss.
pub(crate) const HEAP_VIEW: usize = 1 << 31;

/// The view loaded at `offset` from the view heap ([`HEAP_VIEW`]).
const fn heap(offset: usize) -> usize {
    HEAP_VIEW | offset
}

/// What a register holds: after X, of the committed hit; at a candidate body's first
/// instruction, of the candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    /// The walk's committed node pointer, 0 when it enters the walk and a triangle's pointer
    /// after a commit (never 0, its type bit 2 clear): the query gives 1 on a hit, 0 on a
    /// miss. Read only by the committed-status test ([`status_test`]), which gives the same
    /// for both, and, where the site lists field loads, as an operand of address arithmetic
    /// that ends in listed loads ([`memory_check`]). A candidate's triangle pointer: 1.
    Hit,
    /// The instance's pointer: as [`Meaning::Hit`].
    Instance,
    /// The walk's iteration count, 0 when it enters the walk: 0 (the query has no cap). A
    /// candidate's: the instance's front-counter-clockwise bit, which a body XORs into a
    /// hit kind it is given before that bit ([`Meaning::HitKind`]): 0, since the query's
    /// front face already holds the instance's winding.
    Zero,
    /// The walk's t max, which each commit shortens to the committed t: the committed t on
    /// a hit, else the register's value at E.
    CommittedTOrEntry,
    /// A candidate's t.
    T,
    /// D3D12's hit kind, 0xFE for a front face and 0xFF for a back face (the console computes
    /// it from the denominator's sign and the instance's counter-clockwise flag, which the
    /// host's front face holds). Committed: the register's value at E on a miss. A
    /// candidate's may be the kind from the denominator's sign alone, where the body XORs
    /// the instance's flag in itself from a register that then has [`Meaning::Zero`].
    HitKind,
    /// A candidate's face before the instance's winding, as the console has it: the
    /// reciprocal of the triangle test's denominator, which a body reads only for its sign, in
    /// compares with 0 ([`facing_check`]), and makes the hit kind from (positive 0xFE, before
    /// the instance's counter-clockwise bit, a candidate register of [`Meaning::Zero`]; the
    /// 32-bit walk's third view, `CS_RaytraceVBuffer_ShaderBinning` at 0x6158): 1.0 for the
    /// query's front face, -1.0 for a back face. Candidates only.
    Facing,
    /// The barycentrics, the console's I and J over the denominator: bary.x, bary.y.
    /// Committed: the register's value at E on a miss.
    BaryI,
    BaryJ,
    /// A scalar candidate register ([`Body::scalars`]) holding a part of the candidate
    /// instance's node address the walk made: a dword of its node offset (its pointer
    /// `>> 3 << 6`), or a constant the walk masks the view's base with. Read only by address
    /// arithmetic that ends in listed loads ([`memory_check`]), which the query's fields
    /// replace: 0.
    Offset,
    /// An output of a site without a candidate body: the walk's wave stack register, which
    /// it writes with `v_writelane_b32` (a lane write whatever EXEC is: on the console the
    /// lanes of the wave the walk does not run are left with stack words in it), and which the
    /// code after X reads across lanes (DPP), where those lanes' words would show. The
    /// translation of the walk writes only the lanes that run it (its lane writes are per
    /// lane), and so does the query: the register's value at E. In the lanes that run the
    /// walk, X's code writes the register before it reads it ([`stack_check`]), so what the
    /// query gives there is never read.
    Stack,
}

impl Meaning {
    /// Whether the query reads the register's value at E (the value it keeps on a miss).
    fn reads_entry(self) -> bool {
        matches!(self, Meaning::CommittedTOrEntry | Meaning::HitKind | Meaning::BaryI | Meaning::BaryJ | Meaning::Stack)
    }

    /// A node pointer (or a node offset): read only by the status test and address
    /// arithmetic.
    fn pointer(self) -> bool {
        matches!(self, Meaning::Hit | Meaning::Instance | Meaning::Offset)
    }
}

/// A field of the console's structure a listed load reads, and what the query
/// gives for it: of the candidate inside a body, of the committed hit after X.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// Instance +48: InstanceID in bits 0-23. The mask in bits 24-31 has no ray-query
    /// getter: those bits are 0, and every use of the load must clear them.
    InstanceId,
    /// Instance +52: the contribution to the hit group index in bits 0-23. The instance
    /// flags in bits 24-31 likewise.
    Contribution,
    /// Instance +56 or +60: only a base for further listed loads; 0.
    Base,
    /// Instance +112: InstanceIndex.
    InstanceIndex,
    /// Triangle +48: GeometryIndex << 8. Bit 0 (the geometry's opaque flag on the console)
    /// is 0, and every use must clear it.
    Geometry,
    /// Triangle +52 or +56, chosen by the node pointer's kind (`& 7`): PrimitiveIndex (the
    /// query's hit is one triangle, whichever of a node's two the console's pointer named).
    Primitive,
    /// Instance +0 to +47, read as up to four dwords from element `k`: the instance's
    /// object-to-world 3x4 matrix, row by row (`CommittedObjectToWorld3x4`). Committed only,
    /// after X ([`Site::extended_fields`]).
    ObjectToWorld(u8),
    /// The triangle's corners, read as three dwords from element `k` (0, 3 or 6): the query
    /// has no getter for them (but for a shader model 6.10 preview's, which no translated
    /// program has). The host keeps a copy of each bottom level's triangles in its bottom-
    /// level space (`larp-gpu` `rt`: the pool at [`SLOT_POOL`], each top level's array of
    /// copies by instance at [`SLOT_INSTANCES`] + view), from which the committed triangle's
    /// come: element 3 its first corner, 0 its second, 6 its third (the title's order 0x09,
    /// [`Field::TriangleOrder`]). Where there is no copy (an instance whose bottom level
    /// has none, an index past it), three made-up object-space corners stand in
    /// (`synthetic_triangle` of the lowering's ray queries), whose face is square to the ray.
    /// The code after X makes the hit's geometric normal from them, which for a front face
    /// faces the ray's origin either way. Committed only, as [`Field::ObjectToWorld`].
    TriangleVertex(u8),
    /// Triangle +60: the corners' order in the node, which only makes the corners' addresses
    /// (whose loads are [`Field::TriangleVertex`]): 0x09, the order 0, 1, 2.
    TriangleOrder,
    /// Bottom structure header +60, read beside the corners: where its sign bit is set, three
    /// exponent bytes that scale them, and in bits 24 to 29 a 3x3 matrix from a table of the
    /// program's own that turns their normal: 0, neither (the host's corners are floats in
    /// the bottom level's space, as the stand-in ones are). Not a base: its value is no
    /// structure address.
    Scale,
}

/// Field registers per query ([`Field::slot`]): those a candidate body's query has.
pub(crate) const FIELD_REGS: u8 = 5;
/// Committed field registers of a site that lists matrix or corner loads
/// ([`Site::extended_fields`]): the five, the matrix's 12 elements and the corners' 9. Its
/// group's block has as many ([`spares_of`]).
pub(crate) const EXTENDED_FIELD_REGS: u8 = 26;

impl Field {
    /// Its register among a query's field registers; `None`: a constant ([`Self::constant`]).
    pub(crate) fn slot(self) -> Option<u8> {
        match self {
            Field::InstanceId => Some(0),
            Field::Contribution => Some(1),
            Field::InstanceIndex => Some(2),
            Field::Geometry => Some(3),
            Field::Primitive => Some(4),
            Field::ObjectToWorld(k) => Some(5 + k),
            Field::TriangleVertex(k) => Some(17 + k),
            Field::Base | Field::TriangleOrder | Field::Scale => None,
        }
    }

    /// The constant a load of a field without a register becomes.
    fn constant(self) -> u8 {
        match self {
            Field::TriangleOrder => 0x09,
            _ => 0,
        }
    }

    /// Matrix or corner elements: what only a site that lists them has registers for.
    fn extended(self) -> bool {
        matches!(self, Field::ObjectToWorld(_) | Field::TriangleVertex(_))
    }

    /// The bits the query does not give, which no use of the load may keep.
    fn unknown(self) -> u32 {
        match self {
            Field::InstanceId | Field::Contribution => 0xFF00_0000,
            Field::Geometry => 1,
            _ => 0,
        }
    }
}

/// A candidate body: the title code the walk runs for a non-opaque candidate,
/// kept as it is inside a per-lane `Proceed` loop. Offsets are of instructions; a block is
/// split where one falls inside it.
#[derive(Debug)]
pub(crate) struct Body {
    /// The body's first instruction.
    pub c: usize,
    /// The instruction where the walk takes over again: the select that copies the
    /// candidate into the committed registers where the decision register holds the commit
    /// value. It and the walk after it go; a `CommitNonOpaqueTriangleHit` takes its place.
    pub j: usize,
    /// The decision register (a VGPR) and the values of it that commit.
    pub decision: u8,
    pub commit: Commit,
    /// The candidate registers the body reads, with their meanings.
    pub candidates: &'static [(u8, Meaning)],
    /// The loads through the candidate pointers inside the body.
    pub loads: &'static [(usize, Field)],
    /// The scalar candidate registers the body reads (SGPRs below VCC), with their meanings:
    /// in the 32-bit form the walk keeps the candidate's instance in scalars, the whole wave
    /// at one instance ([`Meaning::Instance`], read as not 0, and [`Meaning::Offset`]), and
    /// where the body makes a hit kind from the candidate's face, the instance's flags whose
    /// counter-clockwise bit it XORs in ([`Meaning::Zero`], as a vector candidate's: the
    /// 32-bit screen probes, 3adb6fc86da11a5b).
    pub scalars: &'static [(u8, Meaning)],
}

/// Which values of a body's decision register commit the candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Commit {
    /// This value.
    Eq(u32),
    /// Any value but this one.
    Ne(u32),
}

/// The query's t min.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Tmin {
    Const(f32),
    /// A VGPR the walk does not write, which the walk's triangle test (the instruction at
    /// `test`, in W) compares t against: its value at E.
    Reg { reg: u8, test: usize },
}

/// One query site of a program.
#[derive(Debug)]
pub(crate) struct Site {
    pub entry: usize,
    pub exit: usize,
    /// The node test inside W the walk starts at (the top level's in the 32-bit form).
    pub test: usize,
    /// The 32-bit form: the bottom level's node test inside W. `None`: the 64-bit form, one
    /// node test for both levels.
    pub bottom: Option<usize>,
    /// The ray as the node test names it: t max, origin x y z, direction x y z (VGPRs, or an
    /// SGPR the walk copies into the test's VGPR: [`RAY_SGPR`]).
    pub ray: [u16; 7],
    /// The `s_load_dwordx4` of the structure view, with [`HEAP_VIEW`] where it reads the
    /// view heap at a computed index ([`Self::view_load`], [`Self::heap_view`]).
    pub view: usize,
    /// The loads of the structure's root pointer outside W.
    pub roots: &'static [usize],
    /// The query's constant flags: `AllocateRayQuery`'s, and `TraceRayInline`'s where
    /// `lane_flags` is `None`.
    pub flags: u32,
    /// A VGPR holding ray flags per lane in D3D's encoding (the walk reads it and does not
    /// write it): `TraceRayInline` takes `flags` OR its value at E. `None`: `flags` alone.
    pub lane_flags: Option<u8>,
    pub mask: u32,
    pub tmin: Tmin,
    pub outputs: &'static [(u8, Meaning)],
    /// The loads of committed fields after X. For a group, each load is listed with one of
    /// its sites (those at the join after all of them with the first) and takes its address
    /// from any of the group's committed pointers.
    pub loads: &'static [(usize, Field)],
    pub body: Option<Body>,
    /// The other sites of its group (their places in the program), each naming the same
    /// group: they write the same committed field registers, each under its own lanes, so
    /// that a load at a join of their lanes reads the fields of the site that committed
    /// last there, as the console's shared committed pointers name it. Empty: none.
    pub group: &'static [usize],
}

impl Site {
    /// The offset of the view load.
    pub(crate) fn view_load(&self) -> usize {
        self.view & !HEAP_VIEW
    }

    /// Whether the view load reads the view heap at a computed index ([`HEAP_VIEW`]).
    pub(crate) fn heap_view(&self) -> bool {
        self.view & HEAP_VIEW != 0
    }

    /// Whether a candidate body reads `r` as it was at E: an output that holds what the walk
    /// has committed (the committed hit, its t or kind or barycentrics, its instance) at a site
    /// that accepts the first hit. A commit ends the lane's walk, so its body runs before any
    /// commit, when the walk still holds the output's value at E; the substituted program
    /// writes the outputs only at X. (Not an output the walk counts in, [`Meaning::Zero`].)
    pub(crate) fn entry_in_body(&self, r: Reg) -> bool {
        use Meaning::*;
        self.flags & ACCEPT_FIRST_HIT_AND_END_SEARCH != 0
            && matches!(r, Reg::V(v) if self.outputs.iter().any(|o| {
                o.0 == v && matches!(o.1, Hit | Instance | CommittedTOrEntry | HitKind | BaryI | BaryJ)
            }))
    }

    /// Whether `r` is one of the listed outputs.
    fn output(&self, r: Reg) -> bool {
        self.meaning(r).is_some()
    }

    fn meaning(&self, r: Reg) -> Option<Meaning> {
        match r {
            Reg::V(v) => self.outputs.iter().find(|o| o.0 == v).map(|o| o.1),
            _ => None,
        }
    }

    /// Whether `r` is one of the body's candidate registers (vector or scalar).
    fn candidate(&self, r: Reg) -> bool {
        match (r, &self.body) {
            (Reg::V(v), Some(body)) => body.candidates.iter().any(|c| c.0 == v),
            (Reg::S(s), Some(body)) => body.scalars.iter().any(|c| c.0 == s),
            _ => false,
        }
    }

    /// The registers the query's trace reads besides EXEC: the ray, t min's register and the
    /// lane-flags register.
    fn ray_inputs(&self) -> Vec<Reg> {
        let mut regs: Vec<Reg> = self.ray.iter().map(|&r| ray_reg(r)).collect();
        if let Tmin::Reg { reg, .. } = self.tmin {
            regs.push(Reg::V(reg));
        }
        regs.extend(self.lane_flags.map(Reg::V));
        if self.mask & MASK_SGPR != 0 {
            regs.push(Reg::S(self.mask as u8));
        }
        dedup(regs)
    }

    /// The site and the other sites of its group, in order.
    fn members(&self, k: usize) -> Vec<usize> {
        let mut g: Vec<usize> = std::iter::once(k).chain(self.group.iter().copied()).collect();
        g.sort_unstable();
        g.dedup();
        g
    }

    /// Whether the site becomes one query at E, without a loop: it has no candidate body, or
    /// its flags force every triangle opaque, so that no candidate reaches its body. Such a
    /// body is listed only for the checks, which take it as they take a body the loop keeps
    /// (and so allow it a scalar load or a cross-lane operation: it is not emitted).
    pub(crate) fn opaque_query(&self) -> bool {
        self.body.is_none() || self.flags & FORCE_OPAQUE != 0
    }

    /// Whether the site's query gives the committed hit's fields beyond the hit, zero and
    /// t: one query at E ([`Self::opaque_query`]) that lists matrix or corner loads, or gives
    /// the instance pointer, hit kind or barycentrics (the other sites of a group list no
    /// loads: the first lists those after them all); a site whose query runs its body where
    /// it or another site of its group lists matrix or corner loads (its X' gives them).
    /// Its committed field registers are then [`EXTENDED_FIELD_REGS`]. No other site's
    /// translation changes.
    pub(crate) fn extended_fields(&self) -> bool {
        use Meaning::*;
        let lists = |s: &Site| s.loads.iter().any(|l| l.1.extended());
        if self.opaque_query() {
            lists(self) || self.outputs.iter().any(|o| matches!(o.1, Instance | HitKind | BaryI | BaryJ))
        } else {
            lists(self) || self.group_sites().into_iter().any(lists)
        }
    }

    /// The other sites of its group, where the site is one of the table's (found by its
    /// place); none for a site made elsewhere (the tests').
    fn group_sites(&self) -> Vec<&'static Site> {
        if self.group.is_empty() {
            return Vec::new();
        }
        let Some(entry) = TABLE.iter().find(|e| e.sites.iter().any(|s| std::ptr::eq(s, self))) else {
            return Vec::new();
        };
        self.group.iter().filter_map(|&k| entry.sites.get(k)).collect()
    }

    /// Its committed field registers.
    pub(crate) fn committed_field_count(&self) -> u8 {
        if self.extended_fields() { EXTENDED_FIELD_REGS } else { FIELD_REGS }
    }

    /// The outputs whose value at E the query keeps on a miss.
    fn entry_outputs(&self) -> Vec<Reg> {
        self.outputs.iter().filter(|o| o.1.reads_entry()).map(|o| Reg::V(o.0)).collect()
    }

    /// Whether the query's committed t is an output.
    pub(crate) fn needs_t(&self) -> bool {
        self.outputs.iter().any(|o| o.1 == Meaning::CommittedTOrEntry)
    }

    /// The registers the query reads besides EXEC: the ray, t min's register, and the
    /// outputs whose value at E it gives on a miss.
    fn inputs(&self) -> Vec<Reg> {
        dedup(self.ray_inputs().into_iter().chain(self.entry_outputs()).collect())
    }
}

/// `regs` without repeats, in order.
fn dedup(regs: Vec<Reg>) -> Vec<Reg> {
    let mut out: Vec<Reg> = Vec::with_capacity(regs.len());
    for r in regs {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

struct Entry {
    hash: u64,
    /// VGPRs the walks define that the code after X reads only where it wrote them again, by a
    /// reason the lane conditions do not follow (the entry's comments give it for each): the
    /// live-out check (check 4) lets them through. Their values after X are then no one's.
    unread: &'static [u8],
    /// The `v_readfirstlane_b32`s in the sites' candidate bodies (run once per instance,
    /// [`Range::waterfall`], or per lane in the 64-bit form) of a value the lanes the console
    /// runs the body with together may not share, which the translation makes each lane's own
    /// read of its own value ([`own_lane_check`] proves that this is a per-lane form of the
    /// program: every use of what such a read gives is a vector instruction's operand, in a
    /// lane that ran the read; or the read picks a descriptor, which each lane then loads for
    /// itself, and whose dwords only buffer loads in such lanes read as their resource).
    ///
    /// Why that is the console's program: the lanes in a body together are those whose walks
    /// had a candidate at one pass (at one instance, in the 32-bit form), which the console's
    /// walk order over its own structure decides and the host query does not reproduce (nor
    /// can any form of the substitution: the host's walk is another). A lane's work in the
    /// body depends on the other lanes only by its first lanes' reads ([`check_body`] refuses
    /// every other operation across lanes; a loop over the lanes' values serves each lane its
    /// own), so with every such read of a value the lanes may not share made the lane's own,
    /// each lane does what the console does for it when it runs the body alone (no other
    /// lane's walk with a candidate at that pass, a walk order the console may take as well as
    /// any other): the console's result wherever the lanes together share the value, which the
    /// title's code takes them to.
    own_lanes: &'static [usize],
    /// The loops after X the checks and the translation take pass by pass ([`unrolled`]),
    /// each by the offset of its head: a loop whose pass count the program fixes (scalar
    /// constants), copied once per pass, each copy with what its pass's scalars decide.
    unrolled: &'static [usize],
    sites: &'static [Site],
}

const ENTRIES: &[Entry] = include!("sites/table.rs");
/// The table, at one address ([`ENTRIES`] is a constant, which each use may copy): a site's
/// entry is found by the site's address (`Site::group_sites`).
static TABLE: &[Entry] = ENTRIES;

/// Programs in the table.
pub const PROGRAMS: usize = ENTRIES.len();

/// Host structure views a program may query: the root SRVs [`SLOT_RTAS`]`..+RTAS_VIEWS`.
pub const RTAS_VIEWS: u8 = 4;
/// The root SRV `t<SLOT_RTAS + k>` in `ROOT_CBV_SPACE`: the host top-level structure for the
/// structure view `k` of the program (`k` the place of a site's view load among the
/// distinct view loads of the program's sites, [`view_slot`]: sites that trace one view
/// share its slot), the one whose table slot and dword the user-data dword of kind
/// [`USER_RTAS`]` + k` names (the shader does not read the dword).
pub const SLOT_RTAS: u8 = 248;
/// The root UAV `u<SLOT_INSTANCES + k>` in `ROOT_CBV_SPACE`, read only: the instance array of
/// the host top level bound at `t<SLOT_RTAS + k>` (`larp-gpu` `rt`: per instance index, the
/// byte offset in [`SLOT_POOL`] of the copy of its bottom level's positions, or all ones),
/// which a site that gives the committed triangle's corners reads ([`Field::TriangleVertex`]).
pub const SLOT_INSTANCES: u8 = SLOT_RTAS;
/// The root UAV `u<SLOT_POOL>` in `ROOT_CBV_SPACE`, read only: the pool of the host bottom
/// levels' copies of their triangles' positions (`larp-gpu` `rt`, `Range`).
pub const SLOT_POOL: u8 = 254;
/// The root UAV `u<SLOT_RT_COUNTS>`: four dwords per site at the site's ordinal in the table
/// times 4 ([`counter_site`]), where a site with a candidate body (diagnostics builds)
/// counts the lanes that traced, the candidates, the commits and the lanes that left with a
/// hit ([`has_body`]). A site without one counts nothing.
pub const SLOT_RT_COUNTS: u8 = 252;
/// Dwords of the [`SLOT_RT_COUNTS`] buffer: four for each of up to 512 site ordinals (the
/// table's sites, all programs; a test holds the table to it).
pub const RT_COUNTS: u32 = 4 * 512;
/// Spare VGPRs a program with a candidate body takes once, shared by its sites (each uses them
/// only from its loop head to its X'): the proceed flag and the candidate's field registers.
/// Each group of sites (or lone site) with committed field loads takes [`FIELD_REGS`] more
/// for its committed fields ([`check_all`]).
pub(crate) const SHARED_SPARES: u8 = CANDIDATE_FIELDS + FIELD_REGS;
/// The samples of the committed hits, in the [`SLOT_RT_COUNTS`] buffer from this dword
/// (after the counters and the instance pass's misses): for each of the first
/// [`SAMPLE_SITES`] sites by ordinal, [`SITE_SAMPLES`] dwords: the count of lanes that left
/// a site with a candidate body with a hit, then up to [`SAMPLES_KEPT`] records of
/// [`SAMPLE_DWORDS`], the first such lanes since the host last read and cleared the count. A
/// record: origin x y z, direction x y z, t min, t max, then of the committed hit t,
/// instance index, instance ID, geometry index, primitive index, front face (1 or 0), then
/// two dwords 0 (a record is stored in fours).
pub const SAMPLES_AT: u32 = RT_COUNTS + 4;
pub const SAMPLE_SITES: u32 = 16;
pub const SAMPLE_DWORDS: u32 = 16;
pub const SAMPLES_KEPT: u32 = 16;
pub const SITE_SAMPLES: u32 = 1 + SAMPLES_KEPT * SAMPLE_DWORDS;
/// Dwords of the samples.
pub const SAMPLES: u32 = SAMPLE_SITES * SITE_SAMPLES;
/// `RootType::Other` code: see [`SLOT_RTAS`].
pub const USER_RTAS: u32 = 0x105;

/// Of the site with ordinal `n` (its counters' place), for the host's report: the program's
/// hash, the site's place among the program's sites, the program's number of sites, and the
/// site's entry offset.
pub fn counter_site(n: usize) -> Option<(u64, usize, usize, usize)> {
    TABLE
        .iter()
        .flat_map(|e| e.sites.iter().enumerate().map(move |(k, s)| (e.hash, k, e.sites.len(), s.entry)))
        .nth(n)
}

/// Whether the site with ordinal `n` has a candidate body its query runs (not one query at
/// E, [`Site::opaque_query`]): only such a site has counters and samples in
/// [`SLOT_RT_COUNTS`].
pub fn has_body(n: usize) -> bool {
    site(n as u32).is_some_and(|s| !s.opaque_query())
}

/// Sites in the table, all programs.
pub fn sites_listed() -> usize {
    TABLE.iter().map(|e| e.sites.len()).sum()
}

/// Whether the program with this hash (as logs name it) has sites in the table and is
/// translated with them: not one of [`HELD`], and the tables are not switched off
/// (`LARP_SITE_TABLES=0`).
pub fn listed(hash: u64) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    TABLE.iter().any(|e| e.hash == hash)
        && !HELD.contains(&hash)
        && *ON.get_or_init(|| larp_core::switch::asked("LARP_SITE_TABLES") != Some(false))
}

/// Programs of the table that keep their hand-written replacement (`shaders/replace`), whose
/// code does more than the console's, which the translation follows: their walks are not
/// substituted.
const HELD: [u64; 8] = [
    // The local lights' shadow rays: the atlas written with linear visibility, as its readers
    // take it.
    0x002e_93a6_cc2a_a355,
    0x07c9_3bfb_77fe_cebb,
    0x0e64_f14f_ae06_0d04,
    0x96cc_b14e_f981_fd85,
    0xdbdb_f362_9872_7135,
    // The sun's shadow rays: cutout alpha tested (`leaf_alpha.hlsli`).
    0x693d_1d78_7d4a_22eb,
    0x7ec1_22fc_9eed_f367,
    0xffd9_788b_a9fe_c033,
];

/// Whether the program with this hash has a site with a candidate body: its translation
/// counts in diagnostics builds ([`counted`]).
pub fn has_bodies(hash: u64) -> bool {
    TABLE.iter().any(|e| e.hash == hash && e.sites.iter().any(|s| !s.opaque_query()))
}

/// The place in the table (below [`PROGRAMS`]) of the program with this hash.
pub fn program(hash: u64) -> Option<usize> {
    TABLE.iter().position(|e| e.hash == hash)
}

/// The hash of the program at place `k` in the table.
pub fn program_hash(k: usize) -> Option<u64> {
    TABLE.get(k).map(|e| e.hash)
}

/// The site with ordinal `n`.
pub(crate) fn site(n: u32) -> Option<&'static Site> {
    TABLE.iter().flat_map(|e| e.sites.iter()).nth(n as usize)
}

/// The structure view of the site with ordinal `n`: the place of its view load among the
/// distinct view loads of its program's sites, in table order. For the host's counts and
/// samples (diagnostics builds) only: the translation numbers the views by descriptor
/// ([`view_descriptors`]), which a program that reloads one descriptor before each walk
/// traces as one; this numbering then counts its loads apart. None for a site whose view
/// comes from the view heap ([`Site::heap_view`]), which no structure slot binds.
pub fn view_slot(n: u32) -> Option<u32> {
    let mut first = 0;
    for e in TABLE {
        let len = e.sites.len() as u32;
        if n < first + len {
            let views = program_views(e.sites);
            return views.iter().position(|&v| v == e.sites[(n - first) as usize].view).map(|k| k as u32);
        }
        first += len;
    }
    None
}

/// The distinct view loads of a program's sites, in table order, but those from the view heap.
fn program_views(sites: &[Site]) -> Vec<usize> {
    let mut views: Vec<usize> = Vec::new();
    for s in sites.iter().filter(|s| !s.heap_view()) {
        if !views.contains(&s.view) {
            views.push(s.view);
        }
    }
    views
}

/// Whether the program with this hash has a site whose view comes from the view heap
/// ([`Site::heap_view`]): translated with its sites as host ray queries (its translation then
/// binds a structure slot, [`is_rtas_slot`]: every such program has a site with a view from a
/// table, [`check_all`]), it traces the structures the heap's slots show, which each bind of it
/// must keep (as a replacement's `.views` file's `heap` line asks).
pub fn heap_views(hash: u64) -> bool {
    TABLE.iter().any(|e| e.hash == hash && e.sites.iter().any(Site::heap_view))
}

/// Whether the scalar load at `offset` of `p` (the program with its sites substituted) is the
/// view load of one of its sites whose view comes from the view heap ([`Site::heap_view`]): its
/// dwords only make the addresses of the loads the query's fields replace ([`memory_check`]),
/// and have no host value.
pub(crate) fn heap_view_load(p: &Program, offset: usize) -> bool {
    p.blocks
        .iter()
        .flat_map(|b| b.insts.iter())
        .filter_map(|i| Synthetic::of(&i.machine))
        .filter_map(|s| site(s.site))
        .any(|s| s.heap_view() && s.view_load() == offset)
}

/// The distinct structure views a program's sites trace from tables, in table order: a view load's
/// descriptor as resource tracking finds it (its root parameter and byte offset: a program
/// that loads one descriptor again before each walk traces one view), or, where it is not
/// found at a fixed place, the load itself. The lowering numbers the views the same way, by
/// the descriptor's root slot and dword ([`crate::emit`]'s ray queries).
fn view_descriptors(sites: &[Site], p: &Program, res: Option<&crate::resource::Resources>) -> Vec<(usize, u32)> {
    let mut out: Vec<(usize, u32)> = Vec::new();
    // (a view from the view heap takes no structure slot)
    for site in sites.iter().filter(|s| !s.heap_view()) {
        let found = plan::unique_inst(p, site.view)
            .and_then(|at| res?.scalar.iter().find(|s| s.0 == at).map(|s| s.1))
            .filter(|a| a.dynamic.is_none())
            .map(|a| (a.param, a.offset));
        // (not found: the load's own offset, as a place no descriptor has)
        let key = found.unwrap_or((usize::MAX - 1, site.view as u32));
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// The program's sites and the ordinal of its first, for the site with ordinal `n`.
pub(crate) fn program_of(n: u32) -> Option<(u32, &'static [Site])> {
    let mut first = 0;
    for e in TABLE {
        let len = e.sites.len() as u32;
        if n < first + len {
            return Some((first, e.sites));
        }
        first += len;
    }
    None
}

/// Whether root SRV `slot` is one of the host structures ([`SLOT_RTAS`]).
pub fn is_rtas_slot(slot: u8) -> bool {
    (SLOT_RTAS..SLOT_RTAS + RTAS_VIEWS).contains(&slot)
}

/// The ordinal of the first site of the program with this hash.
fn first_ordinal(hash: u64) -> u32 {
    TABLE.iter().take_while(|e| e.hash != hash).map(|e| e.sites.len() as u32).sum()
}

/// Of [`crate::emit::rules_for`]: the sites of the program with this hash as [`plan`] finds
/// them, every field, and in diagnostics builds the ordinal of its first site, which places
/// its counters and samples in the translation ([`SLOT_RT_COUNTS`]) and follows from the
/// entries before it (a release build reads an ordinal only to find the site again). Whether the
/// program is listed.
pub(super) fn feed(hash: u64, f: &mut super::by_hash::Feed) -> bool {
    let Some(Entry { hash: _, unread, own_lanes, unrolled, sites }) = TABLE.iter().find(|e| e.hash == hash) else {
        return false;
    };
    // (8: shared spare registers, lane flags, groups)
    f.u64(8);
    f.list(sites, feed_site);
    // (the registers left unread, the lanes' own reads and the loops taken pass by pass: none
    // in most entries, then nothing is fed)
    let more = !own_lanes.is_empty() || !unrolled.is_empty();
    if !unread.is_empty() || more {
        f.list(unread, |f, &r| f.u8(r));
    }
    if more {
        f.list(own_lanes, |f, &at| f.usize(at));
        f.list(unrolled, |f, &at| f.usize(at));
    }
    if counted() {
        f.u32(first_ordinal(hash));
    }
    true
}

#[cfg(test)]
pub(super) fn first_table_hash() -> u64 {
    TABLE[0].hash
}

#[cfg(test)]
pub(super) fn table_hashes() -> Vec<u64> {
    TABLE.iter().map(|e| e.hash).collect()
}

fn feed_site(f: &mut super::by_hash::Feed, s: &Site) {
    let Site { entry, exit, test, bottom, ray, view, roots, flags, lane_flags, mask, tmin, outputs, loads, body, group } = s;
    let at = |f: &mut super::by_hash::Feed, at: &Option<usize>| match at {
        None => f.u64(0),
        Some(at) => {
            f.u64(1);
            f.usize(*at);
        }
    };
    let meaning = |m: Meaning| match m {
        Meaning::Hit => 0,
        Meaning::Instance => 1,
        Meaning::Zero => 2,
        Meaning::CommittedTOrEntry => 3,
        Meaning::T => 4,
        Meaning::HitKind => 5,
        Meaning::BaryI => 6,
        Meaning::BaryJ => 7,
        Meaning::Offset => 8,
        Meaning::Stack => 9,
        Meaning::Facing => 10,
    };
    let field = |x: Field| match x {
        Field::InstanceId => 0,
        Field::Contribution => 1,
        Field::Base => 2,
        Field::InstanceIndex => 3,
        Field::Geometry => 4,
        Field::Primitive => 5,
        Field::TriangleOrder => 6,
        Field::Scale => 7,
        Field::ObjectToWorld(k) => 0x100 | u64::from(k),
        Field::TriangleVertex(k) => 0x200 | u64::from(k),
    };
    f.usize(*entry);
    f.usize(*exit);
    f.usize(*test);
    at(f, bottom);
    // (a ray with an SGPR element: below)
    f.list(ray, |f, &r| f.u8(r as u8));
    f.usize(*view);
    f.list(roots, |f, &r| f.usize(r));
    f.u32(*flags);
    at(f, &lane_flags.map(usize::from));
    f.u32(*mask);
    match *tmin {
        Tmin::Const(t) => {
            f.u64(0);
            f.u32(t.to_bits());
        }
        Tmin::Reg { reg, test } => {
            f.u64(1);
            f.u8(reg);
            f.usize(test);
        }
    }
    f.list(outputs, |f, &(r, m)| {
        f.u8(r);
        f.u64(meaning(m));
    });
    f.list(loads, |f, &(at, x)| {
        f.usize(at);
        f.u64(field(x));
    });
    match body {
        None => f.u64(0),
        Some(Body { c, j, decision, commit, candidates, loads, scalars }) => {
            f.u64(1);
            f.usize(*c);
            f.usize(*j);
            f.u8(*decision);
            match *commit {
                Commit::Eq(v) => {
                    f.u64(0);
                    f.u32(v);
                }
                Commit::Ne(v) => {
                    f.u64(1);
                    f.u32(v);
                }
            }
            f.list(candidates, |f, &(r, m)| {
                f.u8(r);
                f.u64(meaning(m));
            });
            f.list(loads, |f, &(at, x)| {
                f.usize(at);
                f.u64(field(x));
            });
            f.list(scalars, |f, &(r, m)| {
                f.u8(r);
                f.u64(meaning(m));
            });
        }
    }
    f.list(group, |f, &k| f.usize(k));
    if ray.iter().any(|&r| r & RAY_SGPR != 0) {
        f.u64(u64::from(RAY_SGPR));
        f.list(ray, |f, &r| f.u64(u64::from(r)));
    }
}

/// What a synthetic instruction does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The query, at E: writes the outputs (lanes in EXEC).
    Query,
    /// At the program's start (a program with a candidate body), once: the spare registers
    /// (the shared ones and every committed field block) 0 in every lane.
    Init,
    /// A site with a candidate body, at E: allocates the query and traces the ray in the
    /// lanes in EXEC whose ray is valid; writes nothing.
    Trace,
    /// At the loop head P: the proceed flag ([`PROCEED`]) 1 where the query has a
    /// candidate (only in lanes that traced), else 0, in every lane.
    Proceed,
    /// At P', the edge into the body: the candidate registers and the candidate's field
    /// registers ([`CANDIDATE_FIELDS`]).
    Candidate,
    /// At J: `CommitNonOpaqueTriangleHit` where the decision register holds the commit
    /// value, under J's guard.
    Commit,
    /// At X', the edge out of the loop to X: the committed outputs and the committed
    /// field registers (from [`Synthetic::fields`]).
    Committed,
}

/// The `v_nop` word and the mark after it: an instruction of ours, never decoded from code.
const VNOP: u32 = 0x7E00_0000;
const MARK: u32 = 0x5254_4851;

/// Among a program's shared spare registers ([`SHARED_SPARES`]): the proceed flag, then the
/// candidate's field registers ([`Field::slot`] order). The committed field blocks follow
/// them.
pub(crate) const PROCEED: u8 = 0;
pub(crate) const CANDIDATE_FIELDS: u8 = 1;

/// A synthetic instruction ([`Kind`]) of site `site` (ordinal), with the first of the
/// program's shared spare registers and the first of the committed field registers it writes:
/// its group's block where the group has committed field loads, else the shared candidate
/// field registers, which nothing reads after X' (the next site's P' writes them before its
/// body reads them). For [`Kind::Init`], `fields` is the number of spare registers from
/// `spare` (shared and committed blocks) it sets to 0.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Synthetic {
    pub kind: Kind,
    pub site: u32,
    pub spare: u8,
    pub fields: u8,
}

const KINDS: [Kind; 7] = [
    Kind::Query,
    Kind::Init,
    Kind::Trace,
    Kind::Proceed,
    Kind::Candidate,
    Kind::Commit,
    Kind::Committed,
];

impl Synthetic {
    /// The synthetic instruction `inst` is, if it is one.
    pub(crate) fn of(inst: &Instruction) -> Option<Synthetic> {
        let w = &inst.words;
        if w.len() != 6 || w[0] != VNOP || w[1] != MARK {
            return None;
        }
        let kind = *KINDS.get(w[2] as usize)?;
        Some(Synthetic { kind, site: w[3], spare: w[4] as u8, fields: w[5] as u8 })
    }

    fn machine(self, offset: usize) -> Instruction {
        let kind = KINDS.iter().position(|&k| k == self.kind).expect("listed") as u32;
        Instruction {
            offset,
            encoding: Encoding::Vop1,
            opcode: 0,
            words: crate::gfx10::Words::from([VNOP, MARK, kind, self.site, u32::from(self.spare), u32::from(self.fields)]),
        }
    }

    /// The proceed flag of a site with a candidate body.
    pub(crate) fn proceed(self) -> Reg {
        Reg::V(self.spare + PROCEED)
    }

    /// The candidate's field registers.
    pub(crate) fn candidate_fields(self) -> Vec<Reg> {
        (0..FIELD_REGS).map(|k| Reg::V(self.spare + CANDIDATE_FIELDS + k)).collect()
    }

    /// The committed hit's field registers ([`Site::committed_field_count`]).
    pub(crate) fn committed_fields(self) -> Vec<Reg> {
        let count = site(self.site).map_or(FIELD_REGS, Site::committed_field_count);
        (0..count).map(|k| Reg::V(self.fields + k)).collect()
    }

    /// Of [`Kind::Init`]: the spare registers it sets, `fields` of them from [`Self::spare`]
    /// (the shared ones, [`PROCEED`] and [`CANDIDATE_FIELDS`], then the committed field
    /// blocks).
    pub(crate) fn spares(self) -> Vec<Reg> {
        (0..self.fields).map(|k| Reg::V(self.spare + k)).collect()
    }

    /// Registers read and written (the IR's effects; a VGPR written is read too, for the
    /// lanes that keep it).
    pub(crate) fn effects(self, lanes: u8) -> (Vec<Reg>, Vec<Reg>) {
        let Some(site) = site(self.site) else { return (Vec::new(), Vec::new()) };
        let outputs: Vec<Reg> = site.outputs.iter().map(|o| Reg::V(o.0)).collect();
        let spares = self.spares();
        let candidates: Vec<Reg> = site
            .body
            .iter()
            .flat_map(|b| b.candidates.iter().map(|c| Reg::V(c.0)).chain(b.scalars.iter().map(|c| Reg::S(c.0))))
            .chain(self.candidate_fields())
            .collect();
        let committed: Vec<Reg> = outputs.iter().copied().chain(self.committed_fields()).collect();
        let reads_and = |w: &[Reg]| -> Vec<Reg> { self.operand_reads(lanes).into_iter().chain(w.iter().copied()).collect() };
        let (reads, writes) = match self.kind {
            // (with the committed field registers, where it gives them)
            Kind::Query if site.extended_fields() => (reads_and(&committed), committed),
            Kind::Query => (self.operand_reads(lanes).into_iter().chain(outputs.clone()).collect(), outputs),
            // (at the program's start, in every lane: nothing to keep)
            Kind::Init => (Vec::new(), spares),
            Kind::Trace | Kind::Commit => (self.operand_reads(lanes), Vec::new()),
            Kind::Proceed => (reads_and(&[self.proceed()]), vec![self.proceed()]),
            Kind::Candidate => (reads_and(&candidates), candidates),
            Kind::Committed => (reads_and(&committed), committed),
        };
        (dedup(reads), writes)
    }

    /// [`crate::ir::operand_reads`]: its reads without the old value of a register it
    /// only writes.
    pub(crate) fn operand_reads(self, lanes: u8) -> Vec<Reg> {
        let Some(site) = site(self.site) else { return Vec::new() };
        let exec = (0..lanes).map(|i| Reg::S(EXEC + i));
        match self.kind {
            Kind::Query => dedup(site.inputs().into_iter().chain(exec).collect()),
            Kind::Init => Vec::new(),
            Kind::Trace => dedup(site.ray_inputs().into_iter().chain(exec).collect()),
            Kind::Proceed | Kind::Candidate => exec.collect(),
            Kind::Commit => {
                let decision = site.body.as_ref().map(|b| Reg::V(b.decision));
                dedup(decision.into_iter().chain(exec).collect())
            }
            Kind::Committed => dedup(site.entry_outputs().into_iter().chain(exec).collect()),
        }
    }

    fn inst(self, offset: usize, wave64: bool) -> Inst {
        let machine = self.machine(offset);
        let fields = machine.fields(wave64);
        let (reads, writes) = self.effects(1 + u8::from(wave64));
        Inst {
            machine,
            fields,
            reads: reads.into_iter().map(|r| (r, crate::ir::NONE)).collect(),
            writes: writes.into_iter().map(|r| (r, crate::ir::NONE)).collect(),
        }
    }
}
