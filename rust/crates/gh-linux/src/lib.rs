//! Linux platform integration. Mirrors the module paths of `gh-win32` so consumer crates can
//! alias it (`extern crate gh_linux as gh_win32;`) and keep their call sites unchanged.
//!
//! Backends: X11 through XWayland (window lookup, capture, monitors, hotkey grabs), Hyprland IPC
//! (window focus for Quick-Switch), StatusNotifierItem (tray), PipeWire/Pulse/ALSA players
//! (sounds). The HUD itself is drawn by `gh-hud` as Wayland layer-shell surfaces. Remaining
//! gaps are marked `shortcut:` where they live (e.g. gamepad).
#![cfg(target_os = "linux")]

pub mod audio;
pub mod capture;
pub mod game_settings;
pub mod gamepad;
pub mod hotkey;
pub mod hotkey_conflicts;
mod hotkey_parse;
mod hyprland;
pub mod locale;
pub mod peer_auth;
pub mod runtime;
pub mod switcher;
pub mod sys_info;
pub mod tray;
pub mod wgc_hdr;
pub mod win_ocr;
pub mod wish_cache;
mod x11;

pub use gh_core::traits::{ConflictAdvisor, LocaleProvider, OcrProvider};
