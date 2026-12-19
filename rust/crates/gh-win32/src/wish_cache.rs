//! Native, zero-PowerShell read-only extractor for Genshin Impact's local
//! `webCaches` wish history (`getGachaLog` / `webview_gacha`) URLs.
//!
//! Security & privacy guarantees:
//! - Reads `data_2` and `output_log.txt` directly into RAM with Windows shared
//!   read access (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`);
//!   never copies cache files to `%TEMP%` or writes any URL/token to disk.
//! - Rejects symlinks/reparse points on target files, rejects UNC paths (`\\`),
//!   and rejects `..` parent traversal segments when parsing log paths.
//! - Never logs or persists raw `authkey` values or wish URLs.
//! - Restricts candidate URL hosts strictly to official HoYoverse / miHoYo
//!   domains and retains only allowlisted gacha query parameters, preserving
//!   exact raw percent-encoding (`%2B`, `%2F`, `%3D`) verbatim.
//!
//! Also compiled into `gh-linux` (via `#[path]`): there the running game is found through
//! `/proc/<pid>/maps` (Wine maps the `.exe` from its Unix path) and files open with `O_NOFOLLOW`.

use gh_core::atomic_io::{ensure_no_reparse_in_path, is_reparse_or_symlink};
use gh_core::sha256::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Read;
#[cfg(windows)]
use std::mem::size_of;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
#[cfg(not(windows))]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
#[cfg(windows)]
use windows::core::PWSTR;

pub const MAX_LOG_READ_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CACHE_DATA2_BYTES: usize = 64 * 1024 * 1024;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const MAX_CANDIDATES: usize = 16;
const MAX_URL_SCAN_BYTES: usize = 8192;
#[cfg(windows)]
const FILE_SHARE_ALL: u32 = 0x0000_0007;

const ALLOWLISTED_QUERY_KEYS: &[&str] = &[
    "authkey_ver",
    "sign_type",
    "auth_appid",
    "init_type",
    "gacha_id",
    "lang",
    "device_type",
    "game_version",
    "plat_type",
    "region",
    "authkey",
    "game_biz",
];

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

/// Parses a popup/user server hint (`"auto"`, `"asia"`, `"america"`, `"europe"`, `"china"`)
/// into a preferred [`GameEdition`] when explicit.
pub fn parse_server_hint_edition(hint: Option<&str>) -> Option<GameEdition> {
    let norm = hint?.trim().to_ascii_lowercase();
    match norm.as_str() {
        "china" | "cn" => Some(GameEdition::China),
        "asia" | "america" | "europe" | "global" | "os" => Some(GameEdition::Global),
        _ => None,
    }
}

/// Maps HoYoverse region codes (`os_asia`, `os_usa`, `os_euro`, `os_cht`, `cn_gf01`, `cn_qd01`)
/// to Paimon.moe server option labels (`Asia`, `America`, `Europe`, `China`).
pub fn region_to_paimon_server(region: &str) -> Option<&'static str> {
    let norm = region.trim().to_ascii_lowercase();
    match norm.as_str() {
        "os_asia" | "os_cht" => Some("Asia"),
        "os_usa" => Some("America"),
        "os_euro" => Some("Europe"),
        "cn_gf01" | "cn_qd01" => Some("China"),
        _ => {
            if norm.starts_with("cn_") {
                Some("China")
            } else if norm.starts_with("os_usa") {
                Some("America")
            } else if norm.starts_with("os_eur") {
                Some("Europe")
            } else if norm.starts_with("os_") {
                Some("Asia")
            } else {
                None
            }
        }
    }
}

/// Normalizes an explicit Paimon.moe server string (`"Asia"`, `"America"`, `"Europe"`, `"China"`).
pub fn normalize_paimon_server_choice(raw: Option<&str>) -> Option<&'static str> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "asia" => Some("Asia"),
        "america" => Some("America"),
        "europe" => Some("Europe"),
        "china" => Some("China"),
        _ => None,
    }
}

fn system_now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn file_modified_unix_secs(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Reads a regular, non-reparse file into memory using Windows shared read flags
/// (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`), bounded by `max_bytes`.
pub fn read_file_shared_bounded(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    if is_unc_like_path(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing UNC/network path",
        ));
    }
    ensure_no_reparse_in_path(path).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string())
    })?;
    let lmeta = fs::symlink_metadata(path)?;
    if is_reparse_or_symlink(&lmeta) || !lmeta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing symlink, reparse point, or non-regular file",
        ));
    }

    #[cfg(windows)]
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    #[cfg(not(windows))]
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)?;

    ensure_no_reparse_in_path(path).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string())
    })?;
    let fmeta = file.metadata()?;
    if is_reparse_or_symlink(&fmeta) || !fmeta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Target changed to symlink, reparse point, or non-regular file",
        ));
    }

    let cap = usize::try_from(fmeta.len())
        .unwrap_or(max_bytes)
        .min(max_bytes);
    let mut buf = Vec::with_capacity(cap.min(4 * 1024 * 1024));
    let mut limited = (&mut file).take(max_bytes as u64);
    limited.read_to_end(&mut buf)?;
    Ok(buf)
}

fn is_unc_like_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let upper = s.to_ascii_uppercase();
    upper.starts_with(r"\\?\UNC\")
        || upper.starts_with(r"\\.\")
        || (s.starts_with(r"\\") && !s.starts_with(r"\\?\"))
        || s.starts_with("//")
}

fn is_safe_local_dir_no_reparse(dir: &Path) -> bool {
    if dir.as_os_str().is_empty()
        || is_unc_like_path(dir)
        || dir.components().any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    if ensure_no_reparse_in_path(dir).is_err() {
        return false;
    }
    fs::symlink_metadata(dir).is_ok_and(|m| !is_reparse_or_symlink(&m) && m.is_dir())
}

#[cfg(windows)]
fn is_trusted_running_genshin_exe(exe_path: &Path) -> bool {
    if is_unc_like_path(exe_path) || ensure_no_reparse_in_path(exe_path).is_err() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(exe_path) else {
        return false;
    };
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return false;
    }
    matches!(
        crate::authenticode::verify_authenticode_signature(exe_path),
        crate::authenticode::AuthenticodeStatus::Valid { signer_subject }
            if crate::game_settings::is_trusted_genshin_publisher(&signer_subject)
    )
}

/// Reads a `data_2` cache file directly into memory using shared read flags, bounded to 64 MiB.
pub fn read_cache_data2_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    read_file_shared_bounded(path, MAX_CACHE_DATA2_BYTES)
}

/// Validates and extracts a Windows drive-letter game data directory (`GenshinImpact_Data` or
/// `YuanShen_Data`) from `output_log.txt` contents, rejecting UNC paths and `..` traversal.
pub fn parse_data_dir_from_log_text(text: &str) -> Option<(GameEdition, PathBuf)> {
    const SUFFIXES: &[(&str, GameEdition)] = &[
        ("GenshinImpact_Data", GameEdition::Global),
        ("YuanShen_Data", GameEdition::China),
    ];

    for line in text.lines() {
        for &(suffix, edition) in SUFFIXES {
            let Some(suffix_pos) = line.find(suffix) else {
                continue;
            };
            let end_idx = suffix_pos + suffix.len();
            // Ensure suffix ends at path boundary or whitespace/quote/end-of-line.
            if let Some(next_ch) = line[end_idx..].chars().next()
                && !matches!(next_ch, '/' | '\\' | '"' | '\'' | ')' | ' ' | '\t' | '\r' | '\n')
            {
                continue;
            }
            // Scan backwards for `<DriveLetter>:/` or `<DriveLetter>:\`.
            let prefix_slice = &line[..suffix_pos];
            let bytes = prefix_slice.as_bytes();
            let mut found_start: Option<usize> = None;
            let mut i = prefix_slice.len().saturating_sub(2);
            loop {
                if i + 2 < bytes.len()
                    && bytes[i].is_ascii_alphabetic()
                    && bytes[i + 1] == b':'
                    && (bytes[i + 2] == b'/' || bytes[i + 2] == b'\\')
                {
                    // Reject if preceded by backslash/UNC prefix or drive confusion (`\\?` or similar).
                    let prev_ok = i == 0
                        || matches!(
                            bytes[i - 1],
                            b' ' | b'\t' | b'"' | b'\'' | b'(' | b'=' | b'[' | b'>' | b';'
                        );
                    if prev_ok {
                        found_start = Some(i);
                        break;
                    }
                }
                if i == 0 {
                    break;
                }
                i -= 1;
            }
            let Some(start) = found_start else {
                continue;
            };
            let raw_path = &line[start..end_idx];
            if raw_path.starts_with(r"\\") || raw_path.starts_with("//") {
                continue;
            }
            let normalized = raw_path.replace('/', "\\");
            let p = PathBuf::from(&normalized);
            if p.components().any(|c| matches!(c, Component::ParentDir)) {
                continue;
            }
            let Some(leaf) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if leaf != suffix {
                continue;
            }
            return Some((edition, p));
        }
    }
    None
}

/// Linux: the game runs under Wine, which memory-maps the `.exe` from its Unix path, so
/// `/proc/<pid>/maps` of our own processes names the install folder. There is no Authenticode
/// check; the extracted URL is still restricted to official HoYoverse hosts.
#[cfg(not(windows))]
fn find_running_genshin_data_dirs() -> Vec<(GameEdition, PathBuf)> {
    let mut out = Vec::new();
    let Ok(procs) = fs::read_dir("/proc") else {
        return out;
    };
    for entry in procs.flatten() {
        if !entry.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        // Other users' maps are unreadable, which keeps the scan to our own processes.
        let Ok(maps) = fs::read_to_string(entry.path().join("maps")) else {
            continue;
        };
        for exe_path in maps.lines().filter_map(|l| l.find('/').map(|i| Path::new(&l[i..]))) {
            let target = match exe_path.file_name().and_then(|n| n.to_str()).map(str::to_ascii_lowercase) {
                Some(n) if n == "genshinimpact.exe" => (GameEdition::Global, "GenshinImpact_Data"),
                Some(n) if n == "yuanshen.exe" => (GameEdition::China, "YuanShen_Data"),
                _ => continue,
            };
            if let Some(data_dir) = exe_path.parent().map(|p| p.join(target.1))
                && is_safe_local_dir_no_reparse(&data_dir)
                && !out.iter().any(|(_, d)| *d == data_dir)
            {
                out.push((target.0, data_dir));
            }
        }
    }
    out
}

#[cfg(windows)]
fn find_running_genshin_data_dirs() -> Vec<(GameEdition, PathBuf)> {
    let mut out = Vec::new();
    // SAFETY: Snapshot of current system processes, always closed before returning.
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return out;
    };
    if snap == INVALID_HANDLE_VALUE || snap.is_invalid() {
        return out;
    }

    let mut pe = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `pe.dwSize` initialized to `size_of::<PROCESSENTRY32W>()`.
    if unsafe { Process32FirstW(snap, &mut pe).is_ok() } {
        loop {
            let end = pe
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(pe.szExeFile.len());
            let exe_name = String::from_utf16_lossy(&pe.szExeFile[..end])
                .trim()
                .to_ascii_lowercase();
            let target_info = if exe_name == "genshinimpact.exe" {
                Some((GameEdition::Global, "GenshinImpact_Data"))
            } else if exe_name == "yuanshen.exe" {
                Some((GameEdition::China, "YuanShen_Data"))
            } else {
                None
            };

            if let Some((edition, data_folder)) = target_info {
                // SAFETY: Read-only limited process query closed immediately below.
                if let Ok(h_proc) =
                    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32ProcessID) }
                {
                    let mut buf = [0u16; 520];
                    let mut len = buf.len() as u32;
                    // SAFETY: `buf` has capacity `len`.
                    let ok = unsafe {
                        QueryFullProcessImageNameW(
                            h_proc,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut len,
                        )
                    };
                    // SAFETY: Closing opened process handle.
                    unsafe {
                        let _ = CloseHandle(h_proc);
                    }
                    if ok.is_ok() && len > 0 {
                        let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
                        let exe_path = PathBuf::from(full);
                        if is_trusted_running_genshin_exe(&exe_path)
                            && let Some(parent) = exe_path.parent()
                        {
                            let data_dir = parent.join(data_folder);
                            if is_safe_local_dir_no_reparse(&data_dir) {
                                out.push((edition, data_dir));
                            }
                        }
                    }
                }
            }

            // SAFETY: Advancing process snapshot iteration.
            if unsafe { Process32NextW(snap, &mut pe).is_err() } {
                break;
            }
        }
    }

    // SAFETY: Closing Toolhelp32 snapshot handle.
    unsafe {
        let _ = CloseHandle(snap);
    }
    out
}

fn push_unique_data_dir(
    out: &mut Vec<(GameEdition, PathBuf)>,
    seen_canon: &mut HashSet<String>,
    edition: GameEdition,
    dir: PathBuf,
) {
    if !is_safe_local_dir_no_reparse(&dir) {
        return;
    }
    let Ok(canon) = fs::canonicalize(&dir) else {
        return;
    };
    if is_unc_like_path(&canon) {
        return;
    }
    let key = canon.to_string_lossy().to_ascii_lowercase();
    if seen_canon.insert(key) {
        out.push((edition, dir));
    }
}

/// Discovers local Genshin Impact data directories (`GenshinImpact_Data`, `YuanShen_Data`)
/// from running processes, HoYoPlay HKCU registry entries, and `output_log.txt`.
pub fn discover_game_data_dirs(preferred: Option<GameEdition>) -> Vec<(GameEdition, PathBuf)> {
    let mut raw_dirs = Vec::new();
    let mut seen = HashSet::new();

    // 1. Running game processes
    for (ed, dir) in find_running_genshin_data_dirs() {
        push_unique_data_dir(&mut raw_dirs, &mut seen, ed, dir);
    }

    // 2. HoYoPlay HKCU registry paths
    // shortcut: on Linux only a running game is found; reading the Wine prefix's registry
    // (user.reg) would also cover a closed game, if that turns out to be needed.
    #[cfg(windows)]
    for (is_china, install_dir) in crate::game_settings::find_all_genshin_install_dirs() {
        if is_china {
            push_unique_data_dir(
                &mut raw_dirs,
                &mut seen,
                GameEdition::China,
                install_dir.join("YuanShen_Data"),
            );
            push_unique_data_dir(
                &mut raw_dirs,
                &mut seen,
                GameEdition::Global,
                install_dir.join("GenshinImpact_Data"),
            );
        } else {
            push_unique_data_dir(
                &mut raw_dirs,
                &mut seen,
                GameEdition::Global,
                install_dir.join("GenshinImpact_Data"),
            );
            push_unique_data_dir(
                &mut raw_dirs,
                &mut seen,
                GameEdition::China,
                install_dir.join("YuanShen_Data"),
            );
        }
    }

    // 3. Unity output_log.txt under %USERPROFILE%\AppData\LocalLow\miHoYo\...
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let local_low = PathBuf::from(home).join("AppData").join("LocalLow").join("miHoYo");
        let cn_folder: String = ['\u{539f}', '\u{795e}'].into_iter().collect();
        let log_candidates = [
            (GameEdition::Global, local_low.join("Genshin Impact").join("output_log.txt")),
            (GameEdition::Global, local_low.join("Genshin Impact").join("output_log.txt.last")),
            (GameEdition::China, local_low.join(&cn_folder).join("output_log.txt")),
            (GameEdition::China, local_low.join(&cn_folder).join("output_log.txt.last")),
        ];
        for (default_ed, log_path) in log_candidates {
            if let Ok(bytes) = read_file_shared_bounded(&log_path, MAX_LOG_READ_BYTES) {
                let text = String::from_utf8_lossy(&bytes);
                if let Some((parsed_ed, parsed_dir)) = parse_data_dir_from_log_text(&text) {
                    let ed = if parsed_dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n == "YuanShen_Data")
                    {
                        GameEdition::China
                    } else {
                        let _ = default_ed;
                        parsed_ed
                    };
                    push_unique_data_dir(&mut raw_dirs, &mut seen, ed, parsed_dir);
                }
            }
        }
    }

    if let Some(pref) = preferred {
        raw_dirs.sort_by_key(|(ed, _)| if *ed == pref { 0u8 } else { 1u8 });
    }
    raw_dirs
}

fn parse_version_dir_tuple(name: &str) -> Vec<u64> {
    name.split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Enumerates `<data_dir>/webCaches/*/Cache/Cache_Data/data_2` files sorted newest-first
/// by `(modified_unix_secs DESC, semver_tuple DESC)`.
pub fn find_webcache_data2_files(data_dir: &Path, edition: GameEdition) -> Vec<WishCacheFileInfo> {
    if !is_safe_local_dir_no_reparse(data_dir) {
        return Vec::new();
    }
    let webcaches = data_dir.join("webCaches");
    if !is_safe_local_dir_no_reparse(&webcaches) {
        return Vec::new();
    }

    let now = system_now_unix_secs();
    let mut entries: Vec<(u64, Vec<u64>, WishCacheFileInfo)> = Vec::new();

    if let Ok(rd) = fs::read_dir(&webcaches) {
        for entry in rd.flatten() {
            let ver_path = entry.path();
            if !is_safe_local_dir_no_reparse(&ver_path) {
                continue;
            }
            let cache_dir = ver_path.join("Cache");
            let cache_data_dir = cache_dir.join("Cache_Data");
            if !is_safe_local_dir_no_reparse(&cache_dir)
                || !is_safe_local_dir_no_reparse(&cache_data_dir)
            {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            let candidate = cache_data_dir.join("data_2");
            if let Ok(meta) = fs::symlink_metadata(&candidate)
                && !is_reparse_or_symlink(&meta)
                && meta.is_file()
            {
                let mtime = file_modified_unix_secs(&meta);
                let age_secs = now.saturating_sub(mtime);
                entries.push((
                    mtime,
                    parse_version_dir_tuple(&dir_name),
                    WishCacheFileInfo {
                        edition,
                        path: candidate,
                        modified_unix_secs: mtime,
                        age_secs,
                    },
                ));
            }
        }
    }

    let direct_cache = webcaches.join("Cache");
    let direct_cache_data = direct_cache.join("Cache_Data");
    let direct = direct_cache_data.join("data_2");
    if is_safe_local_dir_no_reparse(&direct_cache)
        && is_safe_local_dir_no_reparse(&direct_cache_data)
        && let Ok(meta) = fs::symlink_metadata(&direct)
        && !is_reparse_or_symlink(&meta)
        && meta.is_file()
    {
        let mtime = file_modified_unix_secs(&meta);
        entries.push((
            mtime,
            vec![0],
            WishCacheFileInfo {
                edition,
                path: direct,
                modified_unix_secs: mtime,
                age_secs: now.saturating_sub(mtime),
            },
        ));
    }

    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    entries.into_iter().map(|(_, _, info)| info).collect()
}

/// Probes whether Genshin Impact and its `webCaches/.../data_2` cache files exist on disk
/// without reading any cache bytes or touching network APIs.
pub fn probe_wish_cache(preferred: Option<GameEdition>) -> WishCacheProbe {
    let data_dirs = discover_game_data_dirs(preferred);
    let game_found = !data_dirs.is_empty();
    let mut cache_files = Vec::new();
    for (edition, data_dir) in &data_dirs {
        cache_files.extend(find_webcache_data2_files(data_dir, *edition));
    }
    cache_files.sort_by(|a, b| {
        let pref_a = preferred.is_some_and(|p| p == a.edition);
        let pref_b = preferred.is_some_and(|p| p == b.edition);
        pref_b
            .cmp(&pref_a)
            .then_with(|| b.modified_unix_secs.cmp(&a.modified_unix_secs))
    });

    let newest = cache_files.first();
    WishCacheProbe {
        game_found,
        cache_found: !cache_files.is_empty(),
        cache_age_secs: newest.map(|f| f.age_secs),
        edition: newest
            .map(|f| f.edition)
            .or_else(|| data_dirs.first().map(|(e, _)| *e)),
        cache_files,
    }
}

/// Strict domain allowlist: allows only official HoYoverse / miHoYo domains without
/// userinfo (`@`), ports (`:`), whitespace, or trailing suffix tricks.
pub fn is_official_hoyoverse_gacha_host(host: &str) -> bool {
    if host.is_empty()
        || !host.is_ascii()
        || host.bytes().any(|b| {
            b.is_ascii_whitespace()
                || b < 0x20
                || b == 0x7f
                || matches!(b, b'@' | b':' | b'/' | b'\\' | b'?' | b'#')
        })
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    let labels_valid = lower
        .split('.')
        .all(|lbl| !lbl.is_empty() && lbl.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if !labels_valid {
        return false;
    }
    lower == "hoyoverse.com"
        || lower.ends_with(".hoyoverse.com")
        || lower == "mihoyo.com"
        || lower.ends_with(".mihoyo.com")
}

fn is_url_query_safe_value(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 4096
        && raw.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'%' | b'+' | b'/' | b'=')
        })
}

fn try_parse_wish_candidate(
    raw_url: &str,
    default_edition: GameEdition,
) -> Option<(String, ExtractedWishCandidate)> {
    let rest = raw_url.strip_prefix("https://")?;
    let slash_pos = rest.find('/')?;
    let authority = &rest[..slash_pos];
    if !is_official_hoyoverse_gacha_host(authority) {
        return None;
    }

    let path_and_query = &rest[slash_pos..];
    let without_frag = path_and_query.split('#').next().unwrap_or(path_and_query);
    let (path, query) = without_frag.split_once('?')?;

    let path_lower = path.to_ascii_lowercase();
    let has_gacha_path = path_lower.contains("gacha") || path_lower.contains("getgachalog");

    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut authkey_raw: Option<&str> = None;
    let mut auth_appid_val: Option<&str> = None;
    let mut region_param: Option<String> = None;
    let mut game_biz_val: Option<String> = None;

    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        let Some((k_raw, v_raw)) = part.split_once('=') else {
            continue;
        };
        let k_lower = k_raw.to_ascii_lowercase();
        if k_lower == "authkey" {
            if v_raw.len() < 16 || !is_url_query_safe_value(v_raw) {
                return None;
            }
            authkey_raw = Some(v_raw);
        } else if k_lower == "auth_appid" {
            auth_appid_val = Some(v_raw);
        } else if k_lower == "region" && !v_raw.is_empty() {
            region_param = Some(v_raw.to_owned());
        } else if k_lower == "game_biz" && !v_raw.is_empty() {
            game_biz_val = Some(v_raw.to_ascii_lowercase());
        }

        if ALLOWLISTED_QUERY_KEYS.contains(&k_lower.as_str())
            && is_url_query_safe_value(v_raw)
            && seen_keys.insert(k_lower.clone())
        {
            pairs.push((k_lower, v_raw.to_owned()));
        }
    }

    let authkey = authkey_raw?;
    let is_webview_gacha = auth_appid_val.is_some_and(|v| v.eq_ignore_ascii_case("webview_gacha"));
    if !is_webview_gacha && !has_gacha_path {
        return None;
    }

    let is_cn = region_param
        .as_deref()
        .is_some_and(|r| r.to_ascii_lowercase().starts_with("cn_"))
        || game_biz_val.as_deref() == Some("hk4e_cn")
        || (default_edition == GameEdition::China
            && game_biz_val.as_deref() != Some("hk4e_global"));
    let edition = if is_cn {
        GameEdition::China
    } else {
        GameEdition::Global
    };

    let fingerprint = sha256_hex(authkey.as_bytes());
    Some((
        authkey.to_owned(),
        ExtractedWishCandidate {
            edition,
            api_host: edition.api_host(),
            raw_query_pairs: pairs,
            authkey_fingerprint: fingerprint,
            region_param,
        },
    ))
}

/// Scans raw binary Chromium `data_2` cache bytes for official HoYoverse `webview_gacha` /
/// `getGachaLog` URLs, returning deduplicated sanitized candidates in **newest-first** order.
pub fn extract_wish_candidates_from_bytes(
    bytes: &[u8],
    default_edition: GameEdition,
) -> Vec<ExtractedWishCandidate> {
    const NEEDLE: &[u8] = b"https://";
    let mut found_in_order: Vec<(String, ExtractedWishCandidate)> = Vec::new();

    let mut pos = 0usize;
    while pos + NEEDLE.len() <= bytes.len() {
        let Some(rel) = bytes[pos..].windows(NEEDLE.len()).position(|w| w == NEEDLE) else {
            break;
        };
        let start = pos + rel;
        let scan_end = (start + MAX_URL_SCAN_BYTES).min(bytes.len());
        let mut end = start;
        while end < scan_end {
            let b = bytes[end];
            if b <= 0x20 || b >= 0x7f || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'\\' | b'|') {
                break;
            }
            end += 1;
        }
        if let Ok(raw_url) = std::str::from_utf8(&bytes[start..end])
            && let Some(parsed) = try_parse_wish_candidate(raw_url, default_edition)
        {
            found_in_order.push(parsed);
        }
        pos = start + NEEDLE.len();
    }

    // Iterate backwards so later entries in the append-only cache file win as newest-first.
    let mut seen_authkeys: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for (authkey, cand) in found_in_order.into_iter().rev() {
        if seen_authkeys.insert(authkey) {
            out.push(cand);
            if out.len() >= MAX_CANDIDATES {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("gh_wish_cache_{tag}_{}_{ns}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extract_preserves_encoded_authkey_and_orders_newest_first() {
        let old_url = "https://gs.hoyoverse.com/genshin/event/e20190909gacha-v3/index.html?authkey_ver=1&sign_type=2&auth_appid=webview_gacha&lang=en&authkey=OLDKEY111111111111%2B%2F%3D&game_biz=hk4e_global";
        let dup_url = "https://gs.hoyoverse.com/genshin/event/e20190909gacha-v3/index.html?authkey_ver=1&sign_type=2&auth_appid=webview_gacha&lang=en&authkey=NEWKEY222222222222%2B%2F%3D&region=os_asia&game_biz=hk4e_global&sneaky_param=dropme";
        let mut blob = Vec::new();
        blob.extend_from_slice(b"\x00\x011/0/");
        blob.extend_from_slice(old_url.as_bytes());
        blob.extend_from_slice(b"\x00junk\x001/0/");
        blob.extend_from_slice(dup_url.as_bytes());
        blob.extend_from_slice(b"\x001/0/");
        blob.extend_from_slice(old_url.as_bytes()); // older key appears again? newest occurrence order
        blob.extend_from_slice(b"\x00");

        let cands = extract_wish_candidates_from_bytes(&blob, GameEdition::Global);
        assert_eq!(cands.len(), 2);
        // Latest occurrence in stream is OLDKEY, followed by NEWKEY.
        assert_eq!(cands[0].authkey_fingerprint, sha256_hex(b"OLDKEY111111111111%2B%2F%3D"));
        assert_eq!(cands[1].authkey_fingerprint, sha256_hex(b"NEWKEY222222222222%2B%2F%3D"));

        let new_cand = &cands[1];
        assert_eq!(new_cand.edition, GameEdition::Global);
        assert_eq!(new_cand.api_host, "public-operation-hk4e-sg.hoyoverse.com");
        assert_eq!(new_cand.region_param.as_deref(), Some("os_asia"));
        assert!(
            new_cand
                .raw_query_pairs
                .iter()
                .any(|(k, v)| k == "authkey" && v == "NEWKEY222222222222%2B%2F%3D")
        );
        assert!(
            !new_cand
                .raw_query_pairs
                .iter()
                .any(|(k, _)| k == "sneaky_param"),
            "non-allowlisted query keys must be stripped"
        );
    }

    #[test]
    fn extract_rejects_ssrf_hosts_and_non_gacha_urls() {
        let evil_1 = b"https://evil.com/gacha_info/api/getGachaLog?auth_appid=webview_gacha&authkey=AAAAAAAAAAAAAAAAAAAA";
        let evil_2 = b"https://evil.com@public-operation-hk4e-sg.hoyoverse.com/getGachaLog?auth_appid=webview_gacha&authkey=BBBBBBBBBBBBBBBBBBBB";
        let evil_3 = b"https://public-operation-hk4e-sg.hoyoverse.com:8443/getGachaLog?auth_appid=webview_gacha&authkey=CCCCCCCCCCCCCCCCCCCC";
        let evil_4 = b"https://not-hoyoverse.com/getGachaLog?auth_appid=webview_gacha&authkey=DDDDDDDDDDDDDDDDDDDD";
        let non_gacha = b"https://act.hoyoverse.com/ys/event/check-in?authkey=EEEEEEEEEEEEEEEEEEEE";

        let mut blob = Vec::new();
        for item in [&evil_1[..], &evil_2[..], &evil_3[..], &evil_4[..], &non_gacha[..]] {
            blob.extend_from_slice(item);
            blob.push(0);
        }
        let cands = extract_wish_candidates_from_bytes(&blob, GameEdition::Global);
        assert!(cands.is_empty(), "all SSRF / non-gacha URLs must be rejected");
    }

    // Drive-letter paths only parse as absolute on Windows; Linux never reads output_log.txt.
    #[cfg(windows)]
    #[test]
    fn log_parser_accepts_drive_paths_and_rejects_unc_and_traversal() {
        let valid_log = "Loading from D:/Games/Genshin Impact/Genshin Impact Game/GenshinImpact_Data/Managed\n";
        let parsed = parse_data_dir_from_log_text(valid_log).expect("valid global path");
        assert_eq!(parsed.0, GameEdition::Global);
        assert_eq!(
            parsed.1,
            PathBuf::from(r"D:\Games\Genshin Impact\Genshin Impact Game\GenshinImpact_Data")
        );

        let valid_cn = r"Init C:\MiHoYo\YuanShen\YuanShen_Data\level0";
        let parsed_cn = parse_data_dir_from_log_text(valid_cn).expect("valid cn path");
        assert_eq!(parsed_cn.0, GameEdition::China);

        let unc_log = r"\\attacker-server\share\GenshinImpact_Data\data";
        assert!(parse_data_dir_from_log_text(unc_log).is_none());

        let traversal_log = r"D:\Games\..\Evil\GenshinImpact_Data\foo";
        assert!(parse_data_dir_from_log_text(traversal_log).is_none());
    }

    #[test]
    fn webcache_sorting_prefers_newest_mtime_then_semver() {
        let root = unique_tmp_dir("sort");
        let v_old = root.join("webCaches").join("2.20.0.0").join("Cache").join("Cache_Data");
        let v_new = root.join("webCaches").join("2.26.0.0").join("Cache").join("Cache_Data");
        fs::create_dir_all(&v_old).unwrap();
        fs::create_dir_all(&v_new).unwrap();
        fs::write(v_old.join("data_2"), b"old").unwrap();
        fs::write(v_new.join("data_2"), b"new").unwrap();

        let files = find_webcache_data2_files(&root, GameEdition::Global);
        assert_eq!(files.len(), 2);
        assert!(files[0].path.to_string_lossy().contains("2.26.0.0"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn region_mapping_covers_all_servers() {
        assert_eq!(region_to_paimon_server("os_asia"), Some("Asia"));
        assert_eq!(region_to_paimon_server("os_cht"), Some("Asia"));
        assert_eq!(region_to_paimon_server("os_usa"), Some("America"));
        assert_eq!(region_to_paimon_server("os_euro"), Some("Europe"));
        assert_eq!(region_to_paimon_server("cn_gf01"), Some("China"));
        assert_eq!(region_to_paimon_server("cn_qd01"), Some("China"));
        assert_eq!(parse_server_hint_edition(Some("China")), Some(GameEdition::China));
        assert_eq!(parse_server_hint_edition(Some("Asia")), Some(GameEdition::Global));
        assert_eq!(parse_server_hint_edition(Some("auto")), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn bounded_read_and_dir_checks_refuse_symlinks() {
        let root = unique_tmp_dir("symlink_guard");
        let real = root.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("data_2"), b"x").unwrap();
        std::os::unix::fs::symlink(&real, root.join("link")).unwrap();
        std::os::unix::fs::symlink(real.join("data_2"), root.join("file_link")).unwrap();
        assert!(read_file_shared_bounded(&real.join("data_2"), 16).is_ok());
        assert!(read_file_shared_bounded(&root.join("link").join("data_2"), 16).is_err());
        assert!(read_file_shared_bounded(&root.join("file_link"), 16).is_err());
        assert!(is_safe_local_dir_no_reparse(&real));
        assert!(!is_safe_local_dir_no_reparse(&root.join("link")));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn wish_cache_rejects_unc_unsigned_exe_and_ancestor_junctions() {
        assert!(is_unc_like_path(Path::new(r"\\attacker\share\data_2")));
        assert!(is_unc_like_path(Path::new(r"\\?\UNC\server\share\data_2")));
        assert!(!is_safe_local_dir_no_reparse(Path::new(
            r"\\attacker\share\GenshinImpact_Data"
        )));

        let root = unique_tmp_dir("reparse_guard");
        let target_dir = root.join("protected_target");
        fs::create_dir_all(&target_dir).unwrap();
        let target_file = target_dir.join("data_2");
        fs::write(&target_file, b"https://public-operation-hk4e-sg.hoyoverse.com/gacha_info/api/getGachaLog?authkey=x").unwrap();

        let fake_exe = root.join("GenshinImpact.exe");
        fs::write(&fake_exe, b"MZ-unsigned").unwrap();
        assert!(!is_trusted_running_genshin_exe(&fake_exe));

        // Create an NTFS directory junction inside a test data dir and verify both enumeration
        // and bounded file reads refuse traversing it.
        let data_dir = root.join("GenshinImpact_Data");
        let cache_parent = data_dir.join("webCaches").join("1.0.0.0").join("Cache");
        fs::create_dir_all(&cache_parent).unwrap();
        let junction_path = cache_parent.join("Cache_Data");
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction_path)
            .arg(&target_dir)
            .output()
            .expect("invoke cmd mklink /J");
        assert!(status.status.success(), "mklink /J failed: {status:?}");

        assert!(find_webcache_data2_files(&data_dir, GameEdition::Global).is_empty());
        let err = read_file_shared_bounded(&junction_path.join("data_2"), 1024)
            .expect_err("ancestor junction read must fail closed");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

        let _ = fs::remove_dir(&junction_path);
        let _ = fs::remove_dir_all(&root);
    }
}
