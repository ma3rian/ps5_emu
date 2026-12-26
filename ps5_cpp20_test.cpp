#include <cstdint>
#include <cstddef>

extern "C" {
    void *memcpy(void *dst, const void *src, size_t n);
    float sinf(float x);
    float cosf(float x);

    int scePthreadCreate(uintptr_t *thread, const void *attr, void *(*entry)(void *), void *arg);
    int scePthreadMutexInit(void *mutex, const void *attr);
    int scePthreadMutexLock(void *mutex);
    int scePthreadMutexUnlock(void *mutex);
    int scePthreadCondInit(void *cond, const void *attr);
    int scePthreadCondWait(void *cond, void *mutex);
    int scePthreadCondSignal(void *cond);

    int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
    int sceKernelUsleep(uint32_t microseconds);
    int sceKernelDebugOutText(int channel, const char *text);
}

struct Vertex {
    float x, y, z, w;
    float r, g, b, a;
};

class SceneNode {
public:
    virtual ~SceneNode() = default;
    virtual void update(float dt) = 0;
    virtual float angle() const = 0;
};

class RotatingDiamond final : public SceneNode {
public:
    explicit RotatingDiamond(float speed) : speed_(speed), angle_(0.0f) {}
    void update(float dt) override { angle_ += speed_ * dt; }
    float angle() const override { return angle_; }
private:
    float speed_;
    float angle_;
};

static SceneNode &get_global_diamond() {
    // Exercises __cxa_guard_acquire / __cxa_guard_release + operator new
    static RotatingDiamond *instance = new RotatingDiamond(1.4f);
    return *instance;
}

__attribute__((aligned(256)))
static const uint32_t rdna2_cpp_vs[] = {
    0x7E000200,
    0xF80008CF, 0x03020100,
    0xBF810000
};

__attribute__((aligned(256)))
static const uint32_t rdna2_cpp_ps[] = {
    0x7E0002FF, 0x3F800000,
    0x7E0202FF, 0x3F800000,
    0x7E0402FF, 0x3F800000,
    0x7E0602FF, 0x3F800000,
    0xF800080F, 0x03020100,
    0xBF810000
};

static uint64_t g_mtx[8];
static uint64_t g_cv[8];
static bool g_ready = false;
static uint32_t pm4_cmd_buffer[64];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))
static void *condvar_worker(void *) {
    scePthreadMutexLock(g_mtx);
    g_ready = true;
    scePthreadCondSignal(g_cv);
    scePthreadMutexUnlock(g_mtx);
    return nullptr;
}

static Vertex *build_diamond_mesh(uint32_t *out_count) {
    const uint32_t count = 24;
    Vertex *vb = new Vertex[count];
    const float w = 0.45f;
    const float h = 0.62f;
    const Vertex tris[24] = {
        // Top 4 faces (Emerald & Mint)
        { 0.0f, -h,  0.0f, 1.0f,  0.15f, 0.95f, 0.60f, 1.0f },
        {-w,     0.0f, w,  1.0f,  0.05f, 0.70f, 0.45f, 1.0f },
        { w,     0.0f, w,  1.0f,  0.25f, 1.00f, 0.75f, 1.0f },

        { 0.0f, -h,  0.0f, 1.0f,  0.15f, 0.95f, 0.60f, 1.0f },
        { w,     0.0f, w,  1.0f,  0.25f, 1.00f, 0.75f, 1.0f },
        { w,     0.0f,-w,  1.0f,  0.05f, 0.65f, 0.50f, 1.0f },

        { 0.0f, -h,  0.0f, 1.0f,  0.15f, 0.95f, 0.60f, 1.0f },
        { w,     0.0f,-w,  1.0f,  0.05f, 0.65f, 0.50f, 1.0f },
        {-w,     0.0f,-w,  1.0f,  0.20f, 0.90f, 0.70f, 1.0f },

        { 0.0f, -h,  0.0f, 1.0f,  0.15f, 0.95f, 0.60f, 1.0f },
        {-w,     0.0f,-w,  1.0f,  0.20f, 0.90f, 0.70f, 1.0f },
        {-w,     0.0f, w,  1.0f,  0.05f, 0.70f, 0.45f, 1.0f },

        // Bottom 4 faces (Violet & Sapphire)
        { 0.0f,  h,  0.0f, 1.0f,  0.45f, 0.35f, 1.00f, 1.0f },
        { w,     0.0f, w,  1.0f,  0.25f, 0.55f, 1.00f, 1.0f },
        {-w,     0.0f, w,  1.0f,  0.65f, 0.30f, 0.95f, 1.0f },

        { 0.0f,  h,  0.0f, 1.0f,  0.45f, 0.35f, 1.00f, 1.0f },
        { w,     0.0f,-w,  1.0f,  0.20f, 0.50f, 0.95f, 1.0f },
        { w,     0.0f, w,  1.0f,  0.25f, 0.55f, 1.00f, 1.0f },

        { 0.0f,  h,  0.0f, 1.0f,  0.45f, 0.35f, 1.00f, 1.0f },
        {-w,     0.0f,-w,  1.0f,  0.60f, 0.25f, 0.90f, 1.0f },
        { w,     0.0f,-w,  1.0f,  0.20f, 0.50f, 0.95f, 1.0f },

        { 0.0f,  h,  0.0f, 1.0f,  0.45f, 0.35f, 1.00f, 1.0f },
        {-w,     0.0f, w,  1.0f,  0.65f, 0.30f, 0.95f, 1.0f },
        {-w,     0.0f,-w,  1.0f,  0.60f, 0.25f, 0.90f, 1.0f },
    };
    memcpy(vb, tris, sizeof(tris));
    *out_count = count;
    return vb;
}

extern "C" void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 C++20 Runtime Test (new/delete + RTTI + Condvar) ===\n");

    scePthreadMutexInit(g_mtx, nullptr);
    scePthreadCondInit(g_cv, nullptr);

    uintptr_t tid = 0;
    scePthreadCreate(&tid, nullptr, condvar_worker, nullptr);

    scePthreadMutexLock(g_mtx);
    while (!g_ready) {
        scePthreadCondWait(g_cv, g_mtx);
    }
    scePthreadMutexUnlock(g_mtx);
    sceKernelDebugOutText(0, "[C++20] Condition variable signal received cleanly!\n");

    SceneNode &node = get_global_diamond();
    if (dynamic_cast<RotatingDiamond *>(&node) != nullptr) {
        sceKernelDebugOutText(0, "[C++20] RTTI dynamic_cast<RotatingDiamond*> verified!\n");
    }

    uint32_t vert_count = 0;
    Vertex *mesh = build_diamond_mesh(&vert_count);

    uintptr_t vs_addr = reinterpret_cast<uintptr_t>(rdna2_cpp_vs);
    uintptr_t ps_addr = reinterpret_cast<uintptr_t>(rdna2_cpp_ps);
    uintptr_t vb_addr = reinterpret_cast<uintptr_t>(mesh);

    while (true) {
        node.update(0.016f);
        float ry = node.angle();
        float rx = 0.35f;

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
        pm4_cmd_buffer[2] = static_cast<uint32_t>(ps_addr >> 8);
        pm4_cmd_buffer[3] = static_cast<uint32_t>(ps_addr >> 40);

        pm4_cmd_buffer[4] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[5] = 0x48;
        pm4_cmd_buffer[6] = static_cast<uint32_t>(vs_addr >> 8);
        pm4_cmd_buffer[7] = static_cast<uint32_t>(vs_addr >> 40);

        pm4_cmd_buffer[8]  = PM4_TYPE3(0x79, 2);
        pm4_cmd_buffer[9]  = 0;
        pm4_cmd_buffer[10] = static_cast<uint32_t>(vb_addr & 0xFFFFFFFFu);
        pm4_cmd_buffer[11] = static_cast<uint32_t>(vb_addr >> 32);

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

        sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, nullptr, nullptr);
        sceKernelUsleep(16000);
    }
}
