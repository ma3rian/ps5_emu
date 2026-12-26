#include <stdint.h>
#include <stddef.h>

void *malloc(size_t size);
void *memcpy(void *dst, const void *src, size_t n);
float sinf(float x);
float cosf(float x);

int sceKernelCreateEventFlag(int *ef, const char *name, uint32_t attr, uint64_t initPattern, void *param);
int sceKernelSetEventFlag(int ef, uint64_t bitPattern);
int sceKernelWaitEventFlag(int ef, uint64_t bitPattern, uint32_t waitMode, uint64_t *resultPat, uint32_t *timeout);
int sceKernelCreateSema(int *sema, const char *name, uint32_t attr, int initCount, int maxCount, void *param);
int sceKernelSignalSema(int sema, int signalCount);
int sceKernelWaitSema(int sema, int needCount, uint32_t *timeout);
int scePthreadCreate(uintptr_t *thread, const void *attr, void *(*entry)(void *), void *arg);
int scePthreadMutexInit(void *mutex, const void *attr);
int scePthreadMutexLock(void *mutex);
int scePthreadMutexUnlock(void *mutex);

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

static int g_event_flag = -1;
static int g_audio_sema = -1;
static uint64_t g_state_mutex[8];
static volatile float g_rot_x = 0.35f;
static volatile float g_rot_y = 0.45f;
static int16_t g_audio_pcm[800 * 2];
static uint32_t pm4_cmd_buffer[64];

// Per-thread isolated TLS variable tested across main + worker threads
static __thread uint32_t tls_thread_tag = 0;

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))
static void *audio_worker_thread(void *arg) {
    (void)arg;
    tls_thread_tag = 0xA0D10002u;
    sceKernelDebugOutText(0, "[Worker Thread] Audio worker active with isolated guest PT_TLS!\n");

    sceAudioOutInit();
    int audio = sceAudioOutOpen(1, 0, 0, 800, 48000, 1);

    float phase_l = 0.0f;
    float phase_r = 0.0f;

    while (1) {
        // Wait for render thread semaphore signal each frame
        sceKernelWaitSema(g_audio_sema, 1, NULL);

        scePthreadMutexLock(g_state_mutex);
        float ry = g_rot_y;
        scePthreadMutexUnlock(g_state_mutex);

        float freq = 240.0f + sinf(ry) * 50.0f;
        for (int i = 0; i < 800; i++) {
            phase_l += 6.2831853f * freq / 48000.0f;
            phase_r += 6.2831853f * (freq * 1.25f) / 48000.0f;
            if (phase_l > 6.2831853f) phase_l -= 6.2831853f;
            if (phase_r > 6.2831853f) phase_r -= 6.2831853f;
            g_audio_pcm[i * 2]     = (int16_t)(sinf(phase_l) * 3200.0f);
            g_audio_pcm[i * 2 + 1] = (int16_t)(sinf(phase_r) * 3200.0f);
        }
        sceAudioOutOutput(audio, g_audio_pcm);
    }
    return NULL;
}

static Vertex *build_pyramid_mesh(uint32_t *out_count) {
    const uint32_t count = 18;
    Vertex *vb = (Vertex *)malloc(count * sizeof(Vertex));
    const float s = 0.48f;
    const Vertex tris[18] = {
        // 4 side faces (Gold, Cyan, Magenta, Emerald)
        { 0.0f, -s,  0.0f, 1.0f,  1.0f, 0.80f, 0.15f, 1.0f },
        {-s,     s,  s,    1.0f,  1.0f, 0.80f, 0.15f, 1.0f },
        { s,     s,  s,    1.0f,  1.0f, 0.80f, 0.15f, 1.0f },

        { 0.0f, -s,  0.0f, 1.0f,  0.10f, 0.85f, 1.00f, 1.0f },
        { s,     s,  s,    1.0f,  0.10f, 0.85f, 1.00f, 1.0f },
        { s,     s, -s,    1.0f,  0.10f, 0.85f, 1.00f, 1.0f },

        { 0.0f, -s,  0.0f, 1.0f,  0.90f, 0.25f, 0.75f, 1.0f },
        { s,     s, -s,    1.0f,  0.90f, 0.25f, 0.75f, 1.0f },
        {-s,     s, -s,    1.0f,  0.90f, 0.25f, 0.75f, 1.0f },

        { 0.0f, -s,  0.0f, 1.0f,  0.20f, 0.90f, 0.50f, 1.0f },
        {-s,     s, -s,    1.0f,  0.20f, 0.90f, 0.50f, 1.0f },
        {-s,     s,  s,    1.0f,  0.20f, 0.90f, 0.50f, 1.0f },

        // Base square (2 triangles, Royal Blue)
        {-s,  s, -s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },
        { s,  s, -s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },
        { s,  s,  s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },

        {-s,  s, -s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },
        { s,  s,  s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },
        {-s,  s,  s, 1.0f,  0.15f, 0.45f, 1.00f, 1.0f },
    };
    memcpy(vb, tris, sizeof(tris));
    *out_count = count;
    return vb;
}

void _start(void) {
    tls_thread_tag = 0x11110001u;
    sceKernelDebugOutText(0, "=== Multi-Threaded PS5 Test (Pthread + EventFlag + Sema + TLS) ===\n");

    scePthreadMutexInit(g_state_mutex, NULL);
    sceKernelCreateEventFlag(&g_event_flag, "MeshReadyEF", 0, 0, NULL);
    sceKernelCreateSema(&g_audio_sema, "AudioFrameSema", 0, 0, 4, NULL);

    uintptr_t worker_tid = 0;
    scePthreadCreate(&worker_tid, NULL, audio_worker_thread, NULL);

    uint32_t vert_count = 0;
    Vertex *mesh = build_pyramid_mesh(&vert_count);
    sceKernelSetEventFlag(g_event_flag, 0x1);

    uint64_t ef_res = 0;
    sceKernelWaitEventFlag(g_event_flag, 0x1, 0, &ef_res, NULL);

    if (tls_thread_tag == 0x11110001u) {
        sceKernelDebugOutText(0, "[TLS Verify] Main thread TLS isolated from worker thread!\n");
    }

    scePadInit();
    int pad = scePadOpen(1, 0, 0, 0);

    uintptr_t vs_addr = (uintptr_t)rdna2_vertex_shader;
    uintptr_t ps_addr = (uintptr_t)rdna2_pixel_shader;
    uintptr_t vb_addr = (uintptr_t)mesh;

    while (1) {
        ScePadData p = {0};
        scePadReadState(pad, &p);

        scePthreadMutexLock(g_state_mutex);
        g_rot_y += 0.022f;
        if (p.buttons & 0x80) g_rot_y -= 0.08f;
        if (p.buttons & 0x20) g_rot_y += 0.08f;
        if (p.buttons & 0x10) g_rot_x -= 0.06f;
        if (p.buttons & 0x40) g_rot_x += 0.06f;
        float ry = g_rot_y;
        float rx = g_rot_x;
        scePthreadMutexUnlock(g_state_mutex);

        // Signal worker thread via Semaphore to synthesize next 48kHz audio frame
        sceKernelSignalSema(g_audio_sema, 1);

        float cy = cosf(ry), sy = sinf(ry);
        float cx = cosf(rx), sx = sinf(rx);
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
}
