//! The host supplies the download root and keeps the existing shared queue.
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};
pub(crate) use tasty_remote::file_download::*;
use tasty_utils::local_path::LocalPathExt as _;
static CLIENT: LazyLock<Mutex<Client>> =
    LazyLock::new(|| Mutex::new(Client::new(run_root(), std::sync::Arc::new(|| {}))));

/// 받은 파일을 두는 폴더. 데이터 홈을 못 찾는 환경에서는 OS 임시 폴더 아래에 둔다.
pub(crate) fn run_root() -> PathBuf {
    tasty_utils::path::tasty_home()
        // 이유: 이 폴더는 실행별 하위 폴더(`<ms>-<pid>-<id>`)만 담고, 오래된 실행 폴더 정리를 위해
        // 같은 데이터 홈의 인스턴스가 함께 쓴다.
        .unwrap_or_else(|| std::env::temp_dir().join_local("tasty-data"))
        .join_local(RUN_ROOT_DIR)
}

pub(crate) fn client() -> MutexGuard<'static, Client> {
    CLIENT.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("remote file download state was poisoned; keeping its entries");
        poisoned.into_inner()
    })
}

#[cfg(test)]
#[path = "tests/client_tests.rs"]
mod tests;
