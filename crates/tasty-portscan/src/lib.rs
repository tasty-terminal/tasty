//! Cross-platform TCP port enumeration for tasty.
//!
//! Given a set of process IDs (typically a PTY shell and its descendants),
//! returns the TCP ports those processes own, each tagged with its connection
//! state ([`PortState`]): `LISTEN`, `CLOSE_WAIT`, `ESTABLISHED`, etc.
//!
//! Implementation per OS:
//! - Linux: parse `/proc/net/tcp` + `/proc/net/tcp6`, match inodes against `/proc/{pid}/fd/*`
//! - macOS: lsof -nP -a -iTCP -p <pids> with state-token parsing.
//! - Windows: `GetExtendedTcpTable` Win32 API with `TCP_TABLE_OWNER_PID_ALL`

mod cache;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod tree;
#[cfg(windows)]
mod windows;

use std::collections::HashSet;
use std::io;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub use cache::PortScanCache;
pub use tree::collect_descendant_pids;

/// TCP connection state of an observed socket.
///
/// Cross-platform projection of the per-OS state values: Linux's
/// `/proc/net/tcp` numeric codes, macOS `lsof`'s `(STATE)` tokens, and
/// Windows' `MIB_TCP_STATE`. `Unknown` covers anything the platform reports
/// that doesn't map to a canonical state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortState {
    Listen,
    Established,
    SynSent,
    SynRecv,
    FinWait1,
    FinWait2,
    TimeWait,
    Closed,
    CloseWait,
    LastAck,
    Closing,
    Unknown,
}

impl PortState {
    /// Whether this socket is listening.
    #[inline]
    pub fn is_listen(self) -> bool {
        matches!(self, PortState::Listen)
    }

    /// Canonical uppercase label shown in the UI (a TCP protocol token, not
    /// natural language).
    pub fn label(self) -> &'static str {
        match self {
            PortState::Listen => "LISTEN",
            PortState::Established => "ESTABLISHED",
            PortState::SynSent => "SYN_SENT",
            PortState::SynRecv => "SYN_RECV",
            PortState::FinWait1 => "FIN_WAIT1",
            PortState::FinWait2 => "FIN_WAIT2",
            PortState::TimeWait => "TIME_WAIT",
            PortState::Closed => "CLOSE",
            PortState::CloseWait => "CLOSE_WAIT",
            PortState::LastAck => "LAST_ACK",
            PortState::Closing => "CLOSING",
            PortState::Unknown => "UNKNOWN",
        }
    }
}

/// A TCP port observed for one process.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ListeningPort {
    /// PID of the process holding the socket.
    pub pid: u32,
    /// Local port.
    pub port: u16,
    /// Local bind address (e.g. `0.0.0.0`, `127.0.0.1`, `::1`).
    pub addr: IpAddr,
    /// Process name (e.g. `node`, `python3`). `None` if unavailable.
    pub process_name: Option<String>,
    /// TCP connection state (`LISTEN`, `CLOSE_WAIT`, …).
    pub state: PortState,
}

/// System-wide TCP socket observation. The owner PID may be unavailable due to
/// platform or access restrictions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SystemListeningPort {
    pub pid: Option<u32>,
    pub port: u16,
    pub addr: IpAddr,
    pub process_name: Option<String>,
    /// TCP connection state (`LISTEN`, `CLOSE_WAIT`, …).
    pub state: PortState,
}

/// Scan TCP ports owned by any of the given PIDs, across all connection states.
///
/// Returns a sorted, deduplicated list (by port + pid + addr). Empty `pids` yields empty.
/// A top-level enumeration failure is an `Err`, so callers can tell it from "no ports".
/// Inaccessible processes are skipped and leave partial results.
pub fn scan_for_pids(pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    if pids.is_empty() {
        return Ok(Vec::new());
    }

    let mut found = scan_impl(pids)?;
    // Dedup + sort for stable UI ordering.
    found.sort_by_key(|p| (p.port, p.pid, p.addr.to_string()));
    found.dedup();
    Ok(found)
}

#[cfg(target_os = "linux")]
fn scan_impl(pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    linux::scan(pids)
}

#[cfg(target_os = "macos")]
fn scan_impl(pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    macos::scan(pids)
}

#[cfg(windows)]
fn scan_impl(pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    windows::scan(pids)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn scan_impl(_pids: &HashSet<u32>) -> io::Result<Vec<ListeningPort>> {
    Ok(Vec::new())
}

/// Scan all TCP sockets on the system (all connection states), regardless of owning PID.
///
/// Returns a sorted, deduplicated list. A top-level enumeration failure is an `Err`;
/// per-process access failures only leave the owner unknown or the result partial.
pub fn scan_all() -> io::Result<Vec<SystemListeningPort>> {
    let mut found = scan_all_impl()?;
    found.sort_by_key(|p| (p.port, p.pid.unwrap_or(0), p.addr.to_string()));
    found.dedup();
    Ok(found)
}

#[cfg(target_os = "linux")]
fn scan_all_impl() -> io::Result<Vec<SystemListeningPort>> {
    linux::scan_all()
}

#[cfg(target_os = "macos")]
fn scan_all_impl() -> io::Result<Vec<SystemListeningPort>> {
    macos::scan_all()
}

#[cfg(windows)]
fn scan_all_impl() -> io::Result<Vec<SystemListeningPort>> {
    windows::scan_all()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn scan_all_impl() -> io::Result<Vec<SystemListeningPort>> {
    Ok(Vec::new())
}

/// Default TTL for the per-surface cache. Repeated scans within this window
/// reuse the previous result.
pub const DEFAULT_TTL: Duration = Duration::from_secs(5);

/// One entry in the scan-result cache. Public so callers (UI) can read the
/// last-good result while a refresh is pending.
#[derive(Debug, Clone)]
pub struct CachedScan {
    pub ports: Vec<ListeningPort>,
    pub at: Instant,
}
