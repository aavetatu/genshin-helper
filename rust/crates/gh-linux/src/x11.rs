//! X11 window lookup and pixel reads through XWayland.
//!
//! Proton games run as XWayland clients, so their windows, titles, focus and pixels are readable
//! over the X11 protocol on any Wayland compositor that runs XWayland. One shared connection is
//! reopened after the X server goes away.

use std::sync::{Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, ImageFormat, ImageOrder, MapState, Window,
};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// A monitor as XWayland lays it out, in the same root coordinates as game windows; these can
/// differ from the compositor's own layout (e.g. no negative positions). Rects are
/// `(left, top, right, bottom)`, like Win32 `RECT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub name: String,
    pub primary: bool,
    pub bounds: (i32, i32, i32, i32),
    pub work_area: (i32, i32, i32, i32),
}

/// A viewable top-level window in root (screen) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WinRect {
    pub id: Window,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl WinRect {
    pub fn contains(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        w > 0 && h > 0 && x >= self.x && y >= self.y && x + w <= self.x + self.w && y + h <= self.y + self.h
    }
}

pub(crate) struct X11 {
    conn: RustConnection,
    root: Window,
    client_list: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
    active_window: Atom,
}

static CONN: OnceLock<Mutex<Option<X11>>> = OnceLock::new();

/// Runs `f` on the shared connection (opened on first use). A broken connection is dropped so
/// the next call reconnects; X errors such as a window that just closed only fail this call.
pub(crate) fn with_x11<T>(f: impl FnOnce(&X11) -> Result<T, ReplyError>) -> Option<T> {
    let mut guard = CONN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = X11::connect();
    }
    match f(guard.as_ref()?) {
        Ok(v) => Some(v),
        Err(ReplyError::ConnectionError(_)) => {
            *guard = None;
            None
        }
        Err(_) => None,
    }
}

impl X11 {
    fn connect() -> Option<Self> {
        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen_num)?.root;
        let atom = |name: &[u8]| -> Option<Atom> {
            Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
        };
        Some(Self {
            client_list: atom(b"_NET_CLIENT_LIST")?,
            net_wm_name: atom(b"_NET_WM_NAME")?,
            utf8_string: atom(b"UTF8_STRING")?,
            active_window: atom(b"_NET_ACTIVE_WINDOW")?,
            conn,
            root,
        })
    }

    fn windows_property(&self, window: Window, property: Atom) -> Result<Vec<Window>, ReplyError> {
        let reply = self
            .conn
            .get_property(false, window, property, AtomEnum::WINDOW, 0, 4096)?
            .reply()?;
        Ok(reply.value32().map(|v| v.collect()).unwrap_or_default())
    }

    pub fn monitors(&self) -> Result<Vec<Monitor>, ReplyError> {
        let reply = self.conn.randr_get_monitors(self.root, true)?.reply()?;
        reply
            .monitors
            .iter()
            .map(|m| {
                let name = self.conn.get_atom_name(m.name)?.reply()?.name;
                let (x, y) = (i32::from(m.x), i32::from(m.y));
                let bounds = (x, y, x + i32::from(m.width), y + i32::from(m.height));
                Ok(Monitor { name: String::from_utf8_lossy(&name).into_owned(), primary: m.primary, bounds, work_area: bounds })
            })
            .collect()
    }

    pub fn active_window(&self) -> Result<Option<Window>, ReplyError> {
        Ok(self
            .windows_property(self.root, self.active_window)?
            .first()
            .copied()
            .filter(|&w| w != x11rb::NONE))
    }

    pub fn title(&self, window: Window) -> Result<String, ReplyError> {
        let utf8 = self
            .conn
            .get_property(false, window, self.net_wm_name, self.utf8_string, 0, 1024)?
            .reply()?;
        let raw = if utf8.value.is_empty() {
            self.conn
                .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)?
                .reply()?
                .value
        } else {
            utf8.value
        };
        Ok(String::from_utf8_lossy(&raw).trim().to_owned())
    }

    /// Position and size if the window is currently viewable (mapped, not minimized).
    pub fn rect(&self, window: Window) -> Result<Option<WinRect>, ReplyError> {
        if self.conn.get_window_attributes(window)?.reply()?.map_state != MapState::VIEWABLE {
            return Ok(None);
        }
        let geo = self.conn.get_geometry(window)?.reply()?;
        let pos = self.conn.translate_coordinates(window, self.root, 0, 0)?.reply()?;
        Ok(Some(WinRect {
            id: window,
            x: i32::from(pos.dst_x),
            y: i32::from(pos.dst_y),
            w: i32::from(geo.width),
            h: i32::from(geo.height),
        }))
    }

    /// The window whose title equals one of `titles` (case-insensitive) and is at least
    /// `min_w` x `min_h`: the focused one if it matches, else the largest.
    pub fn find_by_title(&self, titles: &[&str], min_w: i32, min_h: i32) -> Result<Option<WinRect>, ReplyError> {
        let active = self.active_window()?;
        let mut best: Option<(bool, i64, WinRect)> = None;
        for window in self.windows_property(self.root, self.client_list)? {
            // A window closing mid-scan is not an error for the scan as a whole.
            let Ok(title) = self.title(window) else { continue };
            if !title_matches(&title, titles) {
                continue;
            }
            let Ok(Some(rect)) = self.rect(window) else { continue };
            if rect.w < min_w || rect.h < min_h {
                continue;
            }
            let rank = (active == Some(window), i64::from(rect.w) * i64::from(rect.h));
            if best.as_ref().is_none_or(|b| rank > (b.0, b.1)) {
                best = Some((rank.0, rank.1, rect));
            }
        }
        Ok(best.map(|b| b.2))
    }

    pub fn cursor(&self) -> Result<(i32, i32), ReplyError> {
        let p = self.conn.query_pointer(self.root)?.reply()?;
        Ok((i32::from(p.root_x), i32::from(p.root_y)))
    }

    /// Reads a `w` x `h` block at window-local (`x`, `y`) as tightly packed 32-bit BGRX.
    /// Returns `Ok(None)` for pixel layouts other than little-endian 32 bits per pixel.
    pub fn read_bgrx(&self, window: Window, x: i32, y: i32, w: i32, h: i32) -> Result<Option<Vec<u8>>, ReplyError> {
        let (Ok(x), Ok(y), Ok(w), Ok(h)) =
            (i16::try_from(x), i16::try_from(y), u16::try_from(w), u16::try_from(h))
        else {
            return Ok(None);
        };
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, window, x, y, w, h, !0)?
            .reply()?;
        let setup = self.conn.setup();
        let bpp32 = setup
            .pixmap_formats
            .iter()
            .any(|f| f.depth == reply.depth && f.bits_per_pixel == 32);
        // Z-pixmap rows of 32-bit pixels are always 4*w bytes (no scanline padding beyond 32 bits).
        let ok = bpp32
            && setup.image_byte_order == ImageOrder::LSB_FIRST
            && reply.data.len() == usize::from(w) * usize::from(h) * 4;
        Ok(ok.then_some(reply.data))
    }
}

pub(crate) fn title_matches(title: &str, titles: &[&str]) -> bool {
    !title.is_empty() && titles.iter().any(|t| *t == title || t.to_lowercase() == title.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_match_is_exact_but_case_insensitive() {
        let titles = ["Genshin Impact", "原神"];
        assert!(title_matches("Genshin Impact", &titles));
        assert!(title_matches("genshin impact", &titles));
        assert!(title_matches("原神", &titles));
        assert!(!title_matches("Genshin Impact Interactive Map - Mozilla Firefox", &titles));
        assert!(!title_matches("", &titles));
    }

    #[test]
    fn rect_contains_only_fully_inside_regions() {
        let r = WinRect { id: 1, x: 100, y: 50, w: 1920, h: 1080 };
        assert!(r.contains(100, 50, 1920, 1080));
        assert!(r.contains(120, 60, 300, 300));
        assert!(!r.contains(99, 60, 300, 300));
        assert!(!r.contains(1800, 60, 300, 300));
        assert!(!r.contains(120, 60, 0, 300));
    }
}
