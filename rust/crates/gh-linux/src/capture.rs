//! Game window discovery and frame capture.
//!
//! shortcut: inert until the X11 (XComposite) backend lands; the game window is never found,
//! so tracking stays idle instead of misbehaving.

use crate::wgc_hdr::{MonitorHdrInfo, WgcWindowCaptureOutcome};
use gh_core::frame::FrameBuf;

/// Kept for API parity with the GDI backend's raster-op guard.
pub const BITBLT_ROP_SRCCOPY: u32 = 0x00CC_0020;
pub const DIB_POOL_SLOTS: usize = 4;

pub fn ensure_dpi_awareness() {}

pub fn ensure_default_desktop() {}

pub struct WindowFinder;

impl WindowFinder {
    pub fn get_game_window(
        _titles: &[&str],
        _allow_screen_fallback: bool,
    ) -> Option<(isize, i32, i32, i32, i32)> {
        None
    }
    pub fn cursor_screen_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn is_window_foreground(_hwnd: isize) -> bool {
        false
    }
    pub fn is_foreground_game_or_own(_titles: &[&str], _own_hwnds: &[isize]) -> bool {
        false
    }
    pub fn is_foreground_map_browser(_preferred_provider: Option<&str>) -> bool {
        false
    }
    pub fn is_game_visible_unfocused(
        _hwnd: isize,
        _game_rect: (i32, i32, i32, i32),
        _own_hwnds: &[isize],
        _keep_when_unfocused: bool,
    ) -> bool {
        false
    }
    // shortcut: fixed 1920x1080 until monitor geometry comes from the display backend.
    pub fn get_screen_dimensions() -> (i32, i32) {
        (1920, 1080)
    }
    pub fn get_monitor_count() -> usize {
        1
    }
    pub fn get_browser_window() -> Option<(isize, i32, i32, i32, i32)> {
        None
    }
    pub fn find_game_window_any_state(_titles: &[&str]) -> Option<isize> {
        None
    }
    pub fn find_browser_window_any_state(_specific_only: bool) -> Option<isize> {
        None
    }
    pub fn find_browser_window_for_provider(
        _preferred_provider: Option<&str>,
        _specific_only: bool,
    ) -> Option<isize> {
        None
    }
    pub fn focus_window(_hwnd: isize) -> bool {
        false
    }
}

#[derive(Default)]
pub struct ScreenCapturer;

impl ScreenCapturer {
    pub const BITBLT_ROP: u32 = BITBLT_ROP_SRCCOPY;

    pub fn new(_max_dib_slots: usize) -> Self {
        Self
    }
    pub fn with_hdr_wgc(self, _enabled: bool) -> Self {
        self
    }
    pub fn active_hdr_monitor_info(&self, _l: i32, _t: i32, _w: i32, _h: i32) -> Option<MonitorHdrInfo> {
        None
    }
    pub fn is_region_hdr(&self, _l: i32, _t: i32, _w: i32, _h: i32) -> bool {
        false
    }
    pub fn capture_region(&self, _l: i32, _t: i32, _w: i32, _h: i32) -> Option<FrameBuf> {
        None
    }
    pub fn capture_region_into(&self, _l: i32, _t: i32, _w: i32, _h: i32, _dst: &mut FrameBuf) -> bool {
        false
    }
    pub fn capture_region_bgra(&self, _l: i32, _t: i32, _w: i32, _h: i32) -> Option<FrameBuf> {
        None
    }
    pub fn capture_region_bgra_into(&self, _l: i32, _t: i32, _w: i32, _h: i32, _dst: &mut FrameBuf) -> bool {
        false
    }
    pub fn capture_window_client_outcome(
        &self,
        _hwnd: isize,
        _l: i32,
        _t: i32,
        _w: i32,
        _h: i32,
    ) -> WgcWindowCaptureOutcome {
        WgcWindowCaptureOutcome::Failed
    }
    pub fn capture_window_client_outcome_into(
        &self,
        _hwnd: isize,
        _l: i32,
        _t: i32,
        _w: i32,
        _h: i32,
        _dst: &mut FrameBuf,
    ) -> WgcWindowCaptureOutcome {
        WgcWindowCaptureOutcome::Failed
    }
    pub fn capture_window_client(&self, _hwnd: isize, _l: i32, _t: i32, _w: i32, _h: i32) -> Option<FrameBuf> {
        None
    }
    pub fn window_capture_status(&self) -> String {
        "unavailable".to_owned()
    }
    pub fn release_window_capture(&self) {}
    pub fn release_idle_captures(&self) {}
    pub fn session_count(&self) -> usize {
        0
    }
    pub fn active_thread_dib_alloc_count(&self) -> usize {
        0
    }
    pub fn active_thread_slot_sizes(&self) -> Vec<(i32, i32)> {
        Vec::new()
    }
    pub fn close(&self) {}
}
