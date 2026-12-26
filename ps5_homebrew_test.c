#include <stdint.h>
#include <stddef.h>

// Sony PS5 HLE Imports (resolved via nids.json)
void *malloc(size_t size);
void free(void *ptr);
void *memcpy(void *dst, const void *src, size_t n);
float sinf(float x);
float cosf(float x);

int sceFiosInitialize(void *params);
int sceFiosFHOpenSync(void *attr, int *fhOut, const char *path, const int *openParams);
int64_t sceFiosFHReadSync(void *attr, int fh, void *buf, int64_t length);
int64_t sceFiosFHWriteSync(void *attr, int fh, const void *buf, int64_t length);
int sceFiosFHCloseSync(void *attr, int fh);

int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int scePadInit(void);
int scePadOpen(int userId, int type, int index, const void *param);
int sceAudioOutInit(void);
int sceAudioOutOpen(int userId, int portType, int index, uint32_t len, uint32_t freq, uint32_t param);
int sceAudioOutOutput(int handle, const int16_t *ptr);
int sceKernelUsleep(uint32_t microseconds);
int sceKernelDebugOutText(int channel, const char *text);

typedef struct {
    uint32_t buttons;
    uint8_t lx, ly, rx, ry, l2, r2, pad[2];
    float quat[4], acc[3], gyro[3];
} ScePadData;

int scePadReadState(int handle, ScePadData *data);

typedef struct {
    float spin_speed;
    float mesh_scale;
    float base_freq;
} AppConfig;

typedef struct {
    float x, y, z, w;
    float r, g, b, a;
} Vertex;

__attribute__((aligned(256)))
static const uint32_t rdna2_vertex_shader[] = {
    0x7E000200,
    0xF80008CF, 0x03020100,
    0xBF810000
};

__attribute__((aligned(256)))
static const uint32_t rdna2_pixel_shader[] = {
    0x7E0002FF, 0x3F800000,
    0x7E0202FF, 0x3F800000,
    0x7E0402FF, 0x3F800000,
    0x7E0602FF, 0x3F800000,
    0xF800080F, 0x03020100,
    0xBF810000
};

// Procedurally builds an 8-faced 3D Octahedron (24 vertices) on the guest heap using sinf/cosf
static Vertex *build_heap_octahedron(float s, uint32_t *out_vert_count) {
    const uint32_t vert_count = 24;
    Vertex *vb = (Vertex *)malloc(vert_count * sizeof(Vertex));
    if (!vb) return NULL;

    float ring_x[4], ring_z[4];
    for (int i = 0; i < 4; i++) {
        float angle = (float)i * 1.57079632f; // i * PI/2 via HLE sinf/cosf
        ring_x[i] = cosf(angle) * s;
        ring_z[i] = sinf(angle) * s;
    }

    const float colors[8][3] = {
        {0.10f, 0.65f, 1.00f}, // Top-0: PS Blue
        {0.00f, 0.95f, 0.85f}, // Top-1: Electric Cyan
        {0.55f, 0.30f, 1.00f}, // Top-2: Neon Violet
        {1.00f, 0.25f, 0.45f}, // Top-3: Coral Pink
        {0.15f, 0.85f, 0.45f}, // Bot-0: Emerald
        {1.00f, 0.75f, 0.10f}, // Bot-1: Amber
        {1.00f, 0.40f, 0.15f}, // Bot-2: Sunset Orange
        {0.85f, 0.90f, 1.00f}, // Bot-3: Ice White
    };

    int idx = 0;
    // Top 4 triangular faces (apex at Y = -s)
    for (int i = 0; i < 4; i++) {
        int next = (i + 1) & 3;
        Vertex tri[3] = {
            { 0.0f,         -s,   0.0f,        1.0f, colors[i][0], colors[i][1], colors[i][2], 1.0f },
            { ring_x[i],    0.0f, ring_z[i],   1.0f, colors[i][0], colors[i][1], colors[i][2], 1.0f },
            { ring_x[next], 0.0f, ring_z[next],1.0f, colors[i][0], colors[i][1], colors[i][2], 1.0f },
        };
        memcpy(&vb[idx], tri, sizeof(tri));
        idx += 3;
    }

    // Bottom 4 triangular faces (apex at Y = +s)
    for (int i = 0; i < 4; i++) {
        int next = (i + 1) & 3;
        int c = i + 4;
        Vertex tri[3] = {
            { 0.0f,          s,   0.0f,        1.0f, colors[c][0], colors[c][1], colors[c][2], 1.0f },
            { ring_x[next], 0.0f, ring_z[next],1.0f, colors[c][0], colors[c][1], colors[c][2], 1.0f },
            { ring_x[i],    0.0f, ring_z[i],   1.0f, colors[c][0], colors[c][1], colors[c][2], 1.0f },
        };
        memcpy(&vb[idx], tri, sizeof(tri));
        idx += 3;
    }

    *out_vert_count = vert_count;
    return vb;
}

static AppConfig load_or_create_config(void) {
    AppConfig cfg = { 0.025f, 0.48f, 220.0f };
    sceFiosInitialize(NULL);

    int fh = -1;
    int read_flags = 1; // Read-only
    if (sceFiosFHOpenSync(NULL, &fh, "/app0/config.bin", &read_flags) == 0 && fh >= 0) {
        AppConfig disk_cfg;
        if (sceFiosFHReadSync(NULL, fh, &disk_cfg, sizeof(AppConfig)) == sizeof(AppConfig)) {
            cfg = disk_cfg;
            sceKernelDebugOutText(0, "[FIOS2] Loaded /app0/config.bin from ./game_data/config.bin!\n");
        }
        sceFiosFHCloseSync(NULL, fh);
    } else {
        int write_flags = 1 | 2 | 4; // Read | Write | Create
        if (sceFiosFHOpenSync(NULL, &fh, "/app0/config.bin", &write_flags) == 0 && fh >= 0) {
            sceFiosFHWriteSync(NULL, fh, &cfg, sizeof(AppConfig));
            sceFiosFHCloseSync(NULL, fh);
            sceKernelDebugOutText(0, "[FIOS2] Created default /app0/config.bin on host disk!\n");
        }
    }
    return cfg;
}

static uint32_t pm4_cmd_buffer[64];
static int16_t audio_pcm[800 * 2];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))

void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 Heap + Math + FIOS2 + 3D + Audio Test ===\n");
    scePadInit();
    int pad = scePadOpen(1, 0, 0, 0);

    sceAudioOutInit();
    int audio = sceAudioOutOpen(1, 0, 0, 800, 48000, 1);

    AppConfig cfg = load_or_create_config();

    uint32_t vert_count = 0;
    Vertex *heap_mesh = build_heap_octahedron(cfg.mesh_scale, &vert_count);
    if (!heap_mesh) {
        sceKernelDebugOutText(0, "[ERROR] malloc failed for guest 3D mesh!\n");
        return;
    }
    sceKernelDebugOutText(0, "[LibcInternal] Allocated 3D Octahedron in 512MB guest heap!\n");

    uintptr_t vs_addr = (uintptr_t)rdna2_vertex_shader;
    uintptr_t ps_addr = (uintptr_t)rdna2_pixel_shader;
    uintptr_t vb_addr = (uintptr_t)heap_mesh;

    float rot_y = 0.3f;
    float rot_x = 0.25f;
    float phase_l = 0.0f;
    float phase_r = 0.0f;
    int auto_spin = 1;
    uint32_t prev_buttons = 0;

    while (1) {
        ScePadData p = {0};
        scePadReadState(pad, &p);

        // Cross / Enter (0x4000) toggles auto-spin; Circle / Esc (0x2000) resets rotation
        if ((p.buttons & 0x4000) && !(prev_buttons & 0x4000)) {
            auto_spin = !auto_spin;
        }
        if (p.buttons & 0x2000) {
            rot_x = 0.0f;
            rot_y = 0.0f;
        }
        prev_buttons = p.buttons;

        if (auto_spin) rot_y += cfg.spin_speed;
        if (p.buttons & 0x80) rot_y -= 0.08f; // Left / A
        if (p.buttons & 0x20) rot_y += 0.08f; // Right / D
        if (p.buttons & 0x10) rot_x -= 0.06f; // Up / W
        if (p.buttons & 0x40) rot_x += 0.06f; // Down / S

        // Synthesize 48kHz stereo audio modulated by rotation angle using HLE sinf()
        float freq_mod = cfg.base_freq + sinf(rot_y) * 45.0f;
        for (int i = 0; i < 800; i++) {
            phase_l += 6.2831853f * freq_mod / 48000.0f;
            phase_r += 6.2831853f * (freq_mod * 1.5f) / 48000.0f;
            if (phase_l > 6.2831853f) phase_l -= 6.2831853f;
            if (phase_r > 6.2831853f) phase_r -= 6.2831853f;
            audio_pcm[i * 2]     = (int16_t)(sinf(phase_l) * 3500.0f);
            audio_pcm[i * 2 + 1] = (int16_t)(sinf(phase_r) * 3500.0f);
        }
        sceAudioOutOutput(audio, audio_pcm);

        // Compute 4x4 MVP rotation matrix using HLE cosf() & sinf()
        float cy = cosf(rot_y), sy = sinf(rot_y);
        float cx = cosf(rot_x), sx = sinf(rot_x);
        float aspect = 720.0f / 1280.0f;

        union { float f; uint32_t u; } mvp[16];
        mvp[0].f  = cy * aspect;   mvp[1].f  = sx * sy;   mvp[2].f  = -cx * sy * 0.4f;  mvp[3].f  = 0.0f;
        mvp[4].f  = 0.0f;          mvp[5].f  = cx;        mvp[6].f  = sx * 0.4f;        mvp[7].f  = 0.0f;
        mvp[8].f  = sy * aspect;   mvp[9].f  = -sx * cy;  mvp[10].f = cx * cy * 0.4f;   mvp[11].f = 0.0f;
        mvp[12].f = 0.0f;          mvp[13].f = 0.0f;      mvp[14].f = 0.5f;             mvp[15].f = 1.0f;

        pm4_cmd_buffer[0] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[1] = 0x08;
        pm4_cmd_buffer[2] = (uint32_t)(ps_addr >> 8);
        pm4_cmd_buffer[3] = (uint32_t)(ps_addr >> 40);

        pm4_cmd_buffer[4] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[5] = 0x48;
        pm4_cmd_buffer[6] = (uint32_t)(vs_addr >> 8);
        pm4_cmd_buffer[7] = (uint32_t)(vs_addr >> 40);

        pm4_cmd_buffer[8]  = PM4_TYPE3(0x79, 2);
        pm4_cmd_buffer[9]  = 0;
        pm4_cmd_buffer[10] = (uint32_t)(vb_addr & 0xFFFFFFFFu);
        pm4_cmd_buffer[11] = (uint32_t)(vb_addr >> 32);

        pm4_cmd_buffer[12] = PM4_TYPE3(0x37, 18);
        pm4_cmd_buffer[13] = 0;
        pm4_cmd_buffer[14] = 0;
        pm4_cmd_buffer[15] = 0;
        for (int i = 0; i < 16; i++) {
            pm4_cmd_buffer[16 + i] = mvp[i].u;
        }

        pm4_cmd_buffer[32] = PM4_TYPE3(0x2D, 1);
        pm4_cmd_buffer[33] = vert_count;
        pm4_cmd_buffer[34] = 0;

        void *dcbs[1] = { pm4_cmd_buffer };
        uint32_t dcb_sizes[1] = { 35 * sizeof(uint32_t) };

        sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, 0, 0);
        sceKernelUsleep(16000);
    }

    free(heap_mesh);
}
