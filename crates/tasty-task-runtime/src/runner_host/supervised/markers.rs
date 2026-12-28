//! 감독이 파일에 쌓은 stderr 표지 줄을 이 회차의 report 블록으로 옮긴다. 반영한 순번을 블록과 함께 저장하므로
//! 같은 파일을 다시 읽어도 줄이 겹치지 않는다.

use std::io;

use tasty_agent::task::report::StderrLine;
use tasty_agent::{AgentError, ReportRejection, TaskStore};
use tasty_memory::HOST_OWNER;
use tasty_run_supervisor::markers::{MarkerRecord, read_after};

use super::Watched;
use crate::runner_host::RunnerContext;

impl Watched {
    /// 새로 쌓인 표지 줄을 반영한다. 파일이 그대로면 저장소에 가지 않는다. `through` 는 감독이 결과에 적은 마지막
    /// 순번이고, 거기까지 본문이 없는 줄은 받지 못한 것으로 센다. 닫힌 블록은 받지 않으므로 더 옮기지 않는다.
    pub(super) fn take_markers(
        &mut self,
        ctx: &RunnerContext,
        through: Option<u64>,
    ) -> Result<(), String> {
        let Some(addr) = self.markers.clone() else {
            return Ok(());
        };
        if through.is_some_and(|last| last <= self.marker_seq) {
            return Ok(());
        }
        let (len, found) = match self.read_markers(ctx) {
            Ok(Some(found)) => found,
            Ok(None) if through.is_some() => (self.markers_len, Vec::new()),
            Ok(None) => return Ok(()),
            Err(e) => return Err(format!("the marker lines could not be read: {e}")),
        };
        if found.is_empty() && through.is_none() {
            self.markers_len = len;
            return Ok(());
        }
        let lines: Vec<StderrLine> = found
            .into_iter()
            .map(|line| StderrLine {
                seq: line.seq,
                at_ms: line.at_ms,
                text: line.text,
                cut_before: line.cut_before,
            })
            .collect();
        let limits = ctx.report_limits.get();
        let stored = ctx.with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER).append_stderr_markers(&addr, &lines, through, limits)
        });
        match stored {
            Ok(seq) => {
                self.marker_seq = seq;
                self.markers_len = len;
                Ok(())
            }
            Err(AgentError::ReportRejected {
                reason: ReportRejection::Closed | ReportRejection::TokenMismatch,
                ..
            }) => {
                self.markers = None;
                Ok(())
            }
            Err(e) => Err(format!("the marker lines could not be stored: {e}")),
        }
    }

    /// 파일이 앞서 읽은 뒤로 자랐으면 그 길이와 아직 반영하지 않은 줄. 그대로면 없다.
    fn read_markers(&self, ctx: &RunnerContext) -> io::Result<Option<(u64, Vec<MarkerRecord>)>> {
        let gone = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            )
        };
        let path = match self.run.dir(&ctx.run_root) {
            Ok(dir) => dir.markers_path(),
            Err(e) if gone(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let len = match std::fs::metadata(&path) {
            Ok(meta) => meta.len(),
            Err(e) if gone(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        if len == self.markers_len {
            return Ok(None);
        }
        Ok(Some((len, read_after(&path, self.marker_seq)?)))
    }
}
