//! Linux loopback socket ownership from `/proc/net/tcp{,6}` (Windows uses `GetExtendedTcpTable`).
//!
//! `sync_server` resolves which process opened a client connection, and the native host checks
//! who is listening on the sync port. A socket owned by another uid returns `None` so callers
//! fail closed; otherwise the owning PID is found among our own processes' fds.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const TCP_ESTABLISHED: &str = "01";
const TCP_LISTEN: &str = "0A";

#[derive(Debug, PartialEq, Eq)]
struct TcpRow {
    local: SocketAddr,
    remote: SocketAddr,
    state: String,
    uid: u32,
    inode: u64,
}

fn parse_hex_addr(raw: &str) -> Option<SocketAddr> {
    let (ip_hex, port_hex) = raw.split_once(':')?;
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    // The kernel prints each raw 32-bit word with `%08X`, so words are in host byte order.
    let word = |i: usize| -> Option<[u8; 4]> {
        Some(u32::from_str_radix(ip_hex.get(i * 8..i * 8 + 8)?, 16).ok()?.to_ne_bytes())
    };
    let ip = match ip_hex.len() {
        8 => IpAddr::V4(Ipv4Addr::from(word(0)?)),
        32 => {
            let mut octets = [0u8; 16];
            for i in 0..4 {
                octets[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

fn parse_tcp_row(line: &str) -> Option<TcpRow> {
    let f: Vec<&str> = line.split_whitespace().collect();
    // sl local rem st tx:rx tr:when retrnsmt uid timeout inode ...
    if f.len() < 10 {
        return None;
    }
    Some(TcpRow {
        local: parse_hex_addr(f[1])?,
        remote: parse_hex_addr(f[2])?,
        state: f[3].to_owned(),
        uid: f[7].parse().ok()?,
        inode: f[9].parse().ok()?,
    })
}

fn same_ip(a: IpAddr, b: IpAddr) -> bool {
    let canon = |ip: IpAddr| match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    canon(a) == canon(b)
}

fn find_socket(table: &str, peer_addr: SocketAddr, server_port: u16) -> Option<TcpRow> {
    table.lines().skip(1).filter_map(parse_tcp_row).find(|r| {
        r.state == TCP_ESTABLISHED
            && r.local.port() == peer_addr.port()
            && same_ip(r.local.ip(), peer_addr.ip())
            && (server_port == 0 || r.remote.port() == server_port)
            && r.inode != 0
    })
}

fn current_euid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("Uid:"))?;
    line.split_whitespace().nth(2)?.parse().ok()
}

fn pid_owning_inode(inode: u64) -> Option<u32> {
    let needle = format!("socket:[{inode}]");
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        // Other users' fd dirs are unreadable; skipping them is the intended behaviour.
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if std::fs::read_link(fd.path()).is_ok_and(|t| t.as_os_str() == needle.as_str()) {
                return Some(pid);
            }
        }
    }
    None
}

/// PID of the process listening on `port` for loopback clients (bound to loopback or any).
///
/// Returns `None` if any such listener belongs to another uid, so a socket squatted by another
/// account is never trusted.
pub fn loopback_listener_pid(port: u16) -> Option<u32> {
    let euid = current_euid()?;
    let mut inode = None;
    for table_path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(table) = std::fs::read_to_string(table_path) else {
            continue;
        };
        for row in find_listeners(&table, port) {
            if row.uid != euid {
                return None;
            }
            inode.get_or_insert(row.inode);
        }
    }
    pid_owning_inode(inode?)
}

fn find_listeners(table: &str, port: u16) -> impl Iterator<Item = TcpRow> + '_ {
    table.lines().skip(1).filter_map(parse_tcp_row).filter(move |r| {
        r.state == TCP_LISTEN
            && r.local.port() == port
            && (r.local.ip().is_loopback() || r.local.ip().is_unspecified())
            && r.inode != 0
    })
}

/// PID of the local process that opened the client end `peer_addr` of a connection to `server_port`.
pub fn resolve_loopback_peer_pid(peer_addr: SocketAddr, server_port: u16) -> Option<u32> {
    let table_path = if peer_addr.is_ipv4() { "/proc/net/tcp" } else { "/proc/net/tcp6" };
    let table = std::fs::read_to_string(table_path).ok()?;
    let row = find_socket(&table, peer_addr, server_port)?;
    if Some(row.uid) != current_euid() {
        return None;
    }
    pid_owning_inode(row.inode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_and_ipv6_rows_and_matches_peer() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
           0: 0100007F:223D 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 111 1\n\
           1: 0100007F:D431 0100007F:223D 01 00000000:00000000 00:00000000 00000000  1000        0 222 1\n";
        let peer: SocketAddr = "127.0.0.1:54321".parse().unwrap();
        let row = find_socket(table, peer, 8765).expect("established client row");
        assert_eq!(row.inode, 222);
        assert_eq!(row.uid, 1000);
        assert!(find_socket(table, peer, 9999).is_none(), "wrong server port");
        let other: SocketAddr = "127.0.0.1:54322".parse().unwrap();
        assert!(find_socket(table, other, 8765).is_none(), "wrong client port");

        let listeners: Vec<_> = find_listeners(table, 8765).collect();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].inode, 111);
        assert_eq!(find_listeners(table, 54321).count(), 0, "client port is not a listener");

        let v6 = parse_hex_addr("00000000000000000000000001000000:223D").unwrap();
        assert_eq!(v6, "[::1]:8765".parse::<SocketAddr>().unwrap());
    }

    #[test]
    fn resolves_own_pid_for_live_loopback_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server_port = listener.local_addr().unwrap().port();
        let client = std::net::TcpStream::connect(("127.0.0.1", server_port)).unwrap();
        let (_server_side, peer) = listener.accept().unwrap();
        assert_eq!(peer, client.local_addr().unwrap());
        assert_eq!(resolve_loopback_peer_pid(peer, server_port), Some(std::process::id()));
        assert_eq!(resolve_loopback_peer_pid(peer, server_port.wrapping_add(1)), None);
        assert_eq!(loopback_listener_pid(server_port), Some(std::process::id()));
    }
}
