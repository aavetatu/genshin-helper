//! Loopback peer identity from `/proc/<pid>`: same-uid check, exe path, start time.
//!
//! Linux has no integrity levels or AppContainers, and this app never runs as root, so those
//! verdict fields are always false; the meaningful check is `same_user_sid` (same uid).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackPeerInfo {
    pub pid: u32,
    pub same_user_sid: bool,
    pub is_app_container: bool,
    pub is_low_integrity: bool,
    pub is_elevated: bool,
    pub exe_path: Option<PathBuf>,
    pub creation_time_100ns: Option<u64>,
}

fn status_uid(pid: &str) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|l| l.starts_with("Uid:"))?;
    line.split_whitespace().nth(2)?.parse().ok()
}

/// Process start time in clock ticks since boot (field 22 of `/proc/<pid>/stat`). Used only as
/// an opaque identity token to detect PID reuse, like the Windows creation time.
pub fn query_process_creation_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `comm` may contain spaces or ')', so parse after the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

pub fn inspect_process_identity(pid: u32) -> Option<LoopbackPeerInfo> {
    let peer_uid = status_uid(&pid.to_string())?;
    let self_uid = status_uid("self")?;
    Some(LoopbackPeerInfo {
        pid,
        same_user_sid: peer_uid == self_uid,
        is_app_container: false,
        is_low_integrity: false,
        is_elevated: peer_uid == 0,
        exe_path: std::fs::read_link(format!("/proc/{pid}/exe")).ok(),
        creation_time_100ns: query_process_creation_time(pid),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_own_process() {
        let pid = std::process::id();
        let info = inspect_process_identity(pid).expect("own /proc entry");
        assert!(info.same_user_sid);
        assert_eq!(info.exe_path, std::env::current_exe().ok());
        assert_eq!(info.creation_time_100ns, query_process_creation_time(pid));
        assert!(info.creation_time_100ns.is_some());
    }
}
