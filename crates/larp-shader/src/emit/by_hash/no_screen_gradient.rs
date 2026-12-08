// The entries of `by_hash::NO_SCREEN_GRADIENT` (`LARP_NO_SCREEN_GRADIENT=1`, local change): data
// only, read by the code there; not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`), only with the switch on.
//
// The title's screen gradient ("dark edges", the timecycle's postfx_grad_* rows 0x290..0x30c):
// a vertical and a horizontal tint, each from a row of a small curve texture and those
// constants, that the final composite multiplies into the scene colour per channel before the
// vignette, local exposure, bloom and the tone map (about x0.3 at the bottom, x0.1 at the top).
// CS_ComputeLuminanceBilateralGrid multiplies the same two tints into the colour it builds the
// local-exposure grid from, so both are left out together: the composite's luminance still
// finds its own bin in the grid (leaving it in the grid alone gives block halos on sky and trees,
// as sov87/hdr-larp notes).
//
// Each entry replaces one of the six multiplies of a colour channel by a tint: with
// `v_mov_b32 dst, colour` where the colour came in another register, or with `s_nop` where the
// product was written over the colour's own register. Found by following the values from the
// 0x290..0x30c loads and the curve texture (`image_load`) and from the scene sample (the
// 3-channel `image_sample`) through each program's code (`larp shader-info --disasm`); the
// tint registers are left as they are for anything else that reads them.
{
const fn mov(dst: u32, src: u32) -> u32 { 0x7E00_0200 | (dst << 17) | (256 + src) }
const NOP: u32 = 0xBF80_0000;
&[
    // PS_Composite, 7c649c422f6208e4.
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x3f0, to: 0x3f4, every_host: true, words: &[mov(6, 10)] }, // 0E0C1511 v6, v17, v10
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x3f4, to: 0x3f8, every_host: true, words: &[mov(10, 11)] }, // 0E141712 v10, v18, v11
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x3f8, to: 0x3fc, every_host: true, words: &[NOP] }, // 0E0C2906 v6, v6, v20
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x3fc, to: 0x400, every_host: true, words: &[mov(11, 10)] }, // 0E162B0A v11, v10, v21
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x400, to: 0x404, every_host: true, words: &[mov(10, 12)] }, // 0E141913 v10, v19, v12
    Code { len: 5888, fnv: 0x87a3_6d85_8d6f_0e95, from: 0x404, to: 0x408, every_host: true, words: &[NOP] }, // 0E141B0A v10, v10, v13
    // PS_CompositeNMB, 6318f669e4f17d65.
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x420, to: 0x424, every_host: true, words: &[mov(12, 15)] }, // 0E181F13 v12, v19, v15
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x438, to: 0x43c, every_host: true, words: &[mov(11, 14)] }, // 0E161D12 v11, v18, v14
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x444, to: 0x448, every_host: true, words: &[mov(7, 13)] }, // 0E0E1B11 v7, v17, v13
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x448, to: 0x44c, every_host: true, words: &[mov(10, 12)] }, // 0E14150C v10, v12, v10
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x44c, to: 0x450, every_host: true, words: &[NOP] }, // 0E162B0B v11, v11, v21
    Code { len: 5952, fnv: 0xd615_4469_48ff_59d1, from: 0x450, to: 0x454, every_host: true, words: &[NOP] }, // 0E0E2907 v7, v7, v20
    // PS_CompositeNoise, 21da915f3071c7a5.
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x3f8, to: 0x3fc, every_host: true, words: &[mov(6, 10)] }, // 0E0C1511 v6, v17, v10
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x3fc, to: 0x400, every_host: true, words: &[mov(10, 11)] }, // 0E141712 v10, v18, v11
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x400, to: 0x404, every_host: true, words: &[NOP] }, // 0E0C2906 v6, v6, v20
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x404, to: 0x408, every_host: true, words: &[mov(11, 10)] }, // 0E162B0A v11, v10, v21
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x408, to: 0x40c, every_host: true, words: &[mov(10, 12)] }, // 0E141913 v10, v19, v12
    Code { len: 7296, fnv: 0x647f_88fb_e0eb_82e7, from: 0x40c, to: 0x410, every_host: true, words: &[NOP] }, // 0E141B0A v10, v10, v13
    // PS_CompositeNMBNoise, 5970ee6dbc47ec61.
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x428, to: 0x42c, every_host: true, words: &[mov(12, 15)] }, // 0E181F13 v12, v19, v15
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x440, to: 0x444, every_host: true, words: &[mov(11, 14)] }, // 0E161D12 v11, v18, v14
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x44c, to: 0x450, every_host: true, words: &[mov(6, 13)] }, // 0E0C1B11 v6, v17, v13
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x450, to: 0x454, every_host: true, words: &[mov(10, 12)] }, // 0E14150C v10, v12, v10
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x454, to: 0x458, every_host: true, words: &[NOP] }, // 0E162B0B v11, v11, v21
    Code { len: 7360, fnv: 0x832f_8a4f_aac4_f4bf, from: 0x458, to: 0x45c, every_host: true, words: &[NOP] }, // 0E0C2906 v6, v6, v20
    // PS_CompositeDM, bfd618d6a92d6fbd.
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x274, to: 0x278, every_host: true, words: &[mov(6, 16)] }, // 0E0C2106 v6, v6, v16
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x284, to: 0x288, every_host: true, words: &[NOP] }, // 0E0C1906 v6, v6, v12
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x2fc, to: 0x300, every_host: true, words: &[mov(12, 17)] }, // 0E18230C v12, v12, v17
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x360, to: 0x364, every_host: true, words: &[NOP] }, // 0E18210C v12, v12, v16
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x3a8, to: 0x3ac, every_host: true, words: &[mov(19, 18)] }, // 0E262510 v19, v16, v18
    Code { len: 5888, fnv: 0x92cc_9787_45d9_ff21, from: 0x3d4, to: 0x3d8, every_host: true, words: &[mov(15, 19)] }, // 0E1E1B13 v15, v19, v13
    // PS_CompositeNMBDM, 04162eaed327d750.
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x42c, to: 0x430, every_host: true, words: &[mov(12, 19)] }, // 0E18270F v12, v15, v19
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x434, to: 0x438, every_host: true, words: &[mov(15, 8)] }, // 0E1E1110 v15, v16, v8
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x43c, to: 0x440, every_host: true, words: &[mov(13, 20)] }, // 0E1A2912 v13, v18, v20
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x44c, to: 0x450, every_host: true, words: &[NOP] }, // 0E182F0C v12, v12, v23
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x450, to: 0x454, every_host: true, words: &[mov(8, 15)] }, // 0E10310F v8, v15, v24
    Code { len: 5952, fnv: 0x5d31_187e_e21e_0397, from: 0x458, to: 0x45c, every_host: true, words: &[NOP] }, // 0E1A1D0D v13, v13, v14
    // PS_CompositeNoiseDM, 0d516ef9c316e80e.
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x2f0, to: 0x2f4, every_host: true, words: &[mov(19, 12)] }, // 0E261913 v19, v19, v12
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x304, to: 0x308, every_host: true, words: &[mov(12, 13)] }, // 0E181B14 v12, v20, v13
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x43c, to: 0x440, every_host: true, words: &[mov(6, 19)] }, // 0E0C2D13 v6, v19, v22
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x440, to: 0x444, every_host: true, words: &[mov(13, 12)] }, // 0E1A2F0C v13, v12, v23
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x444, to: 0x448, every_host: true, words: &[mov(12, 14)] }, // 0E181D15 v12, v21, v14
    Code { len: 7360, fnv: 0x33ee_0c14_5610_ff30, from: 0x448, to: 0x44c, every_host: true, words: &[NOP] }, // 0E181F0C v12, v12, v15
    // PS_CompositeNMBNoiseDM, edc1d860ca8cdb6f.
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x33c, to: 0x340, every_host: true, words: &[NOP] }, // 0E1E1F13 v15, v19, v15
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x474, to: 0x478, every_host: true, words: &[mov(13, 16)] }, // 0E1A2114 v13, v20, v16
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x488, to: 0x48c, every_host: true, words: &[mov(14, 17)] }, // 0E1C2315 v14, v21, v17
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x48c, to: 0x490, every_host: true, words: &[mov(6, 15)] }, // 0E0C2D0F v6, v15, v22
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x490, to: 0x494, every_host: true, words: &[NOP] }, // 0E1A2F0D v13, v13, v23
    Code { len: 7424, fnv: 0xdb43_9906_ab2e_fc9e, from: 0x494, to: 0x498, every_host: true, words: &[mov(12, 14)] }, // 0E18190E v12, v14, v12
    // PS_CompositeMaskedLUTs, be9c4e3519c1360a.
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x3f8, to: 0x3fc, every_host: true, words: &[mov(6, 10)] }, // 0E0C1511 v6, v17, v10
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x3fc, to: 0x400, every_host: true, words: &[mov(10, 11)] }, // 0E141712 v10, v18, v11
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x400, to: 0x404, every_host: true, words: &[NOP] }, // 0E0C2906 v6, v6, v20
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x404, to: 0x408, every_host: true, words: &[mov(11, 10)] }, // 0E162B0A v11, v10, v21
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x408, to: 0x40c, every_host: true, words: &[mov(10, 12)] }, // 0E141913 v10, v19, v12
    Code { len: 8768, fnv: 0x4948_6e8e_ead0_229b, from: 0x40c, to: 0x410, every_host: true, words: &[NOP] }, // 0E141B0A v10, v10, v13
    // PS_CompositeNMBMaskedLUTs, 31d25b75128c30a0.
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x428, to: 0x42c, every_host: true, words: &[mov(12, 15)] }, // 0E181F13 v12, v19, v15
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x440, to: 0x444, every_host: true, words: &[mov(11, 14)] }, // 0E161D12 v11, v18, v14
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x44c, to: 0x450, every_host: true, words: &[mov(6, 13)] }, // 0E0C1B11 v6, v17, v13
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x450, to: 0x454, every_host: true, words: &[mov(10, 12)] }, // 0E14150C v10, v12, v10
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x454, to: 0x458, every_host: true, words: &[NOP] }, // 0E162B0B v11, v11, v21
    Code { len: 8832, fnv: 0x4d6c_466f_1806_0f0a, from: 0x458, to: 0x45c, every_host: true, words: &[NOP] }, // 0E0C2906 v6, v6, v20
    // PS_CompositeDMMaskedLUTs, 7e423c68e6346a24.
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x2f0, to: 0x2f4, every_host: true, words: &[mov(19, 12)] }, // 0E261913 v19, v19, v12
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x304, to: 0x308, every_host: true, words: &[mov(12, 13)] }, // 0E181B14 v12, v20, v13
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x43c, to: 0x440, every_host: true, words: &[mov(6, 19)] }, // 0E0C2D13 v6, v19, v22
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x440, to: 0x444, every_host: true, words: &[mov(13, 12)] }, // 0E1A2F0C v13, v12, v23
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x444, to: 0x448, every_host: true, words: &[mov(12, 14)] }, // 0E181D15 v12, v21, v14
    Code { len: 8832, fnv: 0x39bc_c800_033a_8770, from: 0x448, to: 0x44c, every_host: true, words: &[NOP] }, // 0E181F0C v12, v12, v15
    // PS_CompositeNMBDMMaskedLUTs, 7a5b7c591df68abf.
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x33c, to: 0x340, every_host: true, words: &[NOP] }, // 0E1E1F13 v15, v19, v15
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x474, to: 0x478, every_host: true, words: &[mov(13, 16)] }, // 0E1A2114 v13, v20, v16
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x488, to: 0x48c, every_host: true, words: &[mov(14, 17)] }, // 0E1C2315 v14, v21, v17
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x48c, to: 0x490, every_host: true, words: &[mov(6, 15)] }, // 0E0C2D0F v6, v15, v22
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x490, to: 0x494, every_host: true, words: &[NOP] }, // 0E1A2F0D v13, v13, v23
    Code { len: 8896, fnv: 0x6946_e105_aa2f_10b3, from: 0x494, to: 0x498, every_host: true, words: &[mov(12, 14)] }, // 0E18190E v12, v14, v12
    // CS_ComputeLuminanceBilateralGrid, fd055897 (BilateralGrid).
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x420, to: 0x424, every_host: true, words: &[mov(14, 51)] }, // 0E1C670D v14, v13, v51
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x428, to: 0x42c, every_host: true, words: &[mov(15, 49)] }, // 0E1E6330 v15, v48, v49
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x42c, to: 0x430, every_host: true, words: &[mov(16, 50)] }, // 0E206535 v16, v53, v50
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x430, to: 0x434, every_host: true, words: &[NOP] }, // 0E1C5F0E v14, v14, v47
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x434, to: 0x438, every_host: true, words: &[NOP] }, // 0E1E290F v15, v15, v20
    Code { len: 2816, fnv: 0x7ebe_ae6e_3b6b_3fc3, from: 0x438, to: 0x43c, every_host: true, words: &[NOP] }, // 0E204510 v16, v16, v34
]
}
