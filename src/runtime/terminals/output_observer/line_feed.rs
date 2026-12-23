//! 메인 루프가 넘긴 출력 줄을 sink worker가 파싱해 항목으로 꺼낸다.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvError, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use tasty_output::{ParsedItem, Parser};

use super::memory_sink::SinkTally;

/// worker가 아직 읽지 않은 줄을 observer 하나가 쥘 수 있는 크기. 넘는 줄은 버리고 센다.
pub(super) const PENDING_BYTES: usize = 8 * 1024 * 1024;
/// 줄 하나를 쥐는 데 드는 고정 크기. 빈 줄만 쌓여도 상한에 걸리게 한다.
const LINE_OVERHEAD: usize = 64;

#[derive(Clone)]
pub(super) struct OutputLine {
    pub(super) index: u32,
    pub(super) text: Arc<str>,
}

impl OutputLine {
    fn weight(&self) -> usize {
        self.text.len() + LINE_OVERHEAD
    }
}

pub(super) enum Refused {
    Full,
    Closed,
}

pub(super) struct LineSender {
    lines: mpsc::Sender<OutputLine>,
    pending: Arc<AtomicUsize>,
}

impl LineSender {
    /// 기다리지 않고 넣는다. 밀린 줄이 없으면 상한보다 긴 줄도 받는다.
    pub(super) fn send(&self, line: OutputLine) -> Result<(), Refused> {
        let weight = line.weight();
        let pending = self.pending.load(Ordering::Acquire);
        if pending != 0 && pending.saturating_add(weight) > PENDING_BYTES {
            return Err(Refused::Full);
        }
        self.pending.fetch_add(weight, Ordering::AcqRel);
        self.lines.send(line).map_err(|_| Refused::Closed)
    }
}

/// sink worker가 항목을 꺼내는 곳.
pub(super) trait ItemSource {
    fn recv(&mut self) -> Result<ParsedItem, RecvError>;
    fn recv_timeout(&mut self, limit: Duration) -> Result<ParsedItem, RecvTimeoutError>;
    /// 이미 와 있는 것에서만 꺼낸다. 항목이 나오지 않는 줄이 이어져도 `until`이 지나면 `Empty`로 돌아온다.
    fn try_recv(&mut self, until: Instant) -> Result<ParsedItem, TryRecvError>;
}

#[cfg(test)]
impl ItemSource for Receiver<ParsedItem> {
    fn recv(&mut self) -> Result<ParsedItem, RecvError> {
        Receiver::recv(self)
    }
    fn recv_timeout(&mut self, limit: Duration) -> Result<ParsedItem, RecvTimeoutError> {
        Receiver::recv_timeout(self, limit)
    }
    fn try_recv(&mut self, _until: Instant) -> Result<ParsedItem, TryRecvError> {
        Receiver::try_recv(self)
    }
}

/// 줄을 받은 순서대로 파싱하고 종류로 거른 항목을 꺼낸다.
pub(super) struct LineFeed {
    lines: Receiver<OutputLine>,
    pending: Arc<AtomicUsize>,
    parsers: Vec<&'static dyn Parser>,
    kinds: Option<Vec<String>>,
    ready: VecDeque<ParsedItem>,
    parsed: Vec<ParsedItem>,
    tally: Arc<SinkTally>,
}

pub(super) fn line_feed(
    parsers: Vec<&'static dyn Parser>,
    kinds: Option<Vec<String>>,
    tally: Arc<SinkTally>,
) -> (LineSender, LineFeed) {
    let (sender, lines) = mpsc::channel();
    let pending = Arc::new(AtomicUsize::new(0));
    (
        LineSender {
            lines: sender,
            pending: pending.clone(),
        },
        LineFeed {
            lines,
            pending,
            parsers,
            kinds,
            ready: VecDeque::new(),
            parsed: Vec::new(),
            tally,
        },
    )
}

impl LineFeed {
    fn parse(&mut self, line: OutputLine) {
        for parser in &self.parsers {
            parser.parse_line(&line.text, line.index, &mut self.parsed);
        }
        self.pending.fetch_sub(line.weight(), Ordering::AcqRel);
        if let Some(kinds) = &self.kinds {
            self.parsed
                .retain(|item| kinds.iter().any(|k| k == item.kind));
        }
        self.tally
            .total_in
            .fetch_add(self.parsed.len() as u64, Ordering::Relaxed);
        self.ready.extend(self.parsed.drain(..));
    }

    fn take(&mut self) -> Option<ParsedItem> {
        let item = self.ready.pop_front()?;
        self.tally.handed_over();
        Some(item)
    }
}

impl ItemSource for LineFeed {
    fn recv(&mut self) -> Result<ParsedItem, RecvError> {
        loop {
            if let Some(item) = self.take() {
                return Ok(item);
            }
            let line = self.lines.recv()?;
            self.parse(line);
        }
    }

    fn recv_timeout(&mut self, limit: Duration) -> Result<ParsedItem, RecvTimeoutError> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(item) = self.take() {
                return Ok(item);
            }
            // 남은 시간이 0이어도 `recv_timeout`은 와 있는 줄을 꺼내므로 기한을 따로 본다.
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RecvTimeoutError::Timeout);
            }
            let line = self.lines.recv_timeout(left)?;
            self.parse(line);
        }
    }

    fn try_recv(&mut self, until: Instant) -> Result<ParsedItem, TryRecvError> {
        loop {
            if let Some(item) = self.take() {
                return Ok(item);
            }
            if Instant::now() >= until {
                return Err(TryRecvError::Empty);
            }
            let line = self.lines.try_recv()?;
            self.parse(line);
        }
    }
}
