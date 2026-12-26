#include <stdint.h>
#include <stddef.h>

float sinf(float x);
float cosf(float x);

int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int scePadInit(void);
int scePadOpen(int userId, int type, int index, const void *param);
int scePadSetLightBar(int handle, const void *param);
int scePadSetVibration(int handle, const void *param);
int sceAudioOutInit(void);
int sceAudioOutOpen(int userId, int type, int index, uint32_t len, uint32_t freq, uint32_t param);
int sceAudioOutOutput(int handle, const void *ptr);
int sceFiosInitialize(const void *params);
int sceFiosFHOpenSync(const void *attr, int *fh, const char *path, const void *openParams);
int64_t sceFiosFHWriteSync(const void *attr, int fh, const void *buf, int64_t length);
int sceFiosFHCloseSync(const void *attr, int fh);
int sceKernelUsleep(uint32_t microseconds);
int sceKernelDebugOutText(int channel, const char *text);

typedef struct {
    float x, y, z, w;
    float r, g, b, a;
} Vertex;

typedef struct {
    uint8_t r, g, b, pad;
} LightBarParam;

typedef struct {
    uint8_t large_motor, small_motor;
} VibParam;

// RDNA 2 Vertex Shader (passes vertex position & color)
__attribute__((aligned(256)))
static const uint32_t rdna2_vs[] = {
    0x7E000200,
    0xF80008CF, 0x03020100,
    0xBF810000
};

// RDNA 2 Fragment Shader (outputs semi-transparent alpha = 0.72)
__attribute__((aligned(256)))
static const uint32_t rdna2_ps[] = {
    0x7E0002FF, 0x3F800000, // v0 = 1.0
    0x7E0202FF, 0x3F800000, // v1 = 1.0
    0x7E0402FF, 0x3F800000, // v2 = 1.0
    0x7E0602FF, 0x3F3851EC, // v3 = 0.72f (alpha)
    0xF800080F, 0x03020100, // EXP mrt0, v0, v1, v2, v3
    0xBF810000              // S_ENDPGM
};

// 8 unique vertices for an indexed 3D cube (rendered via IT_DRAW_INDEX_2)
static const Vertex g_cube_verts[8] = {
    {-0.42f, -0.42f, -0.42f, 1.0f,  0.15f, 0.65f, 1.00f, 1.0f},
    { 0.42f, -0.42f, -0.42f, 1.0f,  0.20f, 0.95f, 0.75f, 1.0f},
    { 0.42f,  0.42f, -0.42f, 1.0f,  0.65f, 0.35f, 1.00f, 1.0f},
    {-0.42f,  0.42f, -0.42f, 1.0f,  0.10f, 0.85f, 0.95f, 1.0f},
    {-0.42f, -0.42f,  0.42f, 1.0f,  0.25f, 0.90f, 1.00f, 1.0f},
    { 0.42f, -0.42f,  0.42f, 1.0f,  0.30f, 1.00f, 0.60f, 1.0f},
    { 0.42f,  0.42f,  0.42f, 1.0f,  0.85f, 0.40f, 1.00f, 1.0f},
    {-0.42f,  0.42f,  0.42f, 1.0f,  0.15f, 0.55f, 1.00f, 1.0f},
};

// 36 uint16 indices (12 triangles)
static const uint16_t g_cube_indices[36] = {
    0, 1, 2,  0, 2, 3,
    4, 6, 5,  4, 7, 6,
    0, 3, 7,  0, 7, 4,
    1, 5, 6,  1, 6, 2,
    3, 2, 6,  3, 6, 7,
    0, 4, 5,  0, 5, 1,
};

static int16_t g_audio_buf_a[800 * 2];
static int16_t g_audio_buf_b[800 * 2];
static uint32_t pm4_cmd_buffer[64];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))
void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 Full Showcase (Indexed 3D + Alpha Blend + 2-Port Audio + Save I/O + DualSense LED) ===\n");

    // 1. Trigger /savedata0/ save indicator on the HUD
    sceFiosInitialize(0);
    int fh = -1;
    uint32_t open_flags = 0x3;
    if (sceFiosFHOpenSync(0, &fh, "/savedata0/showcase_save.bin", &open_flags) == 0) {
        const char msg[] = "PS5_EMU_SHOWCASE_OK";
        sceFiosFHWriteSync(0, fh, msg, sizeof(msg));
        sceFiosFHCloseSync(0, fh);
    }

    // 2. Open 2 simultaneous 48kHz stereo audio ports (440 Hz + 659.25 Hz fifth chord)
    sceAudioOutInit();
    int port_a = sceAudioOutOpen(1, 0, 0, 800, 48000, 0);
    int port_b = sceAudioOutOpen(1, 0, 1, 800, 48000, 0);

    // 3. Open DualSense pad & set initial LED lightbar + brief pulse
    scePadInit();
    int pad = scePadOpen(1, 0, 0, 0);
    VibParam vib = { 90, 120 };
    scePadSetVibration(pad, &vib);

    uintptr_t vs_addr = (uintptr_t)rdna2_vs;
    uintptr_t ps_addr = (uintptr_t)rdna2_ps;
    uintptr_t vb_addr = (uintptr_t)g_cube_verts;
    uintptr_t ib_addr = (uintptr_t)g_cube_indices;

    float rot = 0.0f;
    float phase_a = 0.0f;
    float phase_b = 0.0f;
    uint32_t frame = 0;

    while (1) {
        // Mix 800 stereo samples per port (two harmonics)
        for (int i = 0; i < 800; i++) {
            int16_t sa = (int16_t)(sinf(phase_a) * 2400.0f);
            int16_t sb = (int16_t)(sinf(phase_b) * 1800.0f);
            g_audio_buf_a[i * 2] = sa;
            g_audio_buf_a[i * 2 + 1] = sa;
            g_audio_buf_b[i * 2] = sb;
            g_audio_buf_b[i * 2 + 1] = sb;
            phase_a += (2.0f * 3.14159265f * 440.0f) / 48000.0f;
            phase_b += (2.0f * 3.14159265f * 659.25f) / 48000.0f;
        }
        if (frame < 90) {
            sceAudioOutOutput(port_a, g_audio_buf_a);
            sceAudioOutOutput(port_b, g_audio_buf_b);
        }

        // Cycle DualSense lightbar color smoothly
        LightBarParam led = {
            (uint8_t)((sinf(rot) * 0.5f + 0.5f) * 255.0f),
            (uint8_t)((cosf(rot) * 0.5f + 0.5f) * 255.0f),
            255,
            0
        };
        scePadSetLightBar(pad, &led);

        rot += 0.022f;
        frame++;

        float cy = cosf(rot), sy = sinf(rot);
        float cx = cosf(0.45f), sx = sinf(0.45f);
        float aspect = 720.0f / 1280.0f;

        union { float f; uint32_t u; } mvp[16];
        mvp[0].f  = cy * aspect;   mvp[1].f  = sx * sy;   mvp[2].f  = -cx * sy * 0.4f;  mvp[3].f  = 0.0f;
        mvp[4].f  = 0.0f;          mvp[5].f  = cx;        mvp[6].f  = sx * 0.4f;        mvp[7].f  = 0.0f;
        mvp[8].f  = sy * aspect;   mvp[9].f  = -sx * cy;  mvp[10].f = cx * cy * 0.4f;   mvp[11].f = 0.0f;
        mvp[12].f = 0.0f;          mvp[13].f = 0.0f;      mvp[14].f = 0.5f;             mvp[15].f = 1.0f;

        // Enable Alpha Blending (IT_SET_CONTEXT_REG 0x69 -> CB_BLEND0_CONTROL 0x1E0 = 1)
        pm4_cmd_buffer[0] = PM4_TYPE3(0x69, 1);
        pm4_cmd_buffer[1] = 0x1E0;
        pm4_cmd_buffer[2] = 1;

        // Set Index Type = uint16 (IT_INDEX_TYPE 0x2A = 0)
        pm4_cmd_buffer[3] = PM4_TYPE3(0x2A, 0);
        pm4_cmd_buffer[4] = 0;

        // Bind Pixel Shader (reg 0x08)
        pm4_cmd_buffer[5] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[6] = 0x08;
        pm4_cmd_buffer[7] = (uint32_t)(ps_addr >> 8);
        pm4_cmd_buffer[8] = (uint32_t)(ps_addr >> 40);

        // Bind Vertex Shader (reg 0x48)
        pm4_cmd_buffer[9]  = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[10] = 0x48;
        pm4_cmd_buffer[11] = (uint32_t)(vs_addr >> 8);
        pm4_cmd_buffer[12] = (uint32_t)(vs_addr >> 40);

        // Bind Vertex Buffer Base (IT_SET_BASE = 0x79)
        pm4_cmd_buffer[13] = PM4_TYPE3(0x79, 2);
        pm4_cmd_buffer[14] = 0;
        pm4_cmd_buffer[15] = (uint32_t)(vb_addr & 0xFFFFFFFFu);
        pm4_cmd_buffer[16] = (uint32_t)(vb_addr >> 32);

        // Write MVP Matrix (IT_WRITE_DATA = 0x37)
        pm4_cmd_buffer[17] = PM4_TYPE3(0x37, 18);
        pm4_cmd_buffer[18] = 0;
        pm4_cmd_buffer[19] = 0;
        pm4_cmd_buffer[20] = 0;
        for (int i = 0; i < 16; i++) {
            pm4_cmd_buffer[21 + i] = mvp[i].u;
        }

        // Issue Indexed 36-index Draw Call (IT_DRAW_INDEX_2 = 0x27)
        pm4_cmd_buffer[37] = PM4_TYPE3(0x27, 4);
        pm4_cmd_buffer[38] = 36;
        pm4_cmd_buffer[39] = (uint32_t)(ib_addr & 0xFFFFFFFFu);
        pm4_cmd_buffer[40] = (uint32_t)(ib_addr >> 32);
        pm4_cmd_buffer[41] = 36;
        pm4_cmd_buffer[42] = 0;

        void *dcbs[1] = { pm4_cmd_buffer };
        uint32_t dcb_sizes[1] = { 43 * sizeof(uint32_t) };

        sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, 0, 0);
        sceKernelUsleep(16000);
    }
}
