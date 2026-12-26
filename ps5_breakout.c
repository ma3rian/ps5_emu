#include <stdint.h>
#include <stddef.h>

int sceKernelDebugOutText(int channel, const char *text);
int sceKernelUsleep(uint32_t microseconds);
int sceVideoOutOpen(int userId, int busType, int index, const void *param);
int sceVideoOutRegisterBuffers(int handle, int startIndex, void *const *addresses, int bufferNum, const void *attr);
int sceVideoOutSubmitFlip(int handle, int bufferIndex, int flipMode, int64_t flipArg);
int scePadInit(void);
int scePadOpen(int userId, int type, int index, const void *param);
int scePadReadState(int handle, void *data);
int scePadSetVibration(int handle, const void *param);
int scePadSetLightBar(int handle, const void *param);
int sceAudioOutInit(void);
int sceAudioOutOpen(int userId, int type, int index, uint32_t len, uint32_t freq, uint32_t param);
int sceAudioOutOutput(int handle, const void *ptr);
int sceSaveDataInitialize3(uintptr_t init);
int sceSaveDataMount(const void *mount, void *result);
int sceSaveDataUmount(const char *mountPoint);
int sceFiosFHOpenSync(const void *attr, int *fh, const char *path, const void *params);
int64_t sceFiosFHReadSync(const void *attr, int fh, void *buf, int64_t length);
int64_t sceFiosFHWriteSync(const void *attr, int fh, const void *buf, int64_t length);
int sceFiosFHCloseSync(const void *attr, int fh);

#define W 1280
#define H 720
#define COLS 12
#define ROWS 5

typedef struct {
    uint32_t buttons;
    uint8_t lx, ly, rx, ry;
    uint8_t l2, r2;
    uint8_t pad[54];
} ScePadData;

typedef struct {
    int userId, pad;
    const char *titleId, *dirName, *fingerprint;
    uint64_t blocks;
    uint32_t mountMode;
} SceSaveDataMount;

typedef struct {
    char mountPoint[16];
    uint64_t requiredBlocks;
    uint32_t mountStatus;
} SceSaveDataMountResult;

__attribute__((aligned(64))) static uint32_t fb[2][W * H];
static int16_t audio_buf[800 * 2];
static int audio_handle = -1;
static int pad_handle = -1;
static int rumble_frames = 0;
static void play_beep(int freq_hz, int volume) {
    if (audio_handle < 0 || freq_hz <= 0) return;
    int period = 48000 / freq_hz;
    if (period < 2) period = 2;
    for (int i = 0; i < 800; i++) {
        int16_t s = ((i % period) < (period / 2)) ? (int16_t)volume : (int16_t)(-volume);
        int env = (800 - i) * 256 / 800;
        int16_t out = (int16_t)((s * env) >> 8);
        audio_buf[i * 2] = out;
        audio_buf[i * 2 + 1] = out;
    }
    sceAudioOutOutput(audio_handle, audio_buf);
}

static void fill_rect(uint32_t *buf, int x, int y, int w, int h, uint32_t col) {
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > W) w = W - x;
    if (y + h > H) h = H - y;
    for (int yy = y; yy < y + h; yy++) {
        uint32_t *row = &buf[yy * W + x];
        for (int xx = 0; xx < w; xx++) row[xx] = col;
    }
}

static const uint8_t DIGITS[10][5] = {
    {7,5,5,5,7}, {2,6,2,2,7}, {7,1,7,4,7}, {7,1,7,1,7}, {5,5,7,1,1},
    {7,4,7,1,7}, {7,4,7,5,7}, {7,1,1,2,2}, {7,5,7,5,7}, {7,5,7,1,7}
};

static void draw_number(uint32_t *buf, int x, int y, int val, int scale, uint32_t col) {
    if (val < 0) val = 0;
    int digits[8];
    int count = 0;
    do { digits[count++] = val % 10; val /= 10; } while (val > 0 && count < 8);
    for (int d = count - 1; d >= 0; d--) {
        int dig = digits[d];
        for (int r = 0; r < 5; r++) {
            for (int c = 0; c < 3; c++) {
                if ((DIGITS[dig][r] >> (2 - c)) & 1) {
                    fill_rect(buf, x + c * scale, y + r * scale, scale, scale, col);
                }
            }
        }
        x += 4 * scale;
    }
}

static uint32_t load_high_score(void) {
    SceSaveDataMount mnt = { 1, 0, "PPSA00099", "breakout", 0, 64, 2 };
    SceSaveDataMountResult res = { {0}, 0, 0 };
    sceSaveDataMount(&mnt, &res);
    uint32_t hi = 0;
    int fh = -1;
    if (sceFiosFHOpenSync(0, &fh, "/savedata0/breakout_hi.bin", 0) == 0 && fh >= 0) {
        sceFiosFHReadSync(0, fh, &hi, sizeof(hi));
        sceFiosFHCloseSync(0, fh);
    }
    sceSaveDataUmount(res.mountPoint);
    return hi;
}

static void save_high_score(uint32_t hi) {
    SceSaveDataMount mnt = { 1, 0, "PPSA00099", "breakout", 0, 64, 2 };
    SceSaveDataMountResult res = { {0}, 0, 0 };
    sceSaveDataMount(&mnt, &res);
    int fh = -1;
    if (sceFiosFHOpenSync(0, &fh, "/savedata0/breakout_hi.bin", 0) == 0 && fh >= 0) {
        sceFiosFHWriteSync(0, fh, &hi, sizeof(hi));
        sceFiosFHCloseSync(0, fh);
    }
    sceSaveDataUmount(res.mountPoint);
}
void _start(void) {
    sceKernelDebugOutText(0, "=== PS5 BREAKOUT HOMEBREW (60 FPS + DualSense + Audio + SaveData) ===\n");
    sceKernelDebugOutText(0, "Controls: Left/Right Arrows or A/D or D-Pad = Move | Space/Cross = Launch/Reset\n");

    int vo = sceVideoOutOpen(0, 0, 0, 0);
    void *addrs[2]; addrs[0] = (void *)fb[0]; addrs[1] = (void *)fb[1];
    sceVideoOutRegisterBuffers(vo, 0, addrs, 2, 0);

    scePadInit();
    pad_handle = scePadOpen(1, 0, 0, 0);
    sceAudioOutInit();
    audio_handle = sceAudioOutOpen(1, 0, 0, 800, 48000, 1);
    sceSaveDataInitialize3(0);

    uint32_t high_score = load_high_score();
    uint8_t bricks[ROWS][COLS];
    const uint32_t row_colors[ROWS] = {
        0xFF3B3BFF, 0xFF3BA8FF, 0xFF3BE8FF, 0xFF4CD964, 0xFFFF9500
    };

    int paddle_x = (W - 150) / 2;
    int paddle_w = 150;
    int ball_x = W / 2, ball_y = H - 100;
    int vx = 6, vy = -6;
    int launched = 0;
    uint32_t score = 0;
    int lives = 3;
    int bricks_left = 0;
    int buf_idx = 0;

    for (int r = 0; r < ROWS; r++) {
        for (int c = 0; c < COLS; c++) { bricks[r][c] = 1; bricks_left++; }
    }

    uint8_t led_blue[4] = { 20, 130, 255, 0 };
    scePadSetLightBar(pad_handle, led_blue);

    while (1) {
        ScePadData pad = {0};
        scePadReadState(pad_handle, &pad);

        int move = 0;
        if (pad.buttons & (1u << 7)) move -= 11;
        if (pad.buttons & (1u << 5)) move += 11;
        if (pad.lx < 96) move -= 11;
        if (pad.lx > 160) move += 11;
        paddle_x += move;
        if (paddle_x < 24) paddle_x = 24;
        if (paddle_x + paddle_w > W - 24) paddle_x = W - 24 - paddle_w;

        int action = (pad.buttons & ((1u << 14) | (1u << 3))) != 0;
        if (lives <= 0 || bricks_left <= 0) {
            if (action) {
                score = 0; lives = 3; bricks_left = 0; launched = 0;
                for (int r = 0; r < ROWS; r++)
                    for (int c = 0; c < COLS; c++) { bricks[r][c] = 1; bricks_left++; }
                play_beep(660, 5000);
            }
        } else if (!launched) {
            ball_x = paddle_x + paddle_w / 2;
            ball_y = H - 78;
            if (action) { launched = 1; vx = 6; vy = -7; play_beep(520, 5000); }
        } else {
            ball_x += vx;
            ball_y += vy;
            if (ball_x <= 24) { ball_x = 24; vx = -vx; play_beep(320, 3500); }
            if (ball_x >= W - 38) { ball_x = W - 38; vx = -vx; play_beep(320, 3500); }
            if (ball_y <= 64) { ball_y = 64; vy = -vy; play_beep(320, 3500); }

            if (vy > 0 && ball_y + 14 >= H - 56 && ball_y <= H - 36 &&
                ball_x + 14 >= paddle_x && ball_x <= paddle_x + paddle_w) {
                vy = -vy;
                int hit_offset = (ball_x + 7) - (paddle_x + paddle_w / 2);
                vx = hit_offset / 10;
                if (vx == 0) vx = (hit_offset >= 0) ? 3 : -3;
                play_beep(440, 5500);
            }
            int bw = (W - 80) / COLS;
            int bh = 28;
            for (int r = 0; r < ROWS; r++) {
                for (int c = 0; c < COLS; c++) {
                    if (!bricks[r][c]) continue;
                    int bx = 40 + c * bw + 4;
                    int by = 92 + r * (bh + 8);
                    if (ball_x + 14 >= bx && ball_x <= bx + bw - 8 &&
                        ball_y + 14 >= by && ball_y <= by + bh) {
                        bricks[r][c] = 0;
                        bricks_left--;
                        vy = -vy;
                        score += (uint32_t)((ROWS - r) * 100);
                        if (score > high_score) { high_score = score; save_high_score(high_score); }
                        play_beep(780 + (ROWS - r) * 90, 6000);
                        uint16_t vib = 0x5050;
                        scePadSetVibration(pad_handle, &vib);
                        rumble_frames = 5;
                        goto brick_done;
                    }
                }
            }
            brick_done:;

            if (ball_y > H) {
                lives--;
                launched = 0;
                play_beep(160, 7000);
            }
        }

        if (rumble_frames > 0) {
            rumble_frames--;
            if (rumble_frames == 0) { uint16_t z = 0; scePadSetVibration(pad_handle, &z); }
        }

        uint32_t *cur = fb[buf_idx];
        for (int i = 0; i < W * H; i++) cur[i] = 0xFF1A0D08;
        fill_rect(cur, 18, 56, W - 36, 4, 0xFFFF8822);
        fill_rect(cur, 18, 56, 4, H - 56, 0xFFFF8822);
        fill_rect(cur, W - 22, 56, 4, H - 56, 0xFFFF8822);

        draw_number(cur, 36, 16, (int)score, 5, 0xFFFFFFFF);
        draw_number(cur, W / 2 - 40, 16, (int)high_score, 5, 0xFF3BE8FF);
        for (int l = 0; l < lives; l++) fill_rect(cur, W - 180 + l * 42, 20, 28, 18, 0xFF4CD964);

        int bw = (W - 80) / COLS;
        int bh = 28;
        for (int r = 0; r < ROWS; r++) {
            for (int c = 0; c < COLS; c++) {
                if (bricks[r][c]) {
                    fill_rect(cur, 40 + c * bw + 4, 92 + r * (bh + 8), bw - 8, bh, row_colors[r]);
                }
            }
        }

        fill_rect(cur, paddle_x, H - 56, paddle_w, 18, 0xFFFFB030);
        fill_rect(cur, ball_x, ball_y, 14, 14, 0xFFFFFFFF);

        if (lives <= 0) fill_rect(cur, W / 2 - 180, H / 2 - 20, 360, 40, 0xFF2222EE);
        if (bricks_left <= 0) fill_rect(cur, W / 2 - 180, H / 2 - 20, 360, 40, 0xFF33CC44);

        sceVideoOutSubmitFlip(vo, buf_idx, 1, 0);
        buf_idx ^= 1;
        sceKernelUsleep(16000);
    }
}
