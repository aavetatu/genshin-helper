//! Types shared with the capture interface. Windows Graphics Capture / HDR has no Linux
//! counterpart here; the X11 backend returns `Failed` until it lands.

use gh_core::frame::FrameBuf;

pub enum WgcWindowCaptureOutcome {
    Frame(FrameBuf),
    WarmingUp,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorHdrInfo {
    pub hmonitor: isize,
    pub rect: (i32, i32, i32, i32),
    pub is_hdr: bool,
    pub sdr_white_nits: f32,
}

impl MonitorHdrInfo {
    pub fn contains_region(&self, left: i32, top: i32, width: i32, height: i32) -> bool {
        let (x, y, w, h) = self.rect;
        left >= x && top >= y && left + width <= x + w && top + height <= y + h
    }
}
