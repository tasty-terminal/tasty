//! 역할과 라벨, 구성의 진행 상태를 든 서비스.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::Value;
use tasty_network_nodes::NodeInfo;
use tasty_network_nodes::intake::Intake;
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
    pub(crate) budgets: Mutex<crate::budgets::Readings>,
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
    /// 저장된 그래프를 읽어 고쳐 쓰는 일(구성, 라벨 적기, 그래프 다시 계산)을 하나씩 하게 한다.
    pub(crate) graph_work: Mutex<()>,
    /// 마스터가 구성 명령 없이 알게 된 변화와 그것을 그래프에 적는 스레드.
    pub(crate) changes: crate::changes::Changes,
    /// 닿지 않은 구성 적용을 다시 보낼 수 있는 시각.
    pub(crate) apply_retries: Mutex<BTreeMap<String, crate::rejoin::Retry>>,
    /// 넘어온 제출을 실행으로 만드는 스레드.
    pub(crate) arrivals: crate::submit::Arrivals,
    /// 이 프로그램의 실행 기록에 닿는 자리. 프로그램이 준 뒤에 있다.
    pub(crate) records: OnceLock<Arc<dyn tasty_network_nodes::handed::RunRecords>>,
    /// 로컬 실행의 실행을 만드는 동안 쥔다.
    pub(crate) local_starts: Mutex<()>,
    /// 로컬 실행을 다시 시작해 보는 스레드가 돌고 있다.
    pub(crate) local_starter: Mutex<bool>,
    /// 전하지 못한 해제의 기록과 다시 알리는 스레드.
    pub(crate) releases: crate::release::Releases,
    /// 이 머신이 마지막으로 벗은 소속. 이탈 통지 기간 동안만 쓴다.
    pub(crate) departure: Mutex<Option<crate::leave::Departed>>,
    /// 멈춰야 하는 회차와 멈춤 확인.
    pub(crate) stops: crate::stops::Stops,
    /// 마스터에서 닿지 않는 노드. 메모리에만 있어 다시 시작하면 다시 센다.
    pub(crate) unreached: Mutex<BTreeMap<String, crate::reach::Unreached>>,
    /// 이 머신을 머신 목록에 한 번 올리는 동안 쥔다.
    pub(crate) seeding: Mutex<()>,
    /// 이 프로그램이 workflow를 맡지 않는 까닭. 맡으면 없다.
    takes_no_work: OnceLock<String>,
    /// 네트워크의 새 작업을 접수하는 문. 임시 거부가 닫는다.
    pub(crate) intake: Arc<Intake>,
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
                budgets: Mutex::default(),
                peers_file: Mutex::new(()),
                membership_file: Mutex::new(()),
                channels: crate::channels::Channels::default(),
                upward: crate::poll::Upward::default(),
                view: Mutex::default(),
                graph_work: Mutex::new(()),
                changes: crate::changes::Changes::default(),
                apply_retries: Mutex::default(),
                arrivals: crate::submit::Arrivals::default(),
                records: OnceLock::new(),
                local_starts: Mutex::new(()),
                local_starter: Mutex::default(),
                releases: crate::release::Releases::default(),
                departure: Mutex::new(None),
                stops: crate::stops::Stops::default(),
                unreached: Mutex::default(),
                seeding: Mutex::new(()),
                takes_no_work: OnceLock::new(),
                intake: Arc::default(),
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

    /// 이 프로그램이 도는 동안 네트워크에서 workflow를 맡지 않는다. 가능 여부에는 지금 받을 수 없다고 답하고,
    /// 제출은 받지 않는다. 실행 기록이 다시 시작한 뒤에 남지 않는 프로그램이 시작할 때 부른다.
    pub fn take_no_work(&self, why: String) {
        self.inner.takes_no_work.get_or_init(|| why);
    }

    /// 임시 거부를 켜거나 끈다. 켜져 있는 동안 네트워크의 새 작업을 받지 않는다. 이미 맡은 것과 소속은 그대로다.
    /// 저장하지 않으므로 시작할 때는 꺼져 있다. 바로 돌아온다. 켠 뒤에 접수되는 것이 없으려면
    /// [`Self::settle_decline_new`]까지 기다린다.
    pub fn decline_new(&self, on: bool) {
        self.inner.intake.decline(on);
    }

    pub fn declines_new(&self) -> bool {
        self.inner.intake.declines()
    }

    /// 임시 거부를 켜기 전에 접수하기 시작한 제출이 모두 정해질 때까지 기다린다. 아직 시작하지 않은 것은
    /// 접수하지 않고 거둔다. 주 스레드에서 부르지 않는다. 반환: 기다림이 끝난 그 순간에 켜져 있는가.
    pub fn settle_decline_new(&self) -> bool {
        crate::view::off_main("a wait for the submissions being taken");
        self.inner.intake.settle()
    }

    /// 제출을 받는가. 받지 않으면 그 까닭이다.
    pub(crate) fn takes_work(&self) -> Result<(), Refusal> {
        match self.inner.takes_no_work.get() {
            None => Ok(()),
            Some(why) => Err(Refusal::new("store_not_durable", why)),
        }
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
        // 자기 마스터를 거부 목록에 넣었으면 바로 소속을 벗는다. 파일을 고치므로 따로 띄운 스레드가 한다.
        self.leave_rejected_master_later();
        // 시작할 때의 파일 읽기가 설정보다 먼저 끝났으면 마스터가 내려보내다 만 구성 적용을 여기서 본다.
        self.resume_applies_later();
        self.list_this_machine_later();
    }

    /// 설정만 바꾼다. 설정이 바뀌어 하는 일은 시작하지 않는다.
    #[cfg(test)]
    pub(crate) fn set_settings_only(&self, settings: NetworkSettings) {
        *lock(&self.inner.settings) = settings;
    }

    pub(crate) fn host(&self) -> &dyn Host {
        self.inner.host.as_ref()
    }

    /// 이 서비스에 적용된 네트워크 설정의 메모리 사본.
    pub fn settings(&self) -> NetworkSettings {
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
