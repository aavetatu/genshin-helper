//! Audio feedback chimes.
//!
//! shortcut: state is tracked but nothing plays until a Linux sink (e.g. piping the WAV to
//! `pw-play`) lands; `play*` returns false like a muted worker.

use gh_core::config::{AudioCue, AudioCuesConfig};
use std::sync::{Arc, Mutex};

pub type AudioSink = Arc<dyn Fn(&[u8]) + Send + Sync>;

struct State {
    enabled: bool,
    volume: i32,
    cues: AudioCuesConfig,
}

pub struct AudioFeedback {
    state: Mutex<State>,
}

impl Default for AudioFeedback {
    fn default() -> Self {
        Self::new(false, 50)
    }
}

pub fn clamp_volume(volume: i32) -> i32 {
    volume.clamp(0, 100)
}

impl AudioFeedback {
    pub fn new(enabled: bool, volume: i32) -> Self {
        Self {
            state: Mutex::new(State {
                enabled,
                volume: clamp_volume(volume),
                cues: AudioCuesConfig::default(),
            }),
        }
    }
    pub fn with_sink(enabled: bool, volume: i32, _sink: AudioSink) -> Self {
        Self::new(enabled, volume)
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn enabled(&self) -> bool {
        self.lock().enabled
    }
    pub fn volume(&self) -> i32 {
        self.lock().volume
    }
    pub fn set_enabled(&self, enabled: bool) -> bool {
        self.lock().enabled = enabled;
        enabled
    }
    pub fn set_volume(&self, volume: i32) -> i32 {
        let v = clamp_volume(volume);
        self.lock().volume = v;
        v
    }
    pub fn set_volume_f64(&self, volume: f64) -> i32 {
        self.set_volume(volume.round() as i32)
    }
    pub fn cues(&self) -> AudioCuesConfig {
        self.lock().cues
    }
    pub fn set_cues(&self, cues: AudioCuesConfig) -> AudioCuesConfig {
        self.lock().cues = cues;
        cues
    }
    pub fn has_worker(&self) -> bool {
        false
    }
    pub fn play(&self, _kind: &str, _force: bool) -> bool {
        false
    }
    pub fn play_cue(&self, _cue: AudioCue, _kind: &str, _force: bool) -> bool {
        false
    }
    pub fn play_success(&self) -> bool {
        false
    }
    pub fn play_info(&self) -> bool {
        false
    }
    pub fn play_warning(&self) -> bool {
        false
    }
    pub fn play_error(&self) -> bool {
        false
    }
    pub fn close(&self) {}
}
