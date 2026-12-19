//! Linux platform integration. Mirrors the module paths of `gh-win32` so consumer crates can
//! alias it (`extern crate gh_linux as gh_win32;`) and keep their call sites unchanged.
//!
//! Modules marked `shortcut:` are inert placeholders until their Linux backend lands
//! (X11 capture/window finding, layer-shell HUD, XGrabKey hotkeys, tray, audio).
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
