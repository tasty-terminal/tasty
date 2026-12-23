//! 네트워크 노드(마스터 · 허브 · leaf)를 이 프로그램에 잇는 자리. 실행은 `tasty-network-runtime`에
//! 있고, 여기서는 그 crate에 이 프로그램의 기기 ID · 데이터 폴더 · 버전([`TastyHost`])과 머신 목록 ·
//! 요청 채널([`ListedMachines`])을 주고, 설정이 바뀔 때 사본을 넘기고, 요청 채널이 구성 요청을 넘길
//! 서비스를 둔다.
//! 뜻은 docs/features/network-nodes/index.md에 있다.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::remote_link::{RequestClient, RequestError};
use tasty_network_runtime::{Below, Channel, Host, NetworkNodes, Target};
use tasty_settings::NetworkSettings;

/// 이 프로그램이 네트워크 노드 실행에 주는 것.
struct TastyHost;

impl Host for TastyHost {
    fn device_id(&self) -> Result<String, String> {
        tasty_ipc::remote_link::device_key()
            .map(|key| key.id().to_string())
            .map_err(|error| error.to_string())
    }

    fn data_home(&self) -> Option<PathBuf> {
        tasty_utils::path::tasty_home()
    }

    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
}

/// 데이터 폴더의 머신 목록과 attach 프로필로 여는 요청 채널.
struct ListedMachines;

impl Below for ListedMachines {
    fn targets(&self) -> Result<Vec<Target>, String> {
        let unreadable = |error: tasty_machines::RegistryError| error.to_string();
        let path = tasty_machines::Machines::path().map_err(unreadable)?;
        let machines = tasty_machines::Machines::load_from(&path).map_err(unreadable)?;
        Ok(machines
            .iter()
            .filter(|(_, machine)| !machine.this_machine)
            .map(|(name, machine)| Target {
                machine: name.to_string(),
                profile: machine.profile.clone(),
            })
            .collect())
    }

    fn open(&self, profile: &str) -> Result<Box<dyn Channel>, String> {
        tasty_remote::transport::AttachEndpoint::profile(profile.to_string())
            .request_client(tasty_remote::browse::PROBE_TIMEOUT)
            .map(|client| Box::new(Opened(client)) as Box<dyn Channel>)
            .map_err(|error| format!("{error:#}"))
    }
}

struct Opened(RequestClient);

impl Channel for Opened {
    fn device_id(&self) -> String {
        self.0.peer().device_id().to_string()
    }

    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RequestError> {
        self.0.call(method, params, timeout)
    }
}

/// 이 프로그램의 네트워크 노드 서비스.
pub(crate) fn service() -> NetworkNodes {
    NetworkNodes::new(TastyHost, Arc::new(ListedMachines))
}

/// 요청 채널의 연결 스레드가 쓰는 서비스. 주 스레드가 시작할 때 한 번 둔다.
static SERVING: OnceLock<NetworkNodes> = OnceLock::new();

/// 요청 채널이 구성 요청을 넘길 서비스. 아직 두지 않았으면 없다.
pub(crate) fn serving() -> Option<&'static NetworkNodes> {
    SERVING.get()
}

/// 설정을 서비스로 옮기고, 요청 채널이 이 서비스로 구성 요청에 답하게 한다. 켤 때와 설정이 바뀔 때 부른다.
pub(crate) fn apply(core: &crate::app::services::AppServices, settings: &tasty_settings::Settings) {
    // 이 함수는 주 스레드에서만 부른다. 주 스레드가 네트워크 상태 파일이나 느린 잠금에 닿으면 debug 빌드가
    // 그 자리에서 멈추게 표시해 둔다.
    tasty_network_runtime::mark_main_thread();
    core.network.apply(&settings.network);
    // 이미 둔 서비스가 있으면 그대로 둔다. 복제본은 같은 상태를 보므로 다시 둘 것이 없다.
    SERVING.get_or_init(|| core.network.clone());
    // 주기 통신을 쓰게 한다. 스레드는 이 호스트가 마스터이거나 소속이 있을 때만 돈다.
    core.network.start_polling();
}

/// `system.info`에 더하는 값. 기기 키를 쓸 수 없으면 기기 ID는 없다.
pub(crate) fn identity_json(settings: &NetworkSettings) -> Value {
    json!({
        // 주 스레드는 기기 키 파일을 읽지 않는다. 서비스가 시작할 때 읽어 둔 값을 쓴다.
        "device_id": serving().map_or_else(|| TastyHost.device_id().ok(), NetworkNodes::known_device_id),
        "network_role": settings.role.as_str(),
        "network_labels": settings.labels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_identity_carries_the_device_id_role_and_labels() {
        let shown = identity_json(&NetworkSettings {
            labels: vec!["os.linux".into()],
            ..Default::default()
        });
        assert_eq!(shown["network_role"], "leaf");
        assert_eq!(shown["network_labels"], json!(["os.linux"]));
        assert_eq!(shown["device_id"].as_str().map(str::len), Some(64));
    }
}
