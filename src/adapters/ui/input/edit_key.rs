//! 창에서 보류한 편집 키의 재생과 WebView 편집 전달.
use std::time::Instant;
pub(crate) use tasty_view::edit_key::{
    Capability, EditBindings, EditKey, Verdict, edit_binding, verdict,
};

/// 붙잡은 키의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// 편집이 실제로 일어났다. 원래 키는 소비한다.
    Acted,
    /// 편집이 일어나지 않았다. 원래 키를 한 번 재생한다.
    NotActed,
    /// 결과가 오지 않았다. 보류를 만들 때 정한 규칙(`replays_on_timeout`)이 재생 여부를 정한다.
    TimedOut,
    /// 결과가 오기 전에 대상이 사라지거나 바뀌었다. 실행 여부를 모르므로 재생하지 않는다.
    TargetGone,
}

/// `Hold`인 원래 키와 그 뒤에 온 같은 창의 입력. 결과가 나면 [`Self::resolve`]가 풀어 준다.
#[derive(Debug)]
pub(crate) struct EditKeyHold<E> {
    original: E,
    edit: EditKey,
    queued: Vec<LineItem<E>>,
    replays_on_timeout: bool,
}

/// 보류 줄에 선 입력 하나. 창 사건과 debug 주입이 한 줄에 도착한 순서대로 서고, 재생 때 각자 창 입구를 다시 지난다.
#[derive(Debug)]
pub(crate) enum LineItem<E> {
    /// 창 사건과 그것이 창에 처음 도착한 시각. 재생한 사건의 더블탭·힌트 홀드는 처리 시각이 아니라 이 시각으로
    /// 판정한다.
    Event(E, Instant),
    /// debug 입력 주입 하나(`debug_input::DebugInput`). 재생 때 그 창의 debug 주입 입구를 다시 지난다.
    #[cfg(debug_assertions)]
    Debug(crate::view::main::keys::debug_input::DebugInput),
}

impl<E> LineItem<E> {
    /// 창 사건이면 그 사건.
    #[cfg(test)]
    pub(crate) fn event(&self) -> Option<&E> {
        match self {
            Self::Event(event, _) => Some(event),
            #[cfg(debug_assertions)]
            Self::Debug(_) => None,
        }
    }

    /// 창 사건이면 그 도착 시각. debug 주입은 시각이 없다.
    pub(crate) fn arrived_at(&self) -> Option<Instant> {
        match self {
            Self::Event(_, at) => Some(*at),
            #[cfg(debug_assertions)]
            Self::Debug(_) => None,
        }
    }
}

/// 보류를 푼 결과. `replay`는 다음 처리자에 한 번 줄 원래 키이고 편집 판정을 다시 하지 않는다. 원래 키는 편집 키
/// 누름이라 더블탭·힌트 홀드 판정에 시각을 쓰지 않으므로 시각을 두지 않는다. `queued`는 보류 중에 온 입력으로,
/// 받은 순서대로 평소 입구(판정 포함)로 다시 처리한다.
#[derive(Debug)]
pub(crate) struct Release<E> {
    pub(crate) replay: Option<(E, EditKey)>,
    pub(crate) queued: Vec<LineItem<E>>,
}

impl<E> Release<E> {
    /// 줄 선 창 사건 가운데 가장 이른 도착 시각(X11 관찰 정리, `explorer_ime`). 줄 순서와 도착 순서는 다를 수 있다(앞에
    /// 다시 넣은 재판정 키, 재생이 다시 세운 사건).
    pub(crate) fn oldest_queued_at(&self) -> Option<Instant> {
        self.queued.iter().filter_map(LineItem::arrived_at).min()
    }

    /// 줄 선 창 사건 하나를 그 도착 시각과 함께 끝에 더한다.
    pub(crate) fn push(&mut self, event: E, at: Instant) {
        self.queued.push(LineItem::Event(event, at));
    }

    /// 줄 선 입력 하나를 끝에 더한다.
    pub(crate) fn push_item(&mut self, item: LineItem<E>) {
        self.queued.push(item);
    }

    /// 원래 키와 줄 선 입력.
    pub(crate) fn split(self) -> (Option<(E, EditKey)>, Vec<LineItem<E>>) {
        (self.replay, self.queued)
    }

    /// 줄 선 창 사건만 순서대로.
    #[cfg(test)]
    pub(crate) fn queued_events(&self) -> Vec<E>
    where
        E: Clone,
    {
        self.queued
            .iter()
            .filter_map(LineItem::event)
            .cloned()
            .collect()
    }

    /// 줄 선 창 사건과 그 도착 시각만 순서대로.
    #[cfg(test)]
    pub(crate) fn queued_arrivals(&self) -> Vec<(E, Instant)>
    where
        E: Clone,
    {
        self.queued
            .iter()
            .filter_map(|item| Some((item.event()?.clone(), item.arrived_at()?)))
            .collect()
    }

    /// 시험이 만드는 값: 줄 선 창 사건과 그 도착 시각. 시각이 모자라면 지금이다.
    #[cfg(test)]
    pub(crate) fn of_events(
        replay: Option<(E, EditKey)>,
        queued: Vec<E>,
        at: Vec<Instant>,
    ) -> Self {
        let at = at.into_iter().map(Some).chain(std::iter::repeat(None));
        let queued = queued
            .into_iter()
            .zip(at)
            .map(|(event, at)| LineItem::Event(event, at.unwrap_or_else(Instant::now)))
            .collect();
        Self { replay, queued }
    }
}

impl<E> EditKeyHold<E> {
    /// `replays_on_timeout`는 시간 초과면 대상이 그 편집을 실행하지 않았음이 보장되는지다(편집을
    /// 거둬들였거나 읽기가 끝나지 않았다). 실행됐을 수 있는 대상(결과를 회신하는 플러그인)은 false로
    /// 만들어, 시간 초과에 두 번 실행하지 않도록 키를 소비하고 경고를 남긴다.
    pub(crate) fn new(original: E, edit: EditKey, replays_on_timeout: bool) -> Self {
        Self {
            original,
            edit,
            queued: Vec::new(),
            replays_on_timeout,
        }
    }

    pub(crate) fn edit(&self) -> EditKey {
        self.edit
    }

    /// 보류 중에 온 입력 하나를 받은 순서대로 붙잡는다.
    pub(crate) fn queue_item(&mut self, item: LineItem<E>) {
        self.queued.push(item);
    }

    /// 줄 선 창 사건 가운데 가장 이른 도착 시각(X11 관찰 정리, `explorer_ime`). 줄 순서와 도착 순서는 다를 수 있다(앞에
    /// 다시 넣은 재판정 키, 재생이 다시 세운 사건).
    pub(crate) fn oldest_queued_at(&self) -> Option<Instant> {
        self.queued.iter().filter_map(LineItem::arrived_at).min()
    }

    /// 붙잡은 이벤트가 있다. 뒤에 온 이벤트가 이들을 앞지르지 않게 줄을 세울 때 본다.
    pub(crate) fn has_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    pub(crate) fn resolve(self, outcome: Outcome) -> Release<E> {
        let replay = match outcome {
            Outcome::Acted | Outcome::TargetGone => false,
            Outcome::NotActed => true,
            Outcome::TimedOut if self.replays_on_timeout => true,
            Outcome::TimedOut => {
                tracing::warn!(
                    edit = ?self.edit,
                    "edit key result timed out; the key is consumed because the edit may have run"
                );
                false
            }
        };
        Release {
            replay: replay.then_some((self.original, self.edit)),
            queued: self.queued,
        }
    }
}

impl From<EditKey> for crate::webview::WebViewEditAction {
    fn from(edit: EditKey) -> Self {
        match edit {
            EditKey::Copy => Self::Copy,
            EditKey::Cut => Self::Cut,
            EditKey::Paste => Self::Paste,
        }
    }
}

#[cfg(test)]
#[path = "tests/edit_key_tests.rs"]
mod tests;
