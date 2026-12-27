//! Linux port enumeration via `/proc`.
//!
//! Strategy:
//! 1. Parse `/proc/net/tcp` + `/proc/net/tcp6` for all TCP sockets.
//!    Each row gives (local_addr, local_port, state, inode).
//! 2. For each PID of interest, walk `/proc/{pid}/fd/*` symlinks. Each socket
//!    fd is `socket:[<inode>]`. Match inode → port.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use tasty_utils::local_path::LocalPathExt as _;

use crate::{ListeningPort, PortState, SystemListeningPort};

/// Map a `/proc/net/tcp*` numeric state code to [`PortState`].
fn state_from_proc(state_val: u32) -> PortState {
    match state_val {
        0x01 => PortState::Established,
        0x02 => PortState::SynSent,
        0x03 => PortState::SynRecv,
        0x04 => PortState::FinWait1,
        0x05 => PortState::FinWait2,
        0x06 => PortState::TimeWait,
        0x07 => PortState::Closed,
        0x08 => PortState::CloseWait,
        0x09 => PortState::LastAck,
        0x0A => PortState::Listen,
        0x0B => PortState::Closing,
        _ => PortState::Unknown,
    }
}

/// inode → (local address, local port, state)
type SocketTable = HashMap<u64, (IpAddr, u16, PortState)>;

/// Read both socket tables through `read`. Either table failing fails the whole scan: a partial
/// table would report a port that listens only on the unread side as closed.
fn read_socket_tables(read: impl Fn(&str) -> io::Result<String>) -> io::Result<SocketTable> {
    let named = |path: &str, e: io::Error| io::Error::new(e.kind(), format!("{path}: {e}"));
    let mut table = SocketTable::new();

    let v4 = "/proc/net/tcp";
    parse_proc_net_tcp(&read(v4).map_err(|e| named(v4, e))?, false, &mut table);

    let v6 = "/proc/net/tcp6";
    match read(v6) {
        Ok(text) => parse_proc_net_tcp(&text, true, &mut table),
        // A kernel with IPv6 disabled has no tcp6 file, so no IPv6 socket can be missed.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(named(v6, e)),
    }
    Ok(table)
}

pub fn scan(pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    let inode_map = read_socket_tables(|path| std::fs::read_to_string(path))?;
    if inode_map.is_empty() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for &pid in pids {
        let fd_dir = format!("/proc/{pid}/fd");
        let entries = match std::fs::read_dir(&fd_dir) {
            Ok(e) => e,
            Err(_) => continue, // process might have exited or we lack permission
        };
        let process_name = read_comm(pid);
        for entry in entries.flatten() {
            let target = match std::fs::read_link(entry.path()) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let s = match target.to_str() {
                Some(s) => s,
                None => continue,
            };
            if let Some(inode_str) = s.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']'))
                && let Ok(inode) = inode_str.parse::<u64>()
                && let Some(&(addr, port, state)) = inode_map.get(&inode)
            {
                out.push(ListeningPort {
                    pid,
                    port,
                    addr,
                    process_name: process_name.clone(),
                    state,
                });
            }
        }
    }
    Ok(out)
}

/// System-wide scan: walk all of `/proc/<pid>/fd` and reverse-lookup socket inodes.
pub fn scan_all() -> io::Result<Vec<SystemListeningPort>> {
    let inode_map = read_socket_tables(|path| std::fs::read_to_string(path))?;
    if inode_map.is_empty() {
        return Ok(Vec::new());
    }

    // inode → (pid, process_name)
    let mut inode_owner: HashMap<u64, (u32, Option<String>)> = HashMap::new();
    let proc_entries = std::fs::read_dir("/proc")?;
    for entry in proc_entries.flatten() {
        let file_name = entry.file_name();
        let name = match file_name.to_str() {
            Some(s) => s,
            None => continue,
        };
        let pid: u32 = match name.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        let fd_dir = entry.path().join_local("fd");
        let fd_entries = match std::fs::read_dir(&fd_dir) {
            Ok(e) => e,
            Err(_) => continue, // permission denied for other users' processes
        };
        let mut process_name: Option<Option<String>> = None;
        for fd in fd_entries.flatten() {
            let target = match std::fs::read_link(fd.path()) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let s = match target.to_str() {
                Some(s) => s,
                None => continue,
            };
            if let Some(inode_str) = s.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']'))
                && let Ok(inode) = inode_str.parse::<u64>()
                && inode_map.contains_key(&inode)
            {
                let pn = process_name.get_or_insert_with(|| read_comm(pid));
                inode_owner
                    .entry(inode)
                    .or_insert_with(|| (pid, pn.clone()));
            }
        }
    }

    let mut out = Vec::new();
    for (inode, (addr, port, state)) in inode_map {
        let (pid, process_name) = match inode_owner.remove(&inode) {
            Some((p, n)) => (Some(p), n),
            None => (None, None),
        };
        out.push(SystemListeningPort {
            pid,
            port,
            addr,
            process_name,
            state,
        });
    }
    Ok(out)
}

fn read_comm(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim_end_matches('\n').to_string())
}

fn parse_proc_net_tcp(text: &str, ipv6: bool, out: &mut SocketTable) {
    for line in text.lines().skip(1) {
        // Format (whitespace-separated):
        //   sl  local_address  rem_address  st  ...  inode ...
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 10 {
            continue;
        }
        let local = fields[1];
        let state = fields[3];

        let state_val = match u32::from_str_radix(state, 16) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let state = state_from_proc(state_val);

        let (addr, port) = match parse_hex_endpoint(local, ipv6) {
            Some(a) => a,
            None => continue,
        };

        // The inode field is index 9.
        let inode: u64 = match fields[9].parse() {
            Ok(i) => i,
            Err(_) => continue,
        };
        out.insert(inode, (addr, port, state));
    }
}

/// Parse `<addr_hex>:<port_hex>` where `addr_hex` is 8 hex chars (v4) or 32 hex chars (v6).
fn parse_hex_endpoint(s: &str, ipv6: bool) -> Option<(IpAddr, u16)> {
    let (addr_part, port_part) = s.split_once(':')?;
    let port = u16::from_str_radix(port_part, 16).ok()?;
    if ipv6 {
        let bytes = parse_hex_bytes(addr_part)?;
        if bytes.len() != 16 {
            return None;
        }
        // /proc/net/tcp6 stores each 32-bit word in little-endian, but the
        // 4 words appear in network order. So we reverse within each 4-byte chunk.
        let mut buf = [0u8; 16];
        for (chunk_idx, chunk) in bytes.chunks(4).enumerate() {
            for (i, b) in chunk.iter().rev().enumerate() {
                buf[chunk_idx * 4 + i] = *b;
            }
        }
        Some((IpAddr::V6(Ipv6Addr::from(buf)), port))
    } else {
        let bytes = parse_hex_bytes(addr_part)?;
        if bytes.len() != 4 {
            return None;
        }
        // /proc/net/tcp v4 address is little-endian.
        let ip = Ipv4Addr::new(bytes[3], bytes[2], bytes[1], bytes[0]);
        Some((IpAddr::V4(ip), port))
    }
}

fn parse_hex_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..s.len()).step_by(2) {
        out.push(u8::from_str_radix(&s[i..i + 2], 16).ok()?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_v4_loopback_8080() {
        // 127.0.0.1:8080 → 0100007F:1F90
        let (addr, port) = parse_hex_endpoint("0100007F:1F90", false).unwrap();
        assert_eq!(port, 8080);
        assert_eq!(addr, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    }

    #[test]
    fn parse_v4_any_3000() {
        let (addr, port) = parse_hex_endpoint("00000000:0BB8", false).unwrap();
        assert_eq!(port, 3000);
        assert_eq!(addr, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    }

    #[test]
    fn parse_v6_loopback() {
        // ::1
        let s = "00000000000000000000000001000000:1F90";
        let (addr, port) = parse_hex_endpoint(s, true).unwrap();
        assert_eq!(port, 8080);
        assert_eq!(addr, IpAddr::V6(Ipv6Addr::LOCALHOST));
    }

    #[test]
    fn parse_proc_keeps_all_states_with_mapping() {
        let sample = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 12345
   1: 00000000:0050 0A0A0A0A:1234 01 00000000:00000000 00:00000000 00000000     0        0 99999
";
        let mut map = HashMap::new();
        parse_proc_net_tcp(sample, false, &mut map);
        assert_eq!(map.len(), 2);
        let (addr, port, state) = map[&12345];
        assert_eq!(port, 8080);
        assert_eq!(addr, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(state, PortState::Listen);
        assert_eq!(map[&99999].2, PortState::Established);
    }

    const HEADER: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

    fn v4_table() -> String {
        format!(
            "{HEADER}   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 4\n"
        )
    }

    fn v6_table() -> String {
        format!(
            "{HEADER}   0: 00000000000000000000000001000000:1F91 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 6\n"
        )
    }

    fn read_with(
        v4: Result<String, io::ErrorKind>,
        v6: Result<String, io::ErrorKind>,
    ) -> io::Result<SocketTable> {
        read_socket_tables(|path| {
            let table = match path {
                "/proc/net/tcp" => &v4,
                "/proc/net/tcp6" => &v6,
                other => panic!("unexpected path {other}"),
            };
            table.clone().map_err(io::Error::from)
        })
    }

    #[test]
    fn both_tables_are_merged() {
        let table = read_with(Ok(v4_table()), Ok(v6_table())).unwrap();
        assert_eq!(table.len(), 2);
        assert_eq!(table[&4].1, 8080);
        assert_eq!(table[&6].0, IpAddr::V6(Ipv6Addr::LOCALHOST));
        assert_eq!(table[&6].1, 8081);
    }

    #[test]
    fn an_unreadable_v4_table_fails_the_scan() {
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            let error = read_with(Err(kind), Ok(v6_table())).unwrap_err();
            assert_eq!(error.kind(), kind);
            assert!(error.to_string().starts_with("/proc/net/tcp: "), "{error}");
        }
    }

    #[test]
    fn an_unreadable_v6_table_fails_the_scan() {
        let error = read_with(Ok(v4_table()), Err(io::ErrorKind::PermissionDenied)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().starts_with("/proc/net/tcp6: "), "{error}");
    }

    #[test]
    fn a_missing_v6_table_is_an_empty_one() {
        let table = read_with(Ok(v4_table()), Err(io::ErrorKind::NotFound)).unwrap();
        assert_eq!(table.len(), 1);
        assert!(table.contains_key(&4));
    }

    #[test]
    fn both_tables_unreadable_fails_the_scan() {
        let denied = || Err(io::ErrorKind::PermissionDenied);
        assert!(read_with(denied(), denied()).is_err());
    }
}
