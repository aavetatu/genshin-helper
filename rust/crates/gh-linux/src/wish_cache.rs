//! Wish-history cache discovery.
//!
//! shortcut: the game's webCaches live inside the Wine prefix on Linux; until prefix discovery
//! lands, the cache is reported as not found and the popup asks for the URL instead.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameEdition {
    Global,
    China,
}

impl GameEdition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::China => "china",
        }
    }
    pub fn api_host(self) -> &'static str {
        match self {
            Self::Global => "public-operation-hk4e-sg.hoyoverse.com",
            Self::China => "public-operation-hk4e.mihoyo.com",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WishCacheFileInfo {
    pub edition: GameEdition,
    pub path: PathBuf,
    pub modified_unix_secs: u64,
    pub age_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WishCacheProbe {
    pub game_found: bool,
    pub cache_found: bool,
    pub cache_age_secs: Option<u64>,
    pub edition: Option<GameEdition>,
    pub cache_files: Vec<WishCacheFileInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedWishCandidate {
    pub edition: GameEdition,
    pub api_host: &'static str,
    pub raw_query_pairs: Vec<(String, String)>,
    pub authkey_fingerprint: String,
    pub region_param: Option<String>,
}

pub fn parse_server_hint_edition(_hint: Option<&str>) -> Option<GameEdition> {
    None
}

pub fn region_to_paimon_server(_region: &str) -> Option<&'static str> {
    None
}

pub fn normalize_paimon_server_choice(_raw: Option<&str>) -> Option<&'static str> {
    None
}

pub fn read_cache_data2_bounded(_path: &Path) -> std::io::Result<Vec<u8>> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

pub fn probe_wish_cache(_preferred: Option<GameEdition>) -> WishCacheProbe {
    WishCacheProbe {
        game_found: false,
        cache_found: false,
        cache_age_secs: None,
        edition: None,
        cache_files: Vec::new(),
    }
}

pub fn extract_wish_candidates_from_bytes(
    _bytes: &[u8],
    _default_edition: GameEdition,
) -> Vec<ExtractedWishCandidate> {
    Vec::new()
}
