//! 이 crate를 쓰는 프로그램이 주는 것.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::ReachChange;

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

    /// 이 프로그램의 일반 요청 하나를 넣고 `wait`까지 답을 기다린다. 마스터가 자기 자신에게 일을 맡길 때
    /// 쓴다. `key`는 같은 요청을 다시 넣을 때 한 번만 실행하게 하는 멱등 키다.
    fn call(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
        wait: Duration,
    ) -> Result<Value, HostError>;

    /// 마스터에서, 소속이 있는 노드가 답하지 않게 됐거나 다시 답한다. 닿지 않는 동안 한 번, 다시 닿으면 한
    /// 번 부른다. 네트워크 스레드가 부르므로 오래 기다리지 않는다. 알릴 곳이 없는 프로그램은 아무것도 하지
    /// 않는다.
    fn reach_changed(&self, _change: &ReachChange) {}
}

/// [`Host::call`]의 실패.
#[derive(Debug, Clone, PartialEq)]
pub enum HostError {
    /// 오류로 답했다. JSON-RPC 오류 객체다.
    Answered(Value),
    /// 답을 받지 못했다. 실행됐는지 알 수 없다.
    NoAnswer(String),
}
