#ifndef LARP_MUL_HI_INCLUDED
#define LARP_MUL_HI_INCLUDED

// The high dword of a 32 x 32-bit product in 32-bit arithmetic, exact for every operand:
// NVIDIA driver 635.05 refuses a pipeline whose shader multiplies two variables as 64-bit
// integers (0x8007000E).
uint mul_hi32(uint a, uint b)
{
    uint al = a & 0xffffu, ah = a >> 16u;
    uint bl = b & 0xffffu, bh = b >> 16u;
    uint hl = ah * bl;
    uint cross = ((al * bl) >> 16u) + (hl & 0xffffu) + al * bh;
    return ah * bh + (hl >> 16u) + (cross >> 16u);
}

#endif
