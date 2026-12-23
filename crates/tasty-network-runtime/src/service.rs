//! 역할과 라벨, 구성의 진행 상태를 든 서비스.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use tasty_network_nodes::NodeInfo;
use tasty_settings::NetworkSettings;
use tasty_utils::local_path::LocalPathExt as _;

use crate::{Below, Host, Refusal};

/// 구성 한 번의 진행 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Run {
    Running {
        config_id: String,
    },
    /// 끝난 구성이나 라벨 재조회. `summary`는 구성의 진행 상태를 묻는 요청의 답이다.
    Finished {
        config_id: String,
        summary: Value,
    },
}

pub(crate) struct Inner {
    host: Box<dyn Host>,
    /// 이 머신 아래의 머신들. 접속 스레드가 나눠 쓴다.
    pub(crate) below: Arc<dyn Below>,
    settings: Mutex<NetworkSettings>,
    pub(crate) run: Mutex<Option<Run>>,
    /// 기기 ID 기록 파일을 읽고 고쳐 쓰는 동안 쥔다.
    pub(crate) peers_file: Mutex<()>,
    /// 소속 파일을 읽고 고쳐 쓰는 동안 쥔다.
    pub(crate) membership_file: Mutex<()>,
    /// 흐름상 하위로 열어 둔 채널.
    pub(crate) channels: crate::channels::Channels,
    /// 위 방향: "위로 올릴 목록"과 주기 통신.
    pub(crate) upward: crate::poll::Upward,
    /// 주 스레드가 읽는 네트워크 상태의 사본.
    pub(crate) view: Mutex<crate::view::View>,
}

/// 이 프로세스의 네트워크 노드 서비스. 복제본은 같은 상태를 본다.
#[derive(Clone)]
pub struct NetworkNodes {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl NetworkNodes {
    /// 기본 설정(leaf)으로 시작하는 서비스. 데이터 폴더의 네트워크 상태는 따로 띄운 스레드가 읽는다. 그
    /// 읽기가 끝나기 전의 조회는 `state_loading`으로 거절된다.
    pub fn new(host: impl Host, below: Arc<dyn Below>) -> Self {
        let service = Self {
            inner: Arc::new(Inner {
                host: Box::new(host),
                below,
                settings: Mutex::new(NetworkSettings::default()),
                run: Mutex::new(None),
                peers_file: Mutex::new(()),
                membership_file: Mutex::new(()),
                channels: crate::channels::Channels::default(),
                upward: crate::poll::Upward::default(),
                view: Mutex::default(),
            }),
        };
        let loader = service.clone();
        let spawned = std::thread::Builder::new()
            .name("network-state".into())
            .spawn(move || loader.load_view());
        if let Err(error) = spawned {
            tracing::warn!(%error, "the network state thread did not start; the state stays unread");
        }
        service
    }

    /// 설정의 `[network]` 절을 옮긴다. 검사를 통과하지 못한 값은 기본값으로 바꾼다.
    pub fn apply(&self, settings: &NetworkSettings) {
        let settings = match settings.validate() {
            Ok(()) => settings.clone(),
            Err(error) => {
                tracing::warn!("{error}; the network node uses the default settings");
                NetworkSettings::default()
            }
        };
        *lock(&self.inner.settings) = settings;
        // 역할이 바뀌면 주기 통신이 돌아야 하는지도 바뀐다.
        self.refresh_polling();
    }

    pub(crate) fn settings(&self) -> NetworkSettings {
        lock(&self.inner.settings).clone()
    }

    /// 이 기기의 ID. 기기 키를 처음 쓸 때 파일을 읽을 수 있어 네트워크 스레드만 부른다. 주 스레드가
    /// 부르는 자리는 사본(`seen_device_id`)을 쓴다.
    pub(crate) fn device_id(&self) -> Result<String, Refusal> {
        crate::view::off_main("a read of the device key");
        self.inner
            .host
            .device_id()
            .map_err(|error| Refusal::new("no_device_key", error))
    }

    /// 그래프와 기기 ID 기록을 두는 폴더.
    pub(crate) fn dir(&self) -> Result<PathBuf, Refusal> {
        self.inner
            .host
            .data_home()
            .map(|home| home.join_local(crate::store::DIR))
            .ok_or_else(|| Refusal::new("no_data_home", "the Tasty data home is unknown"))
    }

    /// 평소의 답에 싣는 이 노드의 정보.
    pub(crate) fn self_info(&self, device_id: String) -> NodeInfo {
        self.info_with(&self.settings(), device_id)
    }

    /// 준 설정으로 만든 이 노드의 정보. 구성은 시작할 때의 설정으로 끝까지 간다.
    pub(crate) fn info_with(&self, settings: &NetworkSettings, device_id: String) -> NodeInfo {
        NodeInfo {
            device_id,
            role: settings.role.as_str().to_string(),
            version: Some(self.inner.host.version()),
            labels: Some(settings.labels.clone()),
            stop: None,
        }
    }
}
