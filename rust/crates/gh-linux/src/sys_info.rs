//! System / process diagnostics from `/proc`, plus "reveal in file manager" via `xdg-open`.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsEnvInfo {
    pub os_name: String,
    pub build_number: u32,
    pub ubr: u32,
    pub display_version: String,
    pub arch: String,
    pub logical_cores: usize,
    pub total_ram_gb: u32,
    pub gpu_adapters: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub is_primary: bool,
    /// `[left, top, width, height]` in virtual screen pixels.
    pub bounds: [i32; 4],
    /// `[left, top, width, height]` work area.
    pub work_area: [i32; 4],
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub scale_pct: u32,
    pub refresh_hz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayTopology {
    pub monitor_count: usize,
    pub primary_screen: [i32; 2],
    pub monitors: Vec<MonitorInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessResourceDiag {
    pub gdi_objects: u32,
    pub user_objects: u32,
    pub handle_count: u32,
    pub thread_count: u32,
    pub system_ram_total_mb: Option<u64>,
    pub system_ram_avail_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameWindowDiag {
    pub found: bool,
    pub is_foreground: bool,
    pub is_minimized: bool,
    pub is_borderless_guess: bool,
    pub client_rect: Option<[i32; 4]>,
    pub window_rect: Option<[i32; 4]>,
    pub monitor_index: Option<usize>,
    pub monitor_scale_pct: Option<u32>,
}

fn meminfo_kb(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with(key))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// `(total_mb, available_mb)` from `/proc/meminfo`.
pub fn query_system_memory_mb() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    Some((meminfo_kb(&text, "MemTotal:")? / 1024, meminfo_kb(&text, "MemAvailable:")? / 1024))
}

/// Handle count is the number of open fds; GDI/USER object counts have no Linux equivalent.
pub fn collect_process_resources() -> ProcessResourceDiag {
    let threads = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| meminfo_kb(&s, "Threads:"))
        .unwrap_or(0);
    let fds = std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0);
    let mem = query_system_memory_mb();
    ProcessResourceDiag {
        gdi_objects: 0,
        user_objects: 0,
        handle_count: u32::try_from(fds).unwrap_or(u32::MAX),
        thread_count: u32::try_from(threads).unwrap_or(u32::MAX),
        system_ram_total_mb: mem.map(|m| m.0),
        system_ram_avail_mb: mem.map(|m| m.1),
    }
}

fn os_release_pretty_name() -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    let line = text.lines().find(|l| l.starts_with("PRETTY_NAME="))?;
    Some(line["PRETTY_NAME=".len()..].trim_matches('"').to_owned())
}

pub fn collect_os_env_info() -> OsEnvInfo {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    OsEnvInfo {
        os_name: os_release_pretty_name().unwrap_or_else(|| "Linux".to_owned()),
        build_number: 0,
        ubr: 0,
        display_version: kernel.trim().to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        total_ram_gb: query_system_memory_mb()
            .map_or(0, |(total, _)| u32::try_from(total.div_ceil(1024)).unwrap_or(u32::MAX)),
        // shortcut: GPU names need DRM/PCI lookups; add when diagnostics need them.
        gpu_adapters: Vec::new(),
    }
}

/// Monitors as XWayland lays them out (see `capture::monitors`); one 1920x1080 monitor without X11.
pub fn collect_display_topology() -> DisplayTopology {
    let rect = |(l, t, r, b): (i32, i32, i32, i32)| [l, t, r, b];
    let mut monitors: Vec<MonitorInfo> = crate::capture::monitors()
        .iter()
        .enumerate()
        .map(|(index, m)| MonitorInfo {
            index,
            is_primary: m.primary,
            bounds: rect(m.bounds),
            work_area: rect(m.work_area),
            dpi_x: 96,
            dpi_y: 96,
            scale_pct: 100,
            refresh_hz: 0,
        })
        .collect();
    if monitors.is_empty() {
        let full = [0, 0, 1920, 1080];
        monitors.push(MonitorInfo {
            index: 0,
            is_primary: true,
            bounds: full,
            work_area: full,
            dpi_x: 96,
            dpi_y: 96,
            scale_pct: 100,
            refresh_hz: 0,
        });
    }
    DisplayTopology {
        monitor_count: monitors.len(),
        primary_screen: crate::capture::WindowFinder::get_screen_dimensions().into(),
        monitors,
    }
}

pub fn probe_game_window_diag(
    hwnd: Option<isize>,
    client_rect: Option<[i32; 4]>,
    _topology: &DisplayTopology,
) -> GameWindowDiag {
    GameWindowDiag {
        found: hwnd.is_some(),
        is_foreground: false,
        is_minimized: false,
        is_borderless_guess: false,
        client_rect,
        window_rect: client_rect,
        monitor_index: None,
        monitor_scale_pct: None,
    }
}

/// Opens the folder containing `path` (or `path` itself if it is a directory) in the file manager.
pub fn reveal_path_in_explorer(path: &Path) -> bool {
    let target = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    std::process::Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proc_memory_and_resources() {
        let (total, avail) = query_system_memory_mb().expect("/proc/meminfo");
        assert!(total > 0 && avail <= total);
        let r = collect_process_resources();
        assert!(r.thread_count >= 1 && r.handle_count >= 3);
    }
}
