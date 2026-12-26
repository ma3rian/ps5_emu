use crate::syscall::HostFsGuard;
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStreamWithCallback};
use sdl3::AudioSubsystem;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_AUDIO_PORTS: usize = 8;

struct PortMixer {
    ports: [VecDeque<i16>; MAX_AUDIO_PORTS],
    active: [bool; MAX_AUDIO_PORTS],
}

struct SdlAudioMixerCallback;

impl AudioCallback<i16> for SdlAudioMixerCallback {
    fn callback(&mut self, stream: &mut sdl3::audio::AudioStream, requested: i32) {
        let samples_needed = (requested as usize) / 2;
        if samples_needed == 0 {
            return;
        }
        let mut out = vec![0i16; samples_needed];
        if let Some(lock) = AUDIO_MIXER.get() {
            if let Ok(mut mixer) = lock.lock() {
                for out_sample in out.iter_mut() {
                    let mut acc: i32 = 0;
                    for p in 0..MAX_AUDIO_PORTS {
                        if mixer.active[p] {
                            if let Some(s) = mixer.ports[p].pop_front() {
                                acc += s as i32;
                            }
                        }
                    }
                    *out_sample = acc.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                }
            }
        }
        let _ = stream.put_data_i16(&out);
    }
}
#[allow(dead_code)]
struct SendAudioStream(AudioStreamWithCallback<SdlAudioMixerCallback>);
unsafe impl Send for SendAudioStream {}

static AUDIO_MIXER: OnceLock<Mutex<PortMixer>> = OnceLock::new();
static AUDIO_STREAM: OnceLock<Mutex<SendAudioStream>> = OnceLock::new();
static NEXT_AUDIO_HANDLE: AtomicI32 = AtomicI32::new(1);

pub fn init_audio_out(audio_subsystem: &AudioSubsystem) {
    let _ = AUDIO_MIXER.set(Mutex::new(PortMixer {
        ports: std::array::from_fn(|_| VecDeque::with_capacity(48000)),
        active: [false; MAX_AUDIO_PORTS],
    }));

    let spec = AudioSpec {
        freq: Some(48000),
        channels: Some(2),
        format: Some(AudioFormat::s16_sys()),
    };

    match audio_subsystem.open_playback_stream(&spec, SdlAudioMixerCallback) {
        Ok(stream) => {
            let _ = stream.resume();
            let _ = AUDIO_STREAM.set(Mutex::new(SendAudioStream(stream)));
            println!("[libSceAudioOut] Initialized 8-port 48kHz stereo SDL3 audio mixer");
        }
        Err(e) => {
            eprintln!("[libSceAudioOut] Warning: Failed to open SDL3 audio device: {:?}", e);
        }
    }
}

extern "C" fn sce_audio_out_init() -> i32 {
    let _guard = HostFsGuard::enter();
    0
}

extern "C" fn sce_audio_out_open(
    _user_id: i32,
    _port_type: i32,
    _index: i32,
    len: u32,
    freq: u32,
    _param: u32,
) -> i32 {
    let _guard = HostFsGuard::enter();
    let handle = NEXT_AUDIO_HANDLE.fetch_add(1, Ordering::SeqCst);
    let slot = ((handle - 1) as usize) % MAX_AUDIO_PORTS;
    if let Some(lock) = AUDIO_MIXER.get() {
        if let Ok(mut mixer) = lock.lock() {
            mixer.ports[slot].clear();
            mixer.active[slot] = true;
        }
    }
    println!("[libSceAudioOut] sceAudioOutOpen(len={}, freq={}) -> handle {}", len, freq, handle);
    handle
}

extern "C" fn sce_audio_out_close(handle: i32) -> i32 {
    let _guard = HostFsGuard::enter();
    if handle > 0 {
        let slot = ((handle - 1) as usize) % MAX_AUDIO_PORTS;
        if let Some(lock) = AUDIO_MIXER.get() {
            if let Ok(mut mixer) = lock.lock() {
                mixer.active[slot] = false;
                mixer.ports[slot].clear();
            }
        }
    }
    0
}

extern "C" fn sce_audio_out_output(handle: i32, ptr: *const i16) -> i32 {
    if ptr.is_null() || handle <= 0 {
        return 0;
    }
    let slot = ((handle - 1) as usize) % MAX_AUDIO_PORTS;
    let samples = unsafe { std::slice::from_raw_parts(ptr, 800 * 2) };
    if let Some(lock) = AUDIO_MIXER.get() {
        if let Ok(mut mixer) = lock.lock() {
            if mixer.ports[slot].len() < 48000 {
                mixer.ports[slot].extend(samples.iter().copied());
            }
        }
    }
    0
}

pub fn register_by_name(handlers: &mut HashMap<&'static str, usize>) {
    handlers.insert("sceAudioOutInit", sce_audio_out_init as *const () as usize);
    handlers.insert("sceAudioOutOpen", sce_audio_out_open as *const () as usize);
    handlers.insert("sceAudioOutClose", sce_audio_out_close as *const () as usize);
    handlers.insert("sceAudioOutOutput", sce_audio_out_output as *const () as usize);
}
