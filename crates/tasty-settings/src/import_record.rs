//! 여러 설정 파일을 함께 바꾸는 가져오기의 복구 기록이 남아 있을 때의 저장 거절.
//!
//! 가져오기는 바꾸는 파일의 잠금을 모두 쥔 채 기록을 쓰고 지운다. 그래서 파일의 잠금을 얻은 쪽이 기록을 보면
//! 그 가져오기는 끝나지도 되돌려지지도 않은 것이다. 이때 저장하면 되돌릴 이전 내용과 섞이므로 저장하지 않는다.
//! 기록은 되돌리기가 끝나면 사라지고, 그 뒤의 저장은 다시 된다.

use std::io;
use std::path::Path;

use tasty_utils::save_error::SaveError;

/// 홈 폴더 안 복구 기록의 파일 이름.
pub const IMPORT_RECORD_FILE: &str = "settings-import.json";

/// `file`과 같은 폴더에 복구 기록이 남아 있으면 오류다. 호출자가 `file`의 쓰기 잠금을 쥐고 있어야 한다.
pub fn refuse_while_import_is_unfinished(file: &Path) -> io::Result<()> {
    let record = file.with_file_name(IMPORT_RECORD_FILE);
    if !record.try_exists()? {
        return Ok(());
    }
    Err(io::Error::other(SaveError::new(
        format!(
            "not saved: an interrupted settings import has not been rolled back yet ({}); restart \
             Tasty to try the rollback again",
            record.display()
        ),
        "an interrupted settings import has not been rolled back yet; restart Tasty to try the \
         rollback again",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn a_save_is_refused_while_a_record_is_left_and_works_again_without_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join_local(crate::CONFIG_FILE);
        let mut settings = Settings::load_from_path(&config);
        settings.save_to_path(&config).expect("save");
        let before = std::fs::read(&config).expect("config");
        let record = dir.path().join_local(IMPORT_RECORD_FILE);
        std::fs::write(&record, "{}").expect("record");
        settings.remote_transfer.max_mb = 91;
        let error = settings.save_to_path(&config).expect_err("refused");
        assert!(error.to_string().contains("rolled back"), "{error}");
        assert_eq!(std::fs::read(&config).expect("config"), before);
        std::fs::remove_file(&record).expect("remove");
        settings.save_to_path(&config).expect("save again");
        assert_eq!(Settings::load_from_path(&config).remote_transfer.max_mb, 91);
    }
}
