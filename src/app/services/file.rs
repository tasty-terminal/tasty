//! 사용자 파일 형식·처리기 설정을 다시 읽는다. picker의 GUI 결과 처리는 file::dispatch::picker_apply에 있다.

use std::path::PathBuf;

use crate::app::services::AppServices;
use crate::runtime::engine::registries::file_rules::{Reload, ReloadedRules};

pub(crate) struct ReloadFileHandlersOutcome {
    pub(crate) path: PathBuf,
    pub(crate) exists: bool,
    /// 이번 reload에서 적용하지 않은 사용자 항목.
    pub(crate) rejected: Vec<tasty_file_handler::RejectedUserHandler>,
}

impl AppServices {
    pub(crate) fn file_snapshot_sink(&self) -> Option<crate::core::file_snapshot::Submit> {
        self.file_writer
            .as_ref()
            .map(|parts| crate::app::files::file_consumers::sink(parts.writer.handle()))
    }

    pub(crate) fn begin_file_handler_reload(&self) -> Result<Reload, String> {
        crate::app::files::file_consumers::poll(&self.registries);
        let rules = self
            .registries
            .file_rules
            .as_ref()
            .ok_or("file handler path is unavailable")?;
        rules.begin_reload()
    }

    pub(crate) fn finish_file_handler_reload(
        &self,
        read: ReloadedRules,
    ) -> Result<ReloadFileHandlersOutcome, String> {
        let registries = &self.registries;
        let rules = registries
            .file_rules
            .as_ref()
            .ok_or("file handler path is unavailable")?;
        let exists = read.exists();
        let rejected =
            rules.finish_reload(read, &registries.file_format, &registries.file_handler)?;
        Ok(ReloadFileHandlersOutcome {
            path: rules.path().to_owned(),
            exists,
            rejected,
        })
    }
}
