//! Audio feedback chimes: the Windows module's synthesis and worker, with WAV playback piped to
//! `pw-play` (see the `cfg(not(windows))` sink there).

#[path = "../../gh-win32/src/audio.rs"]
mod shared;

pub use shared::*;
