//! Dev-only deterministic replay harness and diagnostic importer (`gh-sim`).

// Linux provides the gh-win32 module paths from gh-linux, so `gh_win32::...` resolves on both.
#[cfg(target_os = "linux")]
extern crate gh_linux as gh_win32;

pub mod capturer;
pub mod compact;
pub mod compositor;
pub mod frame_cache;
pub mod frames;
pub mod import_diag;
pub mod ocr_cache;
pub mod qa;
pub mod qa_cache;
pub mod replay;
pub mod scenario;
pub mod timeline;
pub mod truth_oracle;
pub mod verified_gt;
pub mod video;
pub mod web_bench;
