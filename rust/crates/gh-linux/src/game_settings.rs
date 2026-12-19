//! Elevation / UIPI / borderless-launch helpers. Linux has no UIPI and the game is launched by
//! the user's launcher (Heroic, Steam), so these report "nothing to do".

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UipiStatus {
    pub self_elevated: bool,
    pub game_elevated: Option<bool>,
    pub uipi_blocked: bool,
    pub needs_elevation: bool,
    pub mismatch: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BorderlessLaunchResult {
    pub ok: bool,
    pub dry_run: bool,
    pub exe_path: Option<String>,
    pub cmd: Vec<String>,
    pub pid: Option<u32>,
    pub error: Option<String>,
}

fn self_euid_is_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).map(str::to_owned))
        .and_then(|l| l.split_whitespace().nth(2).map(|u| u == "0"))
        .unwrap_or(false)
}

pub fn is_process_elevated() -> bool {
    self_euid_is_root()
}

pub fn check_uipi_status(_game_hwnd: Option<isize>) -> UipiStatus {
    UipiStatus {
        self_elevated: is_process_elevated(),
        game_elevated: None,
        uipi_blocked: false,
        needs_elevation: false,
        mismatch: false,
        reason: String::new(),
    }
}

/// Never relaunch elevated on Linux: the app must run as the desktop user.
pub fn relaunch_current_exe_elevated(_extra_args: &[&str]) -> bool {
    false
}

pub fn enable_redirection_trust_policy() -> bool {
    true
}

pub fn launch_genshin_borderless(
    _width: Option<u32>,
    _height: Option<u32>,
    _exe_path: Option<&str>,
    dry_run: bool,
) -> BorderlessLaunchResult {
    BorderlessLaunchResult {
        ok: false,
        dry_run,
        exe_path: None,
        cmd: Vec::new(),
        pid: None,
        error: Some("Launch the game from your launcher (Heroic, Steam) on Linux.".to_owned()),
    }
}

/// Capture exclusion is unnecessary: the X11 backend captures only the game window.
pub fn refresh_exclude_from_capture(_hwnd: isize, _exclude: bool) -> bool {
    true
}

pub fn get_window_display_affinity(_hwnd: isize) -> Option<u32> {
    None
}
