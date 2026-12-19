//! Process runtime helpers: single-instance lock (flock on a runtime-dir file) and env flags.

use std::fs::File;
use std::path::PathBuf;
use std::time::Duration;

pub const DESKTOP_SANDBOX_ENV: &str = "GH_DESKTOP_SANDBOX";
pub const AUDIO_MUTE_ENV: &str = "GH_MUTE_AUDIO";

fn truthy(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

pub fn desktop_sandbox_flag(raw: Option<&str>) -> bool {
    truthy(raw)
}

pub fn is_desktop_sandbox_env() -> bool {
    desktop_sandbox_flag(std::env::var(DESKTOP_SANDBOX_ENV).ok().as_deref())
}

pub fn audio_muted_flag(sandbox_raw: Option<&str>, mute_raw: Option<&str>) -> bool {
    truthy(sandbox_raw) || truthy(mute_raw)
}

pub fn is_audio_muted_env() -> bool {
    audio_muted_flag(
        std::env::var(DESKTOP_SANDBOX_ENV).ok().as_deref(),
        std::env::var(AUDIO_MUTE_ENV).ok().as_deref(),
    )
}

/// Windows needs a high-resolution timer period; Linux timers are already fine-grained.
#[derive(Debug, Default)]
pub struct HighResTimer {
    active: bool,
}

impl HighResTimer {
    pub const fn new() -> Self {
        Self { active: false }
    }
    pub const fn is_active(&self) -> bool {
        self.active
    }
    pub fn set(&mut self, on: bool) {
        self.active = on;
    }
}

fn lock_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// Single-instance guard: an exclusive `flock` on `$XDG_RUNTIME_DIR/<name>.lock`, released by the
/// kernel when the process exits, so a crash never leaves a stale lock.
#[derive(Debug)]
pub struct SingleInstanceMutex {
    _file: File,
    name: String,
}

impl SingleInstanceMutex {
    pub fn try_acquire(name: &str) -> std::io::Result<Option<Self>> {
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let file = File::create(lock_dir().join(format!("{safe}.lock")))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file, name: name.to_owned() })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }

    pub fn acquire_with_takeover<F>(
        name: &str,
        retry_delay: Duration,
        mut on_contended_first: F,
    ) -> std::io::Result<Option<Self>>
    where
        F: FnMut(),
    {
        if let Some(m) = Self::try_acquire(name)? {
            return Ok(Some(m));
        }
        on_contended_first();
        std::thread::sleep(retry_delay);
        Self::try_acquire(name)
    }

    pub fn acquire_for_port(port: u16) -> std::io::Result<Option<Self>> {
        Self::try_acquire(&format!("genshin-helper-{port}"))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn is_primary(&self) -> bool {
        true
    }
}

/// Local wall-clock time with the same field names as Win32 `SYSTEMTIME`, so formatting code
/// shared with Windows stays identical.
#[allow(non_snake_case)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalSystemTime {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}

/// Current local time (honours `TZ` and `/etc/localtime` via `localtime_r`).
pub fn get_local_time() -> LocalSystemTime {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = libc::time_t::try_from(now.as_secs()).unwrap_or(0);
    // SAFETY: `localtime_r` writes into the zero-initialised `tm` we own; both pointers are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    let field = |v: libc::c_int| u16::try_from(v).unwrap_or(0);
    if !ok {
        return LocalSystemTime { wYear: 1970, wMonth: 1, wDay: 1, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
    }
    LocalSystemTime {
        wYear: field(tm.tm_year + 1900),
        wMonth: field(tm.tm_mon + 1),
        wDay: field(tm.tm_mday),
        wHour: field(tm.tm_hour),
        wMinute: field(tm.tm_min),
        wSecond: field(tm.tm_sec),
        wMilliseconds: u16::try_from(now.subsec_millis()).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_fields_are_in_range() {
        let t = get_local_time();
        assert!(t.wYear >= 2024 && (1..=12).contains(&t.wMonth) && (1..=31).contains(&t.wDay));
        assert!(t.wHour < 24 && t.wMinute < 60 && t.wSecond <= 60 && t.wMilliseconds < 1000);
    }

    #[test]
    fn second_acquire_is_refused_until_first_drops() {
        let name = format!("gh-linux-test-{}", std::process::id());
        let first = SingleInstanceMutex::try_acquire(&name).unwrap().expect("first wins");
        assert!(SingleInstanceMutex::try_acquire(&name).unwrap().is_none());
        drop(first);
        assert!(SingleInstanceMutex::try_acquire(&name).unwrap().is_some());
    }
}
