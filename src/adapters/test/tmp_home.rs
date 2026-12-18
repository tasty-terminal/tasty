//! 지정한 base 아래의 Tasty 설정·데이터·캐시 경로를 제공한다.
//! 디스크를 사용하는 시험은 TempDir 경로를 전달하거나, [`TmpHome::temp`]로 임시 폴더를 소유하게 한다.

use std::path::PathBuf;
use tasty_utils::local_path::LocalPathExt as _;

use crate::ports::home::HomeDirectory;

pub struct TmpHome {
    base: PathBuf,
    /// [`TmpHome::temp`]로 만든 홈의 폴더. 이 값이 drop될 때(=홈을 쥔 서비스가 drop될 때) 지워진다.
    _owned: Option<tempfile::TempDir>,
}

impl TmpHome {
    /// 호출자가 소유한 폴더를 홈으로 쓴다. 폴더 정리는 호출자 몫이다.
    pub fn new(base: PathBuf) -> Self {
        Self { base, _owned: None }
    }

    /// 새 임시 폴더를 만들어 홈으로 쓰고 소유한다. 단언이 실패하거나 panic해도 drop에서 지워진다.
    pub fn temp() -> Self {
        let dir = tempfile::tempdir().expect("tmp home");
        Self {
            base: dir.path().to_path_buf(),
            _owned: Some(dir),
        }
    }
}

impl HomeDirectory for TmpHome {
    fn home(&self) -> Option<PathBuf> {
        Some(self.base.clone())
    }

    fn tasty_config(&self) -> Option<PathBuf> {
        Some(self.base.join_local(".tasty"))
    }

    fn tasty_data(&self) -> Option<PathBuf> {
        self.tasty_config()
    }

    fn tasty_cache(&self) -> Option<PathBuf> {
        self.tasty_config().map(|c| c.join_local("cache"))
    }
}
