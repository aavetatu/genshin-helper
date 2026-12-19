//! Controller input.
//!
//! shortcut: no controller backend on Linux yet (evdev/SDL later); the manager accepts config
//! and reports no connected controllers.

use gh_core::gamepad::GamepadConfig;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

pub type GamepadActionCallback = Arc<dyn Fn(&str) + Send + Sync>;
pub type GamepadControllerConnectedCallback = Arc<dyn Fn() + Send + Sync>;
pub type GamepadForegroundCheck = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectedControllerInfo {
    pub backend: String,
    pub vid_pid: String,
    pub slot: Option<u8>,
    pub protocol: String,
    pub glyph_family: String,
    pub last_event_age_ms: u64,
    pub deadzone: f32,
    pub poll_hz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadRecordStatus {
    pub state: String,
    pub action: Option<String>,
    pub combo: Option<String>,
    pub display: Option<String>,
    pub live_combo: Option<String>,
    pub live_display: Option<String>,
    pub detected_glyph_style: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GamepadTelemetrySnapshot {
    pub enabled: bool,
    pub hud_safe_area: bool,
    pub glyph_style: String,
    pub detected_glyph_style: String,
    pub trigger_threshold: f32,
    pub stick_deadzone: f32,
    pub poll_hz: u32,
    pub foreground_active: bool,
    pub connected_controllers: Vec<ConnectedControllerInfo>,
}

pub struct GamepadManager {
    config: Mutex<GamepadConfig>,
}

impl GamepadManager {
    pub fn new(config: GamepadConfig, _on_action: GamepadActionCallback) -> Arc<Self> {
        Arc::new(Self { config: Mutex::new(config) })
    }
    pub fn set_on_controller_connected(&self, _cb: GamepadControllerConnectedCallback) {}
    pub fn set_foreground_check(&self, _check: GamepadForegroundCheck) {}
    pub fn update_config(&self, config: GamepadConfig) {
        *self.config.lock().unwrap_or_else(|e| e.into_inner()) = config;
    }
    pub fn start_recording(&self, _action: &str) -> Result<(), String> {
        Err("Controller input is not supported on Linux yet".to_owned())
    }
    pub fn cancel_recording(&self) {}
    pub fn poll_record_status(&self) -> GamepadRecordStatus {
        GamepadRecordStatus {
            state: "idle".to_owned(),
            action: None,
            combo: None,
            display: None,
            live_combo: None,
            live_display: None,
            detected_glyph_style: String::new(),
        }
    }
    pub fn telemetry_snapshot(&self) -> GamepadTelemetrySnapshot {
        let cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        GamepadTelemetrySnapshot {
            enabled: cfg.enabled,
            hud_safe_area: false,
            glyph_style: String::new(),
            detected_glyph_style: String::new(),
            trigger_threshold: 0.0,
            stick_deadzone: 0.0,
            poll_hz: 0,
            foreground_active: false,
            connected_controllers: Vec::new(),
        }
    }
    pub fn start(self: &Arc<Self>) {}
    pub fn stop(&self) {}
}
