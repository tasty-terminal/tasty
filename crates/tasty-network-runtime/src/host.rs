//! 이 crate를 쓰는 프로그램이 주는 것.

use std::path::PathBuf;

/// 네트워크 노드가 도는 프로그램. 기기 ID와 데이터 폴더, 버전은 프로그램마다 정하는 곳이 달라 여기서
/// 받는다.
pub trait Host: Send + Sync + 'static {
    /// 이 기기의 ID. 요청 채널의 handshake에서 상대가 확인하는 값과 같아야 한다. 기기 키를 쓸 수
    /// 없으면 그 까닭이다.
    fn device_id(&self) -> Result<String, String>;

    /// 이 프로그램의 데이터 폴더. 그래프와 기기 ID 기록은 그 아래 `network`에 둔다. 폴더를 모르면
    /// 없다.
    fn data_home(&self) -> Option<PathBuf>;

    /// 구성 요청의 답에 싣는 이 프로그램의 버전.
    fn version(&self) -> String;
}
