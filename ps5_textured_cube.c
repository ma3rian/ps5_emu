#include <stdint.h>
#include <stddef.h>

void *malloc(size_t size);
void *memcpy(void *dst, const void *src, size_t n);
float sinf(float x);
float cosf(float x);

int sceGnmSubmitCommandBuffers(uint32_t count, void *dcbGpuAddrs[], uint32_t *dcbSizesInBytes, void *ccbGpuAddrs[], uint32_t *ccbSizesInBytes);
int scePadInit(void);
int scePadOpen(int userId, int type, int index, const void *param);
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

// RDNA 2 Vertex Shader (passes position + color + UV from location 0.xy)
__attribute__((aligned(256)))
static const uint32_t rdna2_tex_vs[] = {
    0x7E000200,
    0xF80008CF, 0x03020100,
    0xBF810000
};

// RDNA 2 Fragment Shader using MIMG IMAGE_SAMPLE (opcode 0x3C << 26)
__attribute__((aligned(256)))
static const uint32_t rdna2_tex_ps[] = {
    0xF0000000, 0x00000000, // IMAGE_SAMPLE v[0:3], v[0:1], s[0:7], s[0:3]
    0xF800080F, 0x03020100, // EXP mrt0, v0, v1, v2, v3
    0xBF810000              // S_ENDPGM
};

__attribute__((aligned(256)))
static uint32_t g_texture_64x64[64 * 64];
static uint32_t pm4_cmd_buffer[64];

#define PM4_TYPE3(opcode, count) ((3u << 30) | (((count) & 0x3FFFu) << 16) | (((opcode) & 0xFFu) << 8))

static void build_checker_texture(void) {
    for (int y = 0; y < 64; y++) {
        for (int x = 0; x < 64; x++) {
            int checker = ((x >> 3) ^ (y >> 3)) & 1;
            int border = (x < 2 || x >= 62 || y < 2 || y >= 62);
            if (border) {
                g_texture_64x64[y * 64 + x] = 0xFFFFFFFFu; // Crisp white border
            } else if (checker) {
                g_texture_64x64[y * 64 + x] = 0xFFFF8818u; // PlayStation Royal Blue (ABGR)
            } else {
                g_texture_64x64[y * 64 + x] = 0xFFE8D820u; // Bright Cyan (ABGR)
            }
        }
    }
}
static Vertex *build_cube_mesh(uint32_t *out_count) {
    const uint32_t count = 36;
    Vertex *vb = (Vertex *)malloc(count * sizeof(Vertex));
    const float s = 0.42f;
    const Vertex tris[36] = {
        // Front face (+Z)
        {-s, -s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},
        { s, -s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},
        { s,  s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},
        {-s, -s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},
        { s,  s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},
        {-s,  s,  s, 1.0f,  1.0f, 1.0f, 1.0f, 1.0f},

        // Back face (-Z)
        { s, -s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},
        {-s, -s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},
        {-s,  s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},
        { s, -s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},
        {-s,  s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},
        { s,  s, -s, 1.0f,  0.85f, 0.90f, 1.0f, 1.0f},

        // Left face (-X)
        {-s, -s, -s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},
        {-s, -s,  s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},
        {-s,  s,  s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},
        {-s, -s, -s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},
        {-s,  s,  s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},
        {-s,  s, -s, 1.0f,  0.95f, 0.85f, 1.0f, 1.0f},

        // Right face (+X)
        { s, -s,  s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},
        { s, -s, -s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},
        { s,  s, -s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},
        { s, -s,  s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},
        { s,  s, -s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},
        { s,  s,  s, 1.0f,  0.85f, 1.0f, 0.90f, 1.0f},

        // Top face (-Y)
        {-s, -s, -s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},
        { s, -s, -s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},
        { s, -s,  s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},
        {-s, -s, -s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},
        { s, -s,  s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},
        {-s, -s,  s, 1.0f,  1.0f, 0.95f, 0.85f, 1.0f},

        // Bottom face (+Y)
        {-s,  s,  s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
        { s,  s,  s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
        { s,  s, -s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
        {-s,  s,  s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
        { s,  s, -s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
        {-s,  s, -s, 1.0f,  0.80f, 0.85f, 0.95f, 1.0f},
    };
    memcpy(vb, tris, sizeof(tris));
    *out_count = count;
    return vb;
}

void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 Textured 3D Cube (RDNA2 IMAGE_SAMPLE -> Vulkan 1.4) ===\n");
    build_checker_texture();

    uint32_t vert_count = 0;
    Vertex *cube = build_cube_mesh(&vert_count);

    scePadInit();
    int pad = scePadOpen(1, 0, 0, 0);

    uintptr_t vs_addr = (uintptr_t)rdna2_tex_vs;
    uintptr_t ps_addr = (uintptr_t)rdna2_tex_ps;
    uintptr_t vb_addr = (uintptr_t)cube;
    uintptr_t tex_addr = (uintptr_t)g_texture_64x64;

    float rot_x = 0.45f;
    float rot_y = 0.65f;

    while (1) {
        ScePadData p = {0};
        scePadReadState(pad, &p);

        rot_y += 0.018f;
        if (p.buttons & 0x80) rot_y -= 0.08f;
        if (p.buttons & 0x20) rot_y += 0.08f;
        if (p.buttons & 0x10) rot_x -= 0.06f;
        if (p.buttons & 0x40) rot_x += 0.06f;

        float cy = cosf(rot_y), sy = sinf(rot_y);
        float cx = cosf(rot_x), sx = sinf(rot_x);
        float aspect = 720.0f / 1280.0f;

        union { float f; uint32_t u; } mvp[16];
        mvp[0].f  = cy * aspect;   mvp[1].f  = sx * sy;   mvp[2].f  = -cx * sy * 0.4f;  mvp[3].f  = 0.0f;
        mvp[4].f  = 0.0f;          mvp[5].f  = cx;        mvp[6].f  = sx * 0.4f;        mvp[7].f  = 0.0f;
        mvp[8].f  = sy * aspect;   mvp[9].f  = -sx * cy;  mvp[10].f = cx * cy * 0.4f;   mvp[11].f = 0.0f;
        mvp[12].f = 0.0f;          mvp[13].f = 0.0f;      mvp[14].f = 0.5f;             mvp[15].f = 1.0f;

        // Bind Pixel Shader (reg 0x08)
        pm4_cmd_buffer[0] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[1] = 0x08;
        pm4_cmd_buffer[2] = (uint32_t)(ps_addr >> 8);
        pm4_cmd_buffer[3] = (uint32_t)(ps_addr >> 40);

        // Bind Vertex Shader (reg 0x48)
        pm4_cmd_buffer[4] = PM4_TYPE3(0x76, 2);
        pm4_cmd_buffer[5] = 0x48;
        pm4_cmd_buffer[6] = (uint32_t)(vs_addr >> 8);
        pm4_cmd_buffer[7] = (uint32_t)(vs_addr >> 40);

        // Bind 64x64 RGBA8 Texture Resource Descriptor (reg 0x0C)
        pm4_cmd_buffer[8]  = PM4_TYPE3(0x76, 3);
        pm4_cmd_buffer[9]  = 0x0C;
        pm4_cmd_buffer[10] = (uint32_t)(tex_addr >> 8);
        pm4_cmd_buffer[11] = (uint32_t)((tex_addr >> 40) & 0xFFFFu);
        pm4_cmd_buffer[12] = (63u) | (63u << 14);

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

        // Issue 36-vertex Draw Call (IT_DRAW_INDEX_AUTO = 0x2D)
        pm4_cmd_buffer[37] = PM4_TYPE3(0x2D, 1);
        pm4_cmd_buffer[38] = vert_count;
        pm4_cmd_buffer[39] = 0;

        void *dcbs[1] = { pm4_cmd_buffer };
        uint32_t dcb_sizes[1] = { 40 * sizeof(uint32_t) };

        sceGnmSubmitCommandBuffers(1, dcbs, dcb_sizes, 0, 0);
        sceKernelUsleep(16000);
    }
}
