use crate::syscall::HostFsGuard;
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream, AudioStreamWithCallback};
use sdl3::AudioSubsystem;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

struct PushOnlyCallback;

impl AudioCallback<i16> for PushOnlyCallback {
    fn callback(&mut self, _stream: &mut AudioStream, _requested: i32) {}
}

struct AudioState {
    stream: AudioStreamWithCallback<PushOnlyCallback>,
    grain_samples: usize,
    channels: usize,
}

unsafe impl Send for AudioState {}

static AUDIO_STATE: OnceLock<Mutex<AudioState>> = OnceLock::new();

pub fn init_audio_out(audio_subsystem: &AudioSubsystem) {
    let spec = AudioSpec {
        freq: Some(48000),
        channels: Some(2),
        format: Some(AudioFormat::s16_sys()),
    };

    match audio_subsystem.open_playback_stream(&spec, PushOnlyCallback) {
        Ok(stream) => {
            let _ = stream.resume();
            println!("[libSceAudioOut] Opened SDL3 48kHz Stereo S16LE playback stream");
            let _ = AUDIO_STATE.set(Mutex::new(AudioState {
                stream,
                grain_samples: 256,
                channels: 2,
            }));
        }
        Err(e) => {
            eprintln!("[libSceAudioOut] Warning: Failed to open audio stream: {:?}", e);
        }
    }
}

extern "C" fn sce_audio_out_init() -> i32 {
    0
}

extern "C" fn sce_audio_out_open(
    _user_id: i32,
    _port_type: i32,
    _index: i32,
    len: u32,
    _freq: u32,
    param: u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let channels = if (param & 0xFF) == 1 { 1 } else { 2 };
    if let Some(lock) = AUDIO_STATE.get() {
        if let Ok(mut state) = lock.lock() {
            state.grain_samples = len.max(64) as usize;
            state.channels = channels;
        }
    }
    println!("[libSceAudioOut] sceAudioOutOpen(grain={}, ch={}) -> handle 1", len, channels);
    1
}

extern "C" fn sce_audio_out_output(_handle: i32, ptr: *const i16) -> i32 {
    let _guard = HostFsGuard::enter();
    if ptr.is_null() {
        return 0;
    }

    if let Some(lock) = AUDIO_STATE.get() {
        if let Ok(state) = lock.lock() {
            let total_samples = state.grain_samples * state.channels;
            let samples = unsafe { std::slice::from_raw_parts(ptr, total_samples) };
            let _ = state.stream.put_data_i16(samples);
        }
    }
    0
}

extern "C" fn sce_audio_out_close(_handle: i32) -> i32 {
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceAudioOutInit", sce_audio_out_init as *const () as usize);
    handlers.insert("sceAudioOutOpen", sce_audio_out_open as *const () as usize);
    handlers.insert("sceAudioOutOutput", sce_audio_out_output as *const () as usize);
    handlers.insert("sceAudioOutClose", sce_audio_out_close as *const () as usize);
}
