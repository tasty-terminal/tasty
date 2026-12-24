//! Tickets and states of requests that finish after the step that sent them may be gone.
use crate::network::NetworkRole;
use std::sync::{Arc, Weak};

/// 진행 중인 요청 하나의 표. 새로 내거나 취소하면 앞서 낸 표는 맞지 않는다.
#[derive(Default)]
pub(crate) struct Ticket(Option<Arc<()>>);

impl Ticket {
    pub(crate) fn issue(&mut self) -> Weak<()> {
        let owner = Arc::new(());
        let ticket = Arc::downgrade(&owner);
        self.0 = Some(owner);
        ticket
    }

    pub(crate) fn matches(&self, ticket: &Weak<()>) -> bool {
        self.0
            .as_ref()
            .is_some_and(|owner| Weak::ptr_eq(&Arc::downgrade(owner), ticket))
    }

    pub(crate) fn cancel(&mut self) {
        self.0 = None;
    }
}

/// 연습 공간을 만들지 못한 까닭. 사용자가 할 일이 정해진 것은 따로 나눈다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// 확인한 마스터와의 연결이 끝났다. 다시 확인해야 한다.
    CheckEnded,
    /// 확인한 뒤 프로필이 다른 Tasty를 가리키게 됐다. 다시 확인해야 한다.
    TargetChanged,
    /// 만든 workspace가 이미 열려 있다.
    AlreadyOpen,
    /// 마스터가 제때 답하지 않았다.
    NoAnswer,
    /// 번역하지 않은 까닭. 알 수 없으면 없다.
    Other(Option<String>),
}

impl SetupError {
    /// 다시 시도해도 같은 결과라 마스터를 다시 확인해야 하는지.
    pub(crate) fn needs_new_check(&self) -> bool {
        matches!(self, Self::CheckEnded | Self::TargetChanged)
    }
}

/// 고른 프로필의 상대가 구성된 마스터인지 묻는 확인의 상태.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CheckState {
    #[default]
    Idle,
    Running,
    Failed(CheckFailure),
    /// `connected`는 그 마스터에 연결된 다른 노드의 이름이다.
    Succeeded {
        connected: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckFailure {
    NotMaster,
    /// 마스터지만 연결된 다른 노드가 없다.
    NoConnectedNode,
    /// 네트워크 기능이 없는 옛 버전이다.
    OldVersion,
    /// 닿지 않았다. 값은 까닭이다.
    Unreachable(String),
    /// `secs`초 안에 답하지 않았다.
    TimedOut {
        secs: u64,
    },
}

/// 상대가 준 답.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteAnswer {
    /// 답에 역할이 없으면 `None`이고 옛 버전으로 다룬다.
    pub role: Option<NetworkRole>,
    /// 상대 자신의 기기 ID. 상대가 마스터일 때만 있다.
    pub device: Option<String>,
    /// 상대 자신을 뺀, 연결된 노드의 이름.
    pub connected: Vec<String>,
}
