//! System tray.
//!
//! shortcut: no tray icon until a StatusNotifierItem backend lands; quit/open actions remain
//! reachable from the extension popup and Ctrl+C.

use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayState {
    Connected,
    Idle,
    Paused,
    Offline,
}

pub type TrayCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default, Clone)]
pub struct TrayCallbacks {
    pub on_toggle_engine: Option<TrayCallback>,
    pub on_open_map: Option<TrayCallback>,
    pub on_open_diagnostics: Option<TrayCallback>,
    pub on_open_config_dir: Option<TrayCallback>,
    pub on_quit: Option<TrayCallback>,
    pub on_launch_borderless: Option<TrayCallback>,
    pub on_open_support: Option<TrayCallback>,
    pub on_check_update: Option<TrayCallback>,
    pub on_stop_session_rec: Option<TrayCallback>,
}

pub struct SystemTrayApp {
    _callbacks: TrayCallbacks,
}

impl SystemTrayApp {
    pub fn new(callbacks: TrayCallbacks, _initial_active: bool, _lang: Option<String>) -> Self {
        Self { _callbacks: callbacks }
    }
    /// Returns false: no tray was started.
    pub fn start(&self) -> bool {
        false
    }
    pub fn set_state(&self, _state: TrayState, _tooltip: &str, _engine_active: Option<bool>) {}
    pub fn set_state_str(&self, _state: &str, _tooltip: &str, _engine_active: Option<bool>) {}
    pub fn set_uipi_warning(&self, _mismatch: bool) {}
    pub fn set_available_update(&self, _version: Option<&str>) {}
    pub fn set_update_status(&self, _version: Option<&str>, _ready_to_restart: bool) {}
    pub fn set_session_recording(&self, _active: bool) {}
    pub fn set_language(&self, _lang: Option<&str>) {}
    pub fn close(&self) {}
}
