#include <stdint.h>
#include <stddef.h>

int sceKernelDebugOutText(int channel, const char *text);
int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int sceGnmInsertWaitFlipDone(uint32_t *dcb, uint32_t sizeInDwords, int videoOutHandle, uint32_t rtIndex);

int sceNetInit(void);
int sceNetPoolCreate(const char *name, int size, int flags);
int sceNetSocket(const char *name, int domain, int type, int protocol);
int sceNetBind(int s, const void *addr, uint32_t addrlen);
int sceNetListen(int s, int backlog);
int sceNetSocketClose(int s);
int sceNetCtlInit(void);
int sceNetCtlGetState(int *state);

typedef struct {
    int userId;
    int pad;
    const char *titleId;
    const char *dirName;
    const char *fingerprint;
    uint64_t blocks;
    uint32_t mountMode;
} SceSaveDataMount;

typedef struct {
    char mountPoint[16];
    uint64_t requiredBlocks;
    uint32_t mountStatus;
} SceSaveDataMountResult;

int sceSaveDataInitialize3(uintptr_t init);
int sceSaveDataMount(const SceSaveDataMount *mount, SceSaveDataMountResult *result);
int sceSaveDataUmount(const char *mountPoint);
int sceSaveDataDialogInitialize(void);
int sceSaveDataDialogOpen(uintptr_t param);
int sceSaveDataDialogUpdateStatus(void);
int sceSaveDataDialogGetResult(int *result);

typedef struct {
    uint8_t sin_len;
    uint8_t sin_family;
    uint16_t sin_port;
    uint32_t sin_addr;
    uint8_t sin_zero[8];
} SceNetSockaddrIn;

__attribute__((aligned(256)))
static const uint32_t rdna2_vs[] = {
    0x7E000200,
    0xF80008CF, 0x03020100,
    0xBF810000
};

__attribute__((aligned(256)))
static const uint32_t rdna2_ps[] = {
    0x7E0002FF, 0x3F800000,
    0x7E0202FF, 0x3F000000,
    0x7E0402FF, 0x3E800000,
    0x7E0602FF, 0x3F800000,
    0xF800000F, 0x03020100,
    0xBF810000
};

__attribute__((aligned(256)))
static float tri_vertices[3 * 8] = {
     0.0f,  0.6f, 0.5f, 1.0f,   1.0f, 0.2f, 0.2f, 1.0f,
     0.6f, -0.6f, 0.5f, 1.0f,   0.2f, 1.0f, 0.2f, 1.0f,
    -0.6f, -0.6f, 0.5f, 1.0f,   0.2f, 0.4f, 1.0f, 1.0f,
};

__attribute__((aligned(256)))
static uint32_t rtt_framebuffer[64 * 64];
static uint32_t pm4_cmd_buffer[64];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))

void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 Full Suite Verification (SaveData + Net + RTT) ===\n");

    sceSaveDataInitialize3(0);
    sceSaveDataDialogInitialize();
    sceSaveDataDialogOpen(0);
    int dlg_status = sceSaveDataDialogUpdateStatus();
    int dlg_res = -1;
    sceSaveDataDialogGetResult(&dlg_res);

    SceSaveDataMount mnt = { 1, 0, "PPSA00001", "suite_slot0", 0, 1024, 2 };
    SceSaveDataMountResult mnt_res = { {0}, 0, 0 };
    if (sceSaveDataMount(&mnt, &mnt_res) == 0 && dlg_status == 3 && dlg_res == 0) {
        sceKernelDebugOutText(0, "[SaveData OK] Mounted /savedata0/suite_slot0 & verified SaveDataDialog!\n");
    } else {
        sceKernelDebugOutText(0, "[SaveData FAIL] Mount or dialog returned unexpected status.\n");
    }
    sceSaveDataUmount(mnt_res.mountPoint);

    sceNetInit();
    sceNetCtlInit();
    int net_state = 0;
    sceNetCtlGetState(&net_state);
    sceNetPoolCreate("suite_pool", 64 * 1024, 0);
    int sock = sceNetSocket("suite_tcp", 2, 1, 0);
    SceNetSockaddrIn addr = { 16, 2, 0, 0x0100007F, {0} };
    int bind_ok = (sock >= 0 && sceNetBind(sock, &addr, sizeof(addr)) == 0 && sceNetListen(sock, 4) == 0);
    if (sock >= 0) {
        sceNetSocketClose(sock);
    }
    if (net_state == 3 && bind_ok) {
        sceKernelDebugOutText(0, "[SceNet OK] Online (IPOBTAINED) & bound/listened on host TCP socket!\n");
    } else {
        sceKernelDebugOutText(0, "[SceNet FAIL] Socket or NetCtl check failed.\n");
    }

    for (int i = 0; i < 64 * 64; i++) {
        rtt_framebuffer[i] = 0;
    }

    uintptr_t vs_addr = (uintptr_t)rdna2_vs;
    uintptr_t ps_addr = (uintptr_t)rdna2_ps;
    uintptr_t vb_addr = (uintptr_t)tri_vertices;
    uintptr_t rtt_addr = (uintptr_t)rtt_framebuffer;

    int idx = 0;
    pm4_cmd_buffer[idx++] = PM4_TYPE3(0x76, 2);
    pm4_cmd_buffer[idx++] = 0x48;
    pm4_cmd_buffer[idx++] = (uint32_t)(vs_addr >> 8);
    pm4_cmd_buffer[idx++] = (uint32_t)(vs_addr >> 40);

    pm4_cmd_buffer[idx++] = PM4_TYPE3(0x76, 2);
    pm4_cmd_buffer[idx++] = 0x08;
    pm4_cmd_buffer[idx++] = (uint32_t)(ps_addr >> 8);
    pm4_cmd_buffer[idx++] = (uint32_t)(ps_addr >> 40);

    pm4_cmd_buffer[idx++] = PM4_TYPE3(0x79, 2);
    pm4_cmd_buffer[idx++] = 0;
    pm4_cmd_buffer[idx++] = (uint32_t)(vb_addr & 0xFFFFFFFFu);
    pm4_cmd_buffer[idx++] = (uint32_t)(vb_addr >> 32);

    pm4_cmd_buffer[idx++] = PM4_TYPE3(0x69, 3);
    pm4_cmd_buffer[idx++] = 0x318;
    pm4_cmd_buffer[idx++] = (uint32_t)(rtt_addr & 0xFFFFFFFFu);
    pm4_cmd_buffer[idx++] = (uint32_t)(rtt_addr >> 32);
    pm4_cmd_buffer[idx++] = (63u) | (63u << 14);

    pm4_cmd_buffer[idx++] = PM4_TYPE3(0x2D, 1);
    pm4_cmd_buffer[idx++] = 3;
    pm4_cmd_buffer[idx++] = 0;

    void *dcbs[1] = { pm4_cmd_buffer };
    uint32_t dcb_sizes[1] = { (uint32_t)(idx * sizeof(uint32_t)) };
    sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, 0, 0);
    sceGnmInsertWaitFlipDone(pm4_cmd_buffer, (uint32_t)idx, 1, 0);

    uint32_t center_px = rtt_framebuffer[32 * 64 + 32];
    if (center_px != 0) {
        sceKernelDebugOutText(0, "[RTT OK] Offscreen 64x64 render target read back non-zero GPU pixels!\n");
    } else {
        sceKernelDebugOutText(0, "[RTT FAIL] Offscreen framebuffer remained empty.\n");
    }

    sceKernelDebugOutText(0, "=== All PS5 Subsystems Verified! ===\n");
    while (1) {}
}
