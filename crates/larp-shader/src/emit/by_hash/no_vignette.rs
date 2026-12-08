// The entries of `by_hash::NO_VIGNETTE` (`LARP_NO_VIGNETTE=1`): data only, read by the code
// there; not part of the translator's identity (`crate::sources`): each program's cache key
// takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The title's vignette, in the twelve builds of its final composite pixel program (source
// 97148495: PS_Composite and its NMB, Noise, DM and MaskedLUTs variants). Each builds a mask
// from the screen position (attribute 0): `uv` less a centre (constants 0x250), turned and
// scaled (0x270), its squared length less a radius, a falloff `1 - exp(-10 x)`; times a
// strength (0x26c, the fourth of the four dwords loaded from 0x260 into s[8:11]). Then, where
// `s_cmp_eq_u32 s11, 0` does not skip it, the colour is drawn toward itself times the tint
// s8..s10 by the mask: `c += (tint * c - c) * mask`, the darkening toward the edges.
//
// The entry makes that compare `s_cmp_eq_u32 0, 0`: SCC is 1 and the branch after it always
// skips the tint, the path the title itself takes with a strength of 0. Nothing else reads
// the mask. Left as they are: the same mask's earlier blend toward another image (its own
// compare of the 0x26c dword), the separate radial overlay (constants 0x210..0x230), grain,
// LUTs and the rest of the program.
{
/// `s_cmp_eq_u32 0, 0`.
const ALWAYS: &[u32] = &[0xBF06_8080];
&[
    // PS_Composite, 7c649c422f6208e4: s_cmp_eq_u32 s11, 0 at 0x8f0.
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x8f0, to: 0x8f4, every_host: true, words: ALWAYS },
    // PS_CompositeDM, bfd618d6a92d6fbd: s_cmp_eq_u32 s11, 0 at 0x900.
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x900, to: 0x904, every_host: true, words: ALWAYS },
    // PS_CompositeNMB, 6318f669e4f17d65: s_cmp_eq_u32 s11, 0 at 0x938.
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x938, to: 0x93c, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDM, 04162eaed327d750: s_cmp_eq_u32 s11, 0 at 0x950.
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x950, to: 0x954, every_host: true, words: ALWAYS },
    // PS_CompositeNoise, 21da915f3071c7a5: s_cmp_eq_u32 s11, 0 at 0x93c.
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x93c, to: 0x940, every_host: true, words: ALWAYS },
    // PS_CompositeNoiseDM, 0d516ef9c316e80e: s_cmp_eq_u32 s11, 0 at 0x970.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x970, to: 0x974, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61: s_cmp_eq_u32 s11, 0 at 0x984.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x984, to: 0x988, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f: s_cmp_eq_u32 s11, 0 at 0x9c0.
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x9c0, to: 0x9c4, every_host: true, words: ALWAYS },
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a: s_cmp_eq_u32 s11, 0 at 0x93c.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x93c, to: 0x940, every_host: true, words: ALWAYS },
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24: s_cmp_eq_u32 s11, 0 at 0x970.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x970, to: 0x974, every_host: true, words: ALWAYS },
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0: s_cmp_eq_u32 s11, 0 at 0x984.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x984, to: 0x988, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf: s_cmp_eq_u32 s11, 0 at 0x9c0.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x9c0, to: 0x9c4, every_host: true, words: ALWAYS },
    // Local change: the vignette mask's first use, its blend toward another image (the
    // compare of the 0x26c strength before the mask's first computation; v12 stays 0, the
    // title's own path with a strength of 0), in the same twelve programs, same order.
    // PS_Composite, 7c649c422f6208e4: s_cmp_eq_u32 s11, 0 at 0x41c.
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x41c, to: 0x420, every_host: true, words: ALWAYS },
    // PS_CompositeDM, bfd618d6a92d6fbd: s_cmp_eq_u32 s11, 0 at 0x430.
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x430, to: 0x434, every_host: true, words: ALWAYS },
    // PS_CompositeNMB, 6318f669e4f17d65: s_cmp_eq_u32 s11, 0 at 0x468.
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x468, to: 0x46c, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDM, 04162eaed327d750: s_cmp_eq_u32 s11, 0 at 0x480.
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x480, to: 0x484, every_host: true, words: ALWAYS },
    // PS_CompositeNoise, 21da915f3071c7a5: s_cmp_eq_u32 s11, 0 at 0x424.
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x424, to: 0x428, every_host: true, words: ALWAYS },
    // PS_CompositeNoiseDM, 0d516ef9c316e80e: s_cmp_eq_u32 s11, 0 at 0x460.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x460, to: 0x464, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61: s_cmp_eq_u32 s11, 0 at 0x470.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x470, to: 0x474, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f: s_cmp_eq_u32 s11, 0 at 0x4ac.
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x4ac, to: 0x4b0, every_host: true, words: ALWAYS },
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a: s_cmp_eq_u32 s11, 0 at 0x424.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x424, to: 0x428, every_host: true, words: ALWAYS },
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24: s_cmp_eq_u32 s11, 0 at 0x460.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x460, to: 0x464, every_host: true, words: ALWAYS },
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0: s_cmp_eq_u32 s11, 0 at 0x470.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x470, to: 0x474, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf: s_cmp_eq_u32 s11, 0 at 0x4ac.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x4ac, to: 0x4b0, every_host: true, words: ALWAYS },
    // Local change: the radial overlay (constants 0x210..0x230, its strength 0x22c), a
    // colour toward which the picture is drawn by a ramp of the distance from a centre:
    // the compare of 0x22c that skips it, as the title does with a strength of 0.
    // PS_Composite, 7c649c422f6208e4: s_cmp_eq_u32 s27, 0 at 0x1204.
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x1204, to: 0x1208, every_host: true, words: ALWAYS },
    // PS_CompositeDM, bfd618d6a92d6fbd: s_cmp_eq_u32 s43, 0 at 0x120c.
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x120c, to: 0x1210, every_host: true, words: ALWAYS },
    // PS_CompositeNMB, 6318f669e4f17d65: s_cmp_eq_u32 s27, 0 at 0x124c.
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x124c, to: 0x1250, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDM, 04162eaed327d750: s_cmp_eq_u32 s43, 0 at 0x1264.
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x1264, to: 0x1268, every_host: true, words: ALWAYS },
    // PS_CompositeNoise, 21da915f3071c7a5: s_cmp_eq_u32 s27, 0 at 0x127c.
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x127c, to: 0x1280, every_host: true, words: ALWAYS },
    // PS_CompositeNoiseDM, 0d516ef9c316e80e: s_cmp_eq_u32 s27, 0 at 0x12b4.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x12b4, to: 0x12b8, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61: s_cmp_eq_u32 s27, 0 at 0x12c4.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x12c4, to: 0x12c8, every_host: true, words: ALWAYS },
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f: s_cmp_eq_u32 s27, 0 at 0x1304.
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x1304, to: 0x1308, every_host: true, words: ALWAYS },
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a: s_cmp_eq_u32 s27, 0 at 0x1854.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x1854, to: 0x1858, every_host: true, words: ALWAYS },
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24: s_cmp_eq_u32 s27, 0 at 0x188c.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x188c, to: 0x1890, every_host: true, words: ALWAYS },
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0: s_cmp_eq_u32 s27, 0 at 0x189c.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x189c, to: 0x18a0, every_host: true, words: ALWAYS },
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf: s_cmp_eq_u32 s27, 0 at 0x18dc.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x18dc, to: 0x18e0, every_host: true, words: ALWAYS },
]
}
