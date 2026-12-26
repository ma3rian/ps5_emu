#include <stdint.h>
#include <stddef.h>

int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int sceKernelDebugOutText(int channel, const char *text);

// RDNA 2 Compute Shader:
// v0 starts with buffer[gid.x], v1 starts with float(gid.x)
// V_ADD_F32 v0, v0, v1 -> buffer[gid.x] = buffer[gid.x] + float(gid.x)
__attribute__((aligned(256)))
static const uint32_t rdna2_cs[] = {
    0x06000300, // V_ADD_F32 v0, v0, v1
    0xBF810000  // S_ENDPGM
};

__attribute__((aligned(256)))
static float g_compute_buf[64];
static uint32_t pm4_cmd_buffer[32];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))

void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 Gnm Compute Dispatch Test (IT_DISPATCH_DIRECT -> Vulkan 1.4) ===\n");

    for (int i = 0; i < 64; i++) {
        g_compute_buf[i] = 100.0f;
    }

    uintptr_t cs_addr = (uintptr_t)rdna2_cs;
    uintptr_t buf_addr = (uintptr_t)g_compute_buf;

    // Bind Compute Shader (reg 0x20C)
    pm4_cmd_buffer[0] = PM4_TYPE3(0x76, 2);
    pm4_cmd_buffer[1] = 0x20C;
    pm4_cmd_buffer[2] = (uint32_t)(cs_addr >> 8);
    pm4_cmd_buffer[3] = (uint32_t)(cs_addr >> 40);

    // Bind Storage Buffer (reg 0x210)
    pm4_cmd_buffer[4] = PM4_TYPE3(0x76, 3);
    pm4_cmd_buffer[5] = 0x210;
    pm4_cmd_buffer[6] = (uint32_t)(buf_addr & 0xFFFFFFFFu);
    pm4_cmd_buffer[7] = (uint32_t)(buf_addr >> 32);
    pm4_cmd_buffer[8] = sizeof(g_compute_buf);

    // Dispatch 1x1x1 workgroup (64 threads) via IT_DISPATCH_DIRECT (0x15)
    pm4_cmd_buffer[9]  = PM4_TYPE3(0x15, 3);
    pm4_cmd_buffer[10] = 1;
    pm4_cmd_buffer[11] = 1;
    pm4_cmd_buffer[12] = 1;
    pm4_cmd_buffer[13] = 0;

    void *dcbs[1] = { pm4_cmd_buffer };
    uint32_t dcb_sizes[1] = { 14 * sizeof(uint32_t) };
    sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, 0, 0);

    if (g_compute_buf[0] == 100.0f && g_compute_buf[7] == 107.0f && g_compute_buf[63] == 163.0f) {
        sceKernelDebugOutText(0, "[Compute OK] RTX 4080 SUPER verified: buf[0]=100, buf[7]=107, buf[63]=163!\n");
    } else {
        sceKernelDebugOutText(0, "[Compute FAIL] Unexpected buffer values.\n");
    }

    while (1) {}
}
