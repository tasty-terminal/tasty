//! 이 머신의 머신 목록과 그 머신으로 가는 요청 채널. 구성 요청을 보내는 쪽(마스터와 허브)이 쓴다.
//! 머신 목록을 어디서 읽고 어떻게 접속하는지는 이 crate를 쓰는 프로그램이 [`Below`]로 준다.

use std::time::Duration;

use serde_json::Value;
use tasty_ipc::remote_link::RequestError;

/// 구성 요청을 보낼 머신 하나: 목록에서의 이름과 접속 프로필.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// 목록에서의 머신 이름.
    pub machine: String,
    /// 그 머신으로 접속하는 프로필.
    pub profile: String,
}

/// 머신 하나로 열린 요청 채널. 열어 둔 채 여러 스레드가 차례로 쓴다.
pub trait Channel: Send {
    /// handshake가 확인한 상대의 기기 ID.
    fn device_id(&self) -> String;

    /// 요청 하나를 보내고 `timeout`까지 답을 기다린다.
    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RequestError>;

    /// 이 채널을 연 프로필이 그 뒤에 바뀌었는가. 바뀐 프로필의 채널은 버리고 다시 연다.
    fn stale(&self) -> bool {
        false
    }
}

/// 이 머신 아래의 머신들.
pub trait Below: Send + Sync + 'static {
    /// 구성 요청을 보낼 머신. 이 머신 자신을 가리키는 항목은 없다.
    fn targets(&self) -> Result<Vec<Target>, String>;

    /// 프로필로 요청 채널을 연다. 실패하면 그 까닭이다.
    fn open(&self, profile: &str) -> Result<Box<dyn Channel>, String>;

    /// 머신 목록에서 이 머신 자신을 가리키는 항목의 이름. 없으면 이 머신은 맡길 후보가 아니다.
    fn this_machine(&self) -> Result<Option<String>, String>;

    /// 이 머신 자신을 머신 목록에 올린다. 이미 있으면 그대로 둔다.
    fn list_this_machine(&self) -> Result<(), String>;

    /// 접속 프로필 `changed`의 설정이 바뀌었을 때 가는 곳이 달라질 수 있는, 요청 채널을 여는 프로필.
    /// 그 프로필 자신과, 그것을 거쳐 접속하는 프로필이다.
    fn profiles_using(&self, changed: &str) -> Vec<String> {
        vec![changed.to_string()]
    }
}
