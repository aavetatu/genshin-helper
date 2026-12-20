//! Game window discovery and frame capture over X11 (the game is an XWayland client).
//!
//! Screen-region captures are served from the game window's own pixels: on Wayland the X root
//! window does not hold other clients' content, so regions outside the game window return `None`.

use crate::wgc_hdr::{MonitorHdrInfo, WgcWindowCaptureOutcome};
pub use crate::x11::Monitor;
use crate::x11::{WinRect, with_x11};
use gh_core::frame::{FrameBuf, PixelFormat};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Last game window found by `get_game_window`, used to map screen regions into it.
static LAST_GAME: Mutex<Option<WinRect>> = Mutex::new(None);

fn last_game() -> Option<WinRect> {
    *LAST_GAME.lock().unwrap_or_else(|e| e.into_inner())
}

/// All monitors in XWayland coordinates, work areas minus Hyprland bars. Cached for 2 s: HUDs
/// ask every frame and monitors rarely change.
pub fn monitors() -> Vec<Monitor> {
    static CACHE: Mutex<Option<(Instant, Vec<Monitor>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, list)) = cache.as_ref()
        && at.elapsed() < Duration::from_secs(2)
    {
        return list.clone();
    }
    let mut list = with_x11(|x| x.monitors()).unwrap_or_default();
    for m in &mut list {
        if let Some([l, t, r, b]) = crate::hyprland::reserved(&m.name) {
            let (ml, mt, mr, mb) = m.bounds;
            m.work_area = (ml + l, mt + t, mr - r, mb - b);
        }
    }
    *cache = Some((Instant::now(), list.clone()));
    list
}

/// The monitor containing the point, else the nearest one (Win32 `MONITOR_DEFAULTTONEAREST`).
pub fn monitor_at(x: i32, y: i32) -> Option<Monitor> {
    nearest_monitor(&monitors(), x, y).cloned()
}

fn nearest_monitor(list: &[Monitor], x: i32, y: i32) -> Option<&Monitor> {
    let dist = |&(l, t, r, b): &(i32, i32, i32, i32)| {
        let dx = (l - x).max(x - (r - 1)).max(0);
        let dy = (t - y).max(y - (b - 1)).max(0);
        i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)
    };
    list.iter().min_by_key(|m| dist(&m.bounds))
}

fn window_id(hwnd: isize) -> Option<u32> {
    u32::try_from(hwnd).ok().filter(|&id| id != 0)
}

fn active_window() -> Option<u32> {
    with_x11(|x| x.active_window()).flatten()
}

/// Reads screen region (`l`, `t`, `w`, `h`) from `win` into `dst` as `format` (BGR or BGRA).
fn read_into(win: WinRect, l: i32, t: i32, w: i32, h: i32, format: PixelFormat, dst: &mut FrameBuf) -> bool {
    if !win.contains(l, t, w, h) {
        return false;
    }
    let Some(bgrx) = with_x11(|x| x.read_bgrx(win.id, l - win.x, t - win.y, w, h)).flatten() else {
        return false;
    };
    dst.data.clear();
    match format {
        PixelFormat::Bgr8 => {
            dst.data.reserve(bgrx.len() / 4 * 3);
            for px in bgrx.as_chunks::<4>().0 {
                dst.data.extend_from_slice(&px[..3]);
            }
        }
        _ => {
            dst.data.extend_from_slice(&bgrx);
            for px in dst.data.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    }
    dst.width = w as u32;
    dst.height = h as u32;
    dst.format = format;
    dst.stride = w as usize * format.channels();
    true
}

fn read_new(win: WinRect, l: i32, t: i32, w: i32, h: i32, format: PixelFormat) -> Option<FrameBuf> {
    let mut out = FrameBuf::new_zeroed(0, 0, format);
    read_into(win, l, t, w, h, format, &mut out).then_some(out)
}

/// Current rect of `hwnd`, or `None` if it is gone or not viewable.
fn window_rect(hwnd: isize) -> Option<WinRect> {
    let id = window_id(hwnd)?;
    with_x11(|x| x.rect(id)).flatten()
}

/// Kept for API parity with the GDI backend's raster-op guard.
pub const BITBLT_ROP_SRCCOPY: u32 = 0x00CC_0020;
pub const DIB_POOL_SLOTS: usize = 4;

pub fn ensure_dpi_awareness() {}

pub fn ensure_default_desktop() {}

pub struct WindowFinder;

impl WindowFinder {
    // shortcut: `allow_screen_fallback` is ignored (no full-desktop capture on Wayland), add one
    // via the compositor's screencopy protocol if a caller needs it.
    pub fn get_game_window(
        titles: &[&str],
        _allow_screen_fallback: bool,
    ) -> Option<(isize, i32, i32, i32, i32)> {
        // Same minimum size as Windows, which skips launcher and splash windows.
        let found = with_x11(|x| x.find_by_title(titles, 1000, 600)).flatten();
        *LAST_GAME.lock().unwrap_or_else(|e| e.into_inner()) = found;
        found.map(|r| (r.id as isize, r.x, r.y, r.w, r.h))
    }
    pub fn cursor_screen_pos() -> Option<(i32, i32)> {
        with_x11(|x| x.cursor())
    }
    pub fn is_window_foreground(hwnd: isize) -> bool {
        window_id(hwnd).is_some_and(|id| {
            active_window() == Some(id)
                && with_x11(|x| x.title(id)).is_some_and(|t| crate::hyprland::xwayland_window_focused(&t).unwrap_or(true))
        })
    }
    // shortcut: own HUD windows are Wayland surfaces X11 cannot see, so `own_hwnds` never matches;
    // revisit with the layer-shell HUD (phase 5).
    pub fn is_foreground_game_or_own(titles: &[&str], _own_hwnds: &[isize]) -> bool {
        with_x11(|x| {
            Ok(match x.active_window()? {
                Some(w) => Some(x.title(w)?).filter(|t| crate::x11::title_matches(t, titles)),
                None => None,
            })
        })
        .flatten()
        .is_some_and(|t| crate::hyprland::xwayland_window_focused(&t).unwrap_or(true))
    }
    pub fn is_foreground_map_browser(preferred_provider: Option<&str>) -> bool {
        let pref = preferred_provider.map(str::trim).filter(|s| !s.is_empty());
        crate::hyprland::active().is_some_and(|c| crate::hyprland::browser_rank(&c, pref, true).is_some())
    }
    /// Linux keeps the HUD only while the game has focus. Windows also keeps it beside a
    /// non-covering window, but X11 cannot see Wayland windows (browser, chat) to judge that.
    pub fn is_game_visible_unfocused(
        hwnd: isize,
        _game_rect: (i32, i32, i32, i32),
        _own_hwnds: &[isize],
        _keep_when_unfocused: bool,
    ) -> bool {
        Self::is_window_foreground(hwnd)
    }
    /// Size of the primary monitor (Win32 `SM_CXSCREEN`/`SM_CYSCREEN`), 1920x1080 without X11.
    pub fn get_screen_dimensions() -> (i32, i32) {
        let all = monitors();
        all.iter()
            .find(|m| m.primary)
            .or(all.first())
            .map_or((1920, 1080), |m| (m.bounds.2 - m.bounds.0, m.bounds.3 - m.bounds.1))
    }
    pub fn get_monitor_count() -> usize {
        monitors().len().max(1)
    }
    pub fn get_browser_window() -> Option<(isize, i32, i32, i32, i32)> {
        None
    }
    pub fn find_game_window_any_state(titles: &[&str]) -> Option<isize> {
        Self::get_game_window(titles, false).map(|w| w.0)
    }
    /// Browser handles on Linux are Hyprland window addresses (see `hyprland`).
    pub fn find_browser_window_any_state(specific_only: bool) -> Option<isize> {
        crate::hyprland::find_browser(None, specific_only)
    }
    pub fn find_browser_window_for_provider(
        preferred_provider: Option<&str>,
        specific_only: bool,
    ) -> Option<isize> {
        crate::hyprland::find_browser(preferred_provider, specific_only)
    }
    /// Focuses a Hyprland window address (as returned by the browser finders).
    pub fn focus_window(hwnd: isize) -> bool {
        crate::hyprland::focus(hwnd)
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
    pub fn capture_region(&self, l: i32, t: i32, w: i32, h: i32) -> Option<FrameBuf> {
        read_new(last_game()?, l, t, w, h, PixelFormat::Bgr8)
    }
    pub fn capture_region_into(&self, l: i32, t: i32, w: i32, h: i32, dst: &mut FrameBuf) -> bool {
        last_game().is_some_and(|g| read_into(g, l, t, w, h, PixelFormat::Bgr8, dst))
    }
    pub fn capture_region_bgra(&self, l: i32, t: i32, w: i32, h: i32) -> Option<FrameBuf> {
        read_new(last_game()?, l, t, w, h, PixelFormat::Bgra8)
    }
    pub fn capture_region_bgra_into(&self, l: i32, t: i32, w: i32, h: i32, dst: &mut FrameBuf) -> bool {
        last_game().is_some_and(|g| read_into(g, l, t, w, h, PixelFormat::Bgra8, dst))
    }
    /// Reads screen region (`l`, `t`, `w`, `h`) from `hwnd`'s own pixels, wherever it is now.
    pub fn capture_window_client_outcome(&self, hwnd: isize, l: i32, t: i32, w: i32, h: i32) -> WgcWindowCaptureOutcome {
        match window_rect(hwnd).and_then(|r| read_new(r, l, t, w, h, PixelFormat::Bgra8)) {
            Some(frame) => WgcWindowCaptureOutcome::Frame(frame),
            None => WgcWindowCaptureOutcome::Failed,
        }
    }
    pub fn capture_window_client_outcome_into(
        &self,
        hwnd: isize,
        l: i32,
        t: i32,
        w: i32,
        h: i32,
        _dst: &mut FrameBuf,
    ) -> WgcWindowCaptureOutcome {
        self.capture_window_client_outcome(hwnd, l, t, w, h)
    }
    pub fn capture_window_client(&self, hwnd: isize, l: i32, t: i32, w: i32, h: i32) -> Option<FrameBuf> {
        match self.capture_window_client_outcome(hwnd, l, t, w, h) {
            WgcWindowCaptureOutcome::Frame(frame) => Some(frame),
            _ => None,
        }
    }
    pub fn window_capture_status(&self) -> String {
        "x11".to_owned()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_monitor_prefers_containing_then_closest() {
        let mon = |name: &str, bounds| Monitor { name: name.into(), primary: false, bounds, work_area: bounds };
        let list = [mon("DP-1", (0, 0, 1920, 1080)), mon("HDMI-A-2", (1920, 0, 3840, 1080)), mon("DP-3", (3840, 0, 4920, 1920))];
        let at = |x, y| nearest_monitor(&list, x, y).map(|m| m.name.as_str());
        assert_eq!(at(1919, 500), Some("DP-1"));
        assert_eq!(at(1920, 500), Some("HDMI-A-2"));
        assert_eq!(at(4000, 1500), Some("DP-3"));
        assert_eq!(at(-50, 2000), Some("DP-1"), "offscreen points snap to the nearest monitor");
        assert_eq!(at(3000, 1500), Some("HDMI-A-2"));
        assert_eq!(nearest_monitor(&[], 0, 0), None);
    }

    /// Read-only: `cargo test -p gh-linux live_monitors -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_monitors_match_xwayland_layout() {
        let all = monitors();
        for m in &all {
            println!("{m:?}");
        }
        assert!(!all.is_empty(), "no XWayland monitors");
        println!("screen {:?}, count {}", WindowFinder::get_screen_dimensions(), WindowFinder::get_monitor_count());
    }

    /// Needs a running game: `cargo test -p gh-linux live_game -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_game_window_capture() {
        let (hwnd, l, t, w, h) = WindowFinder::get_game_window(&["Genshin Impact", "原神"], false)
            .expect("game window not found");
        println!("game window {hwnd:#x} at ({l},{t}) {w}x{h}");
        let cap = ScreenCapturer::new(DIB_POOL_SLOTS);
        for (name, cw, ch) in [("minimap crop", 300, 300), ("full frame", w, h)] {
            let start = std::time::Instant::now();
            let mut frame = FrameBuf::new_zeroed(0, 0, PixelFormat::Bgr8);
            let runs = 20;
            for _ in 0..runs {
                assert!(cap.capture_region_into(l, t, cw, ch, &mut frame), "{name} failed");
            }
            let per = start.elapsed() / runs;
            let (lo, hi) = frame.data.iter().fold((255u8, 0u8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            println!("{name}: {}x{} in {per:?} per capture, value range {lo}..={hi}", frame.width, frame.height);
            assert_eq!(frame.data.len(), cw as usize * ch as usize * 3);
            assert!(hi > lo + 32, "{name} looks blank");
        }
        assert!(cap.capture_region(l - 10, t, 300, 300).is_none(), "outside the window must fail");
        match cap.capture_window_client_outcome(hwnd, l, t, 64, 64) {
            WgcWindowCaptureOutcome::Frame(f) => assert_eq!((f.width, f.format), (64, PixelFormat::Bgra8)),
            _ => panic!("window capture failed"),
        }
        println!("cursor {:?}, game focused {}", WindowFinder::cursor_screen_pos(), WindowFinder::is_window_foreground(hwnd));
    }
}
