//! stderr 표지 줄 찾기와, 찾은 줄을 Tasty 가 읽을 때까지 쌓아 두는 파일.
//!
//! 파일은 줄마다 [`MarkerRecord`] 하나를 JSON 으로 덧붙인다. 읽는 쪽은 마지막으로 처리한 seq 만
//! 기억하면 같은 파일을 몇 번 다시 읽어도 중복 없이 이어 받는다.

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

/// 표지 줄 하나로 받는 최대 바이트. 더 긴 줄은 앞부분만 쓰고, 버린 바이트 수를 함께
/// 넘긴다.
pub const MARKER_LINE_CAP: usize = 64 * 1024;

/// stderr 바이트에서 정한 prefix 로 시작하는 줄을 골라낸다. 바이트는 그대로 두고 읽기만 한다.
/// 표지 줄마다 텍스트와 줄 상한을 넘어 버린 바이트 수(줄 끝 `\r` 제외)를 넘긴다.
pub struct MarkerScanner {
    prefix: Vec<u8>,
    line: Vec<u8>,
    /// 지금 줄이 상한을 넘어 버린 바이트 수.
    dropped: u64,
    /// 마지막으로 버린 바이트가 `\r` 이다. 줄 끝이면 텍스트가 아니므로 버린 수에서 뺀다.
    dropped_cr: bool,
}

impl MarkerScanner {
    pub fn new(prefix: &[u8]) -> Self {
        Self {
            prefix: prefix.to_vec(),
            line: Vec::new(),
            dropped: 0,
            dropped_cr: false,
        }
    }

    pub fn feed(&mut self, chunk: &[u8], mut on_marker: impl FnMut(&str, u64)) {
        for &b in chunk {
            if b == b'\n' {
                self.emit(&mut on_marker);
                continue;
            }
            if self.line.len() < MARKER_LINE_CAP {
                self.line.push(b);
            } else {
                self.dropped += 1;
                self.dropped_cr = b == b'\r';
            }
        }
    }

    /// 마지막 줄바꿈 뒤에 남은 줄도 표지면 낸다.
    pub fn finish(&mut self, mut on_marker: impl FnMut(&str, u64)) {
        if !self.line.is_empty() {
            self.emit(&mut on_marker);
        }
    }

    fn emit(&mut self, on_marker: &mut impl FnMut(&str, u64)) {
        let line = std::mem::take(&mut self.line);
        let raw_dropped = std::mem::take(&mut self.dropped);
        let cr_dropped = std::mem::take(&mut self.dropped_cr);
        // 줄을 넘겨 버렸다면 줄 끝 `\r` 은 버린 쪽에 있다. 아니면 담아 둔 줄에서 뗀다.
        let (line, dropped) = if raw_dropped == 0 {
            (line.strip_suffix(b"\r").unwrap_or(&line), 0)
        } else {
            (&line[..], raw_dropped - u64::from(cr_dropped))
        };
        if let Some(rest) = line.strip_prefix(&self.prefix[..]) {
            on_marker(&String::from_utf8_lossy(rest), dropped);
        }
    }
}

/// 표지 줄 파일에 쓰는 최대 바이트.
pub const MARKER_SPOOL_CAP: usize = 1024 * 1024;

/// 표지 줄 하나. `seq` 는 관찰한 순서로 1 부터다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerRecord {
    pub seq: u64,
    /// 관찰한 시각(epoch ms).
    pub at_ms: u64,
    pub text: String,
    /// 줄 상한을 넘어 `text` 에서 빠진 바이트 수.
    pub cut_before: u64,
}

/// 표지 줄을 파일에 덧붙인다. 느린 디스크가 stderr 읽기를 막지 않게 쓰기는 전용 스레드가 한다.
/// 상한을 넘은 줄부터는 본문을 쓰지 않고 센다. 넘기는 바이트의 합이 파일 상한 안이라 밀린 양도
/// 그 상한을 넘지 않는다.
pub(crate) struct MarkerSpool {
    lines: Option<Sender<Vec<u8>>>,
    /// 온전히 쓴 줄 수를 돌려준다. 띄우지 못했으면 없다.
    writer: Option<JoinHandle<u64>>,
    queued_bytes: usize,
    last_seq: u64,
}

impl MarkerSpool {
    /// 파일이나 스레드를 만들지 못해도 명령은 돌아야 하므로 그때는 세기만 한다.
    pub(crate) fn new(file: io::Result<File>) -> Self {
        let (lines, queue) = channel();
        let writer = file.and_then(|file| {
            std::thread::Builder::new()
                .name("run-marker-spool".to_string())
                .spawn(move || write_lines(file, queue))
        });
        let writer = writer
            .inspect_err(|e| crate::note(&format_args!("marker lines are only counted: {e}")))
            .ok();
        Self {
            lines: writer.is_some().then_some(lines),
            writer,
            queued_bytes: 0,
            last_seq: 0,
        }
    }

    pub(crate) fn push(&mut self, text: &str, cut_before: u64) {
        self.last_seq += 1;
        let Some(lines) = &self.lines else {
            return;
        };
        let record = MarkerRecord {
            seq: self.last_seq,
            at_ms: crate::process::now_ms(),
            text: text.to_string(),
            cut_before,
        };
        let sent = serde_json::to_vec(&record).is_ok_and(|mut line| {
            line.push(b'\n');
            self.queued_bytes += line.len();
            self.queued_bytes <= MARKER_SPOOL_CAP && lines.send(line).is_ok()
        });
        if !sent {
            self.lines = None;
        }
    }

    /// 넘긴 줄을 모두 쓴 뒤 마지막 seq 와 본문을 남기지 못한 줄 수를 돌려준다.
    pub(crate) fn finish(mut self) -> (u64, u64) {
        self.lines = None;
        let written = self
            .writer
            .take()
            .map_or(0, |writer| writer.join().unwrap_or(0));
        (self.last_seq, self.last_seq - written)
    }
}

/// 한 번이라도 실패하면 멈춘다. 덜 쓰인 줄 뒤에 다른 줄을 붙이지 않는다.
fn write_lines(mut file: File, queue: Receiver<Vec<u8>>) -> u64 {
    let mut written = 0;
    let result = queue.iter().try_for_each(|line| {
        file.write_all(&line)?;
        written += 1;
        Ok(())
    });
    // 쓴 줄이 없으면 내릴 것이 없다. 바쁜 디스크에서는 내리는 동안 결과의 게시가 늦어진다.
    let synced = result.and_then(|()| if written > 0 { file.sync_all() } else { Ok(()) });
    if let Err(e) = synced {
        crate::note(&format_args!("marker lines: {e}"));
    }
    written
}

/// `last_seq` 뒤의 표지 줄. 파일이 없으면 비어 있다. 덜 쓰인 마지막 줄은 다음에 읽히도록 건너뛰고,
/// 손상된 줄은 seq 의 빈자리로 드러난다.
pub fn read_after(path: &Path, last_seq: u64) -> io::Result<Vec<MarkerRecord>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MARKER_SPOOL_CAP as u64).read_to_end(&mut bytes)?;
    Ok(bytes
        .split_inclusive(|b| *b == b'\n')
        .filter_map(|line| line.strip_suffix(b"\n"))
        .filter_map(|line| serde_json::from_slice::<MarkerRecord>(line).ok())
        .filter(|record| record.seq > last_seq)
        .collect())
}

#[cfg(test)]
#[path = "tests/markers_tests.rs"]
mod tests;
