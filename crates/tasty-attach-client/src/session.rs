use std::collections::HashSet;

/// Reconnecting에서는 mirror와 scrollback을 남기고 연결만 교체한다.
/// Disconnected는 저장된 원격 행이 형상을 남긴 채 연결 없이 기다리는 상태다(재연결 시간을 넘겼거나
/// 사용자가 끊었다). 완전히 닫힌 세션은 목록에서 제거하므로 Closed 상태는 두지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Connected,
    Reconnecting,
    Disconnected,
}

/// 성공한 사용자 요청의 다음 delta에 한 번 적용할 로컬 포커스 의도.
#[derive(Debug, Clone)]
pub enum PendingOpFocus {
    OpenWorkspace {
        activate: bool,
    },
    NewResource,
    /// 옛 포커스가 사라졌으면 우선순위 순서의 원격 ID 후보 중 남은 surface를 선택한다.
    Close {
        candidates: Vec<u32>,
    },
}

/// 회신을 기다리는 에이전트 요청 ID. 회신·원문 요청 만료·재연결 때 제거한다.
#[derive(Debug, Default)]
pub struct AgentRequests {
    /// forward 한 구조 op 의 op_id(`PendingStructuralForward::silent_failure`).
    pub structural: HashSet<u64>,
    /// 원격 markdown 원문 요청의 request_id(`PendingMarkdownContentForward::agent_origin`).
    markdown: HashSet<u64>,
}

impl AgentRequests {
    pub fn note_structural(&mut self, agent_origin: bool, op_id: u64) {
        if agent_origin {
            self.structural.insert(op_id);
        }
    }

    pub fn forget_structural(&mut self, op_id: u64) {
        self.structural.remove(&op_id);
    }

    pub fn note_markdown(&mut self, agent_origin: bool, request_id: u64) {
        if agent_origin {
            self.markdown.insert(request_id);
        }
    }

    pub fn take_markdown(&mut self, request_id: u64) -> bool {
        self.markdown.remove(&request_id)
    }

    pub fn clear(&mut self) {
        self.structural.clear();
        self.markdown.clear();
    }
}

/// 서버 workspace 닫기 요청의 진행. 한 연결에서 하나만 기다린다.
/// 성공 회신을 받은 연결만 `Closed`가 되며, 회신 전 단절은 결과를 모르는 것으로 본다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkspaceClose {
    #[default]
    Idle,
    /// 보낸 op_id의 회신을 기다린다.
    Pending(u64),
    /// 보낸 op_id의 회신을 기다리던 전송이 끝나 결과를 모른다고 이미 알렸다. 같은 요청을 다시 알리지
    /// 않는다. 늦게 적용되는 그 op의 회신은 `Pending`처럼 반영한다. 새 전송을 설치하면 `Idle`이 된다.
    Unanswered(u64),
    /// 서버가 workspace를 닫았다고 회신했다. 이 mirror는 재연결하지 않고 정리한다.
    Closed,
}

impl WorkspaceClose {
    /// 구조 변경 회신을 반영한다. 기다리던 op가 아니면 바뀌지 않는다.
    pub fn settle(&mut self, op_id: u64, ok: bool) {
        if matches!(*self, WorkspaceClose::Pending(id) | WorkspaceClose::Unanswered(id) if id == op_id)
        {
            *self = if ok {
                WorkspaceClose::Closed
            } else {
                WorkspaceClose::Idle
            };
        }
    }
}
