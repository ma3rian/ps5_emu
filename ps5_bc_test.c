#include <stdint.h>
int sceKernelDebugOutText(int channel, const char *text);
int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int sceGnmInsertWaitFlipDone(uint32_t *dcb, uint32_t sizeInDwords, int videoOutHandle, uint32_t rtIndex);

__attribute__((aligned(256))) static const uint32_t vs[] = { 0x7E000300, 0xF80008CF, 0x03020100, 0xBF810000 };
__attribute__((aligned(256))) static const uint32_t ps[] = { 0xF0000000, 0x00000000, 0xF800000F, 0x03020100, 0xBF810000 };
__attribute__((aligned(256))) static const uint8_t bc1_block[8] = { 0x00, 0xF8, 0x1F, 0x00, 0x55, 0xAA, 0x55, 0xAA };
__attribute__((aligned(256))) static float quad[6 * 8] = {
    -0.5f,  0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
     0.5f,  0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
     0.5f, -0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
    -0.5f,  0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
     0.5f, -0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
    -0.5f, -0.5f, 0.2f, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f,
};
static uint32_t dcb[32];
#define PM4_TYPE3(op, cnt) ((3u << 30) | (((cnt) & 0x3FFFu) << 16) | (((op) & 0xFFu) << 8))
void _start(void) {
    uintptr_t v = (uintptr_t)vs, p = (uintptr_t)ps, b = (uintptr_t)quad, t = (uintptr_t)bc1_block;
    int i = 0;
    dcb[i++] = PM4_TYPE3(0x76, 2); dcb[i++] = 0x48; dcb[i++] = v >> 8; dcb[i++] = v >> 40;
    dcb[i++] = PM4_TYPE3(0x76, 2); dcb[i++] = 0x08; dcb[i++] = p >> 8; dcb[i++] = p >> 40;
    dcb[i++] = PM4_TYPE3(0x79, 2); dcb[i++] = 0;    dcb[i++] = (uint32_t)b; dcb[i++] = b >> 32;
    dcb[i++] = PM4_TYPE3(0x76, 3); dcb[i++] = 0x0C; dcb[i++] = t >> 8; dcb[i++] = t >> 40;
    dcb[i++] = (3u) | (3u << 14) | (1u << 28);
    dcb[i++] = PM4_TYPE3(0x2D, 1); dcb[i++] = 6; dcb[i++] = 0;
    void *dcbs[1] = { dcb }; uint32_t sz[1] = { (uint32_t)(i * 4) };
    sceGnmSubmitCommandBuffers(1, dcbs, sz, 0, 0);
    sceGnmInsertWaitFlipDone(dcb, (uint32_t)i, 1, 0);
    sceKernelDebugOutText(0, "[BC1 Test] Submitted BC1 compressed texture draw!\n");
    while (1) {}
}
