//! 네트워크 노드(마스터 · 허브 · leaf)를 이 프로그램에 잇는 자리. 실행은 `tasty-network-runtime`에
//! 있고, 여기서는 그 crate에 이 프로그램의 기기 ID · 데이터 폴더 · 버전([`TastyHost`])과 머신 목록 ·
//! 요청 채널([`ListedMachines`])을 주고, 설정이 바뀔 때 사본을 넘기고, 요청 채널이 구성 요청을 넘길
//! 서비스를 둔다.
//! 뜻은 docs/features/network-nodes/index.md에 있다.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tasty_ipc::host_call::{HostIpcInjector, InjectError};
use tasty_ipc::remote_link::{RequestClient, RequestError};
use tasty_network_runtime::{Below, Channel, Host, HostError, NetworkNodes, ReachChange, Target};
use tasty_remote_profiles::{RemoteProfile, RemoteProfiles};
use tasty_settings::NetworkSettings;

use crate::i18n::{t, t_args, t_fmt, t_fmt2};
use crate::notification::NotificationLevel;
use crate::system_notice::SystemNotice;

/// 이 프로그램이 네트워크 노드 실행에 주는 것.
struct TastyHost {
    /// 이 프로그램의 IPC 큐. 호스트가 IPC를 연 뒤에 들어온다.
    ipc: Arc<OnceLock<HostIpcInjector>>,
}

fn own_device_id() -> Result<String, String> {
    tasty_ipc::remote_link::device_key()
        .map(|key| key.id().to_string())
        .map_err(|error| error.to_string())
}

/// 이 프로그램의 IPC 큐가 낸 실패. 실행되지 않은 것이 확실하면 다른 머신이 같은 사실에 쓰는 오류로 답한다.
fn queue_error(error: InjectError) -> HostError {
    let message = error.to_string();
    let answered = |code: i32| HostError::Answered(json!({ "code": code, "message": message }));
    match error {
        InjectError::Rpc {
            code,
            message,
            data,
        } => {
            let mut error = json!({ "code": code, "message": message });
            if let Some(data) = data {
                error["data"] = data;
            }
            HostError::Answered(error)
        }
        InjectError::Refused(_) => answered(tasty_ipc::protocol::ERR_COMMAND_QUEUE_FULL),
        InjectError::Expired(_) => answered(tasty_ipc::protocol::ERR_EXPIRED_BEFORE_RUN),
        InjectError::Send(_) | InjectError::Timeout(_) | InjectError::Disconnected => {
            HostError::NoAnswer(message)
        }
    }
}

impl Host for TastyHost {
    fn device_id(&self) -> Result<String, String> {
        own_device_id()
    }

    fn call(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
        wait: Duration,
    ) -> Result<Value, HostError> {
        let not_open = || HostError::NoAnswer("this Tasty does not take requests yet".into());
        self.ipc
            .get()
            .ok_or_else(not_open)?
            .dispatch_keyed(method, params, wait, key)
            .map_err(queue_error)
    }

    fn data_home(&self) -> Option<PathBuf> {
        tasty_utils::path::tasty_home()
    }

    fn reach_changed(&self, change: &ReachChange) {
        crate::system_notice::post(reach_notice(change));
    }

    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
}

/// 소속이 있는 노드의 닿음이 바뀐 것을 알리는 시스템 알림. 닿지 않은 기간이 다르면 내용이 같아도 다른
/// 알림이다.
fn reach_notice(change: &ReachChange) -> SystemNotice {
    const SOURCE: &str = "network-nodes";
    let (name, device_id) = (change.name.as_str(), change.device_id.as_str());
    let notice = if change.reachable {
        SystemNotice::new(
            NotificationLevel::Info,
            SOURCE,
            t("network_notice.reachable_title").to_string(),
            t_fmt2("network_notice.reachable_body", name, device_id),
        )
    } else {
        let reason = match &change.reported_by {
            Some(hub) => t_fmt("network_notice.reported_by_hub", hub),
            None => change.reason.clone(),
        };
        let args = [name, reason.as_str(), device_id];
        SystemNotice::warning(
            SOURCE,
            t("network_notice.unreachable_title").to_string(),
            t_args("network_notice.unreachable_body", &args),
        )
    };
    notice.of_occurrence(change.since_ms)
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
        // 접속하기 전에 읽어 둔다. 접속하는 사이에 프로필이 바뀌면 이 채널은 낡은 것으로 보인다.
        let opened_with = ProfileState::read(profile);
        tasty_remote::transport::AttachEndpoint::profile(profile.to_string())
            .request_client(tasty_remote::browse::PROBE_TIMEOUT)
            .map(|client| {
                Box::new(Opened {
                    client,
                    profile: profile.to_string(),
                    opened_with: Mutex::new(opened_with),
                }) as Box<dyn Channel>
            })
            .map_err(|error| format!("{error:#}"))
    }

    fn this_machine(&self) -> Result<Option<String>, String> {
        tasty_machines::Machines::path()
            .and_then(|path| tasty_machines::Machines::load_from(&path))
            .map(|list| list.this_machine().map(str::to_string))
            .map_err(|error| error.to_string())
    }

    fn list_this_machine(&self) -> Result<(), String> {
        tasty_machines::Machines::path()
            .and_then(|path| {
                tasty_machines::Machines::edit(&path, tasty_machines::Machines::add_this_machine)
            })
            .map_err(|error| error.to_string())
    }

    /// attach 프로필 자신과, 바뀐 SSH 프로필을 가리키는 attach 프로필.
    fn profiles_using(&self, changed: &str) -> Vec<String> {
        attach_profiles_using(&RemoteProfiles::load(), changed)
    }
}

/// `changed`가 attach 프로필이면 그 프로필, SSH 프로필이면 그것을 가리키는 attach 프로필들.
fn attach_profiles_using(profiles: &RemoteProfiles, changed: &str) -> Vec<String> {
    profiles
        .profiles
        .iter()
        .filter(|profile| {
            profile
                .as_attach()
                .is_some_and(|attach| profile.name == changed || attach.ssh_ref() == Some(changed))
        })
        .map(|profile| profile.name.clone())
        .collect()
}

/// 채널을 열 때 본 프로필. 프로필 파일이 고쳐진 때와, 그 프로필과 그것이 가리키는 SSH 프로필의 정의다.
#[derive(Clone, PartialEq)]
struct ProfileState {
    modified: Option<SystemTime>,
    defined: Vec<RemoteProfile>,
}

impl ProfileState {
    fn modified() -> Option<SystemTime> {
        let file = RemoteProfiles::path()?;
        std::fs::metadata(file)
            .and_then(|meta| meta.modified())
            .ok()
    }

    fn read(profile: &str) -> Self {
        let modified = Self::modified();
        let profiles = RemoteProfiles::load();
        let mut defined = Vec::new();
        if let Some(own) = profiles.get(profile) {
            defined.push(own.clone());
            let linked = own.as_attach().and_then(|attach| attach.ssh_ref());
            if let Some(ssh) = linked.and_then(|name| profiles.get(name)) {
                defined.push(ssh.clone());
            }
        }
        Self { modified, defined }
    }
}

struct Opened {
    client: RequestClient,
    profile: String,
    opened_with: Mutex<ProfileState>,
}

impl Channel for Opened {
    fn device_id(&self) -> String {
        self.client.peer().device_id().to_string()
    }

    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, RequestError> {
        self.client.call(method, params, timeout)
    }

    /// 프로필 파일이 고쳐졌고 이 프로필(또는 그것이 가리키는 SSH 프로필)의 정의가 달라졌으면 낡았다.
    /// 다른 프로필만 고쳐졌으면 고쳐진 때만 새로 적어 다음에는 파일을 다시 읽지 않는다.
    fn stale(&self) -> bool {
        let mut opened_with = self
            .opened_with
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if ProfileState::modified() == opened_with.modified {
            return false;
        }
        let now = ProfileState::read(&self.profile);
        if now.defined != opened_with.defined {
            return true;
        }
        *opened_with = now;
        false
    }
}

/// 이 프로그램의 네트워크 노드 서비스. `ipc`는 이 프로그램이 자기 자신에게 요청을 넣는 큐다.
pub(crate) fn service(ipc: Arc<OnceLock<HostIpcInjector>>) -> NetworkNodes {
    NetworkNodes::new(TastyHost { ipc }, Arc::new(ListedMachines))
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
        "device_id": serving().map_or_else(|| own_device_id().ok(), NetworkNodes::known_device_id),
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

    #[test]
    fn a_node_that_stops_answering_is_a_warning_that_names_it_and_the_reason() {
        let mut change = ReachChange {
            device_id: "d1".into(),
            name: "box".into(),
            reachable: false,
            since_ms: 1,
            reason: "refused".into(),
            reported_by: None,
        };
        let lost = reach_notice(&change);
        assert_eq!(lost.level, NotificationLevel::Warning);
        for part in ["box", "refused", "d1"] {
            assert!(lost.body.contains(part), "{part} is not in {}", lost.body);
        }
        change.since_ms += 1;
        let lost_again = reach_notice(&change);
        assert_eq!(lost_again.body, lost.body);
        assert_ne!(lost_again, lost);
        change.reported_by = Some("relay-7".into());
        let below_a_hub = reach_notice(&change).body;
        assert!(below_a_hub.contains("relay-7") && !below_a_hub.contains("refused"));
        change.reachable = true;
        let back = reach_notice(&change);
        assert_eq!(back.level, NotificationLevel::Info);
        assert!(back.body.contains("box") && back.body.contains("d1"));
        assert_ne!(back.title, lost.title);
    }

    #[test]
    fn a_changed_profile_names_the_attach_profiles_that_connect_through_it() {
        let attach = |name: &str, ssh: Option<&str>| {
            let mut profile = RemoteProfile::new(name, "tasty-attach");
            if let Some(ssh) = ssh {
                profile.fields.insert("ssh_ref".into(), ssh.into());
            }
            profile
        };
        let profiles = RemoteProfiles {
            version: 1,
            profiles: vec![
                RemoteProfile::new("box", "ssh"),
                attach("box-tasty", Some("box")),
                attach("other-tasty", Some("other")),
                attach("inline", None),
            ],
        };
        // SSH 프로필이 바뀌면 그것을 가리키는 attach 프로필이다. SSH 프로필 자신은 요청 채널을 열지 않는다.
        assert_eq!(attach_profiles_using(&profiles, "box"), ["box-tasty"]);
        assert_eq!(attach_profiles_using(&profiles, "inline"), ["inline"]);
        assert!(attach_profiles_using(&profiles, "none").is_empty());
    }
}
