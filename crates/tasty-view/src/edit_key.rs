//! 복사·잘라내기·붙여넣기 키의 공통 판정. 모든 입력 대상이 이 판정을 다음 처리자(egui-winit, 터미널,
//! 페이지)보다 먼저 한 번 한다. 바인딩한 키는 실제로 동작했을 때만 소비하고, 동작하지 못했으면 원래 키를
//! 그대로 다음 처리자에 넘긴다. 키 시점에 알 수 없으면 원래 키를 붙잡아 두고 결과를 본 뒤 정한다.
//! 계약: `docs/design/policies/key-mapping.md`의 "편집 키 판정" 절.

use tasty_key_match::matches_any_binding;
use winit::keyboard::{Key, ModifiersState};

/// 공통 판정이 다루는 편집 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKey {
    Copy,
    Cut,
    Paste,
}

impl EditKey {
    /// 한 키가 여러 편집 바인딩에 걸리면 이 순서로 하나만 고른다.
    pub const ORDER: [EditKey; 3] = [Self::Copy, Self::Cut, Self::Paste];

    /// 같은 동작의 `KeybindingSettings` 필드 ID.
    pub fn field_id(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Cut => "cut",
            Self::Paste => "paste",
        }
    }
}

/// 판정에 쓰는 편집 바인딩 사본. 창마다 적용된 설정에서 만든다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditBindings {
    copy: Vec<String>,
    cut: Vec<String>,
    paste: Vec<String>,
    /// 판정할 키가 이미 편집으로 판정된 키인지(편집 보류 뒤 재생하는 원래 키). 그 키는 지금 바인딩과 무관하게 편집
    /// 키로 본다.
    judged: bool,
}

impl EditBindings {
    pub fn from_settings(kb: &tasty_settings::KeybindingSettings) -> Self {
        Self {
            copy: kb.copy.clone(),
            cut: kb.cut.clone(),
            paste: kb.paste.clone(),
            judged: false,
        }
    }

    /// 재생하는 원래 키의 판정. `judged` 면 이 키는 보류 때 판정한 편집 키다(재생 사이 설정이 바뀌어도 그 판정을 쓴다).
    pub fn with_judged(mut self, judged: bool) -> Self {
        self.judged = judged;
        self
    }

    /// 판정할 키가 이미 편집으로 판정된 키인지.
    pub fn judged(&self) -> bool {
        self.judged
    }

    /// 한 편집 동작의 바인딩 목록.
    pub fn combos(&self, edit: EditKey) -> &[String] {
        match edit {
            EditKey::Copy => &self.copy,
            EditKey::Cut => &self.cut,
            EditKey::Paste => &self.paste,
        }
    }

    /// 키가 가리키는 편집 동작 하나. `key`는 `shortcut_lookup_key`로 고른 단축키 판정 키다.
    pub fn binding(&self, key: &Key, mods: ModifiersState) -> Option<EditKey> {
        first_bound(|edit| self.combos(edit), key, mods)
    }
}

/// `KeybindingSettings`에서 키가 가리키는 편집 동작 하나. [`EditBindings::binding`]과 같은 순서다.
pub fn edit_binding(
    kb: &tasty_settings::KeybindingSettings,
    key: &Key,
    mods: ModifiersState,
) -> Option<EditKey> {
    first_bound(
        |edit| kb.get_bindings(edit.field_id()).unwrap_or(&[]),
        key,
        mods,
    )
}

fn first_bound<'a>(
    combos: impl Fn(EditKey) -> &'a [String],
    key: &Key,
    mods: ModifiersState,
) -> Option<EditKey> {
    EditKey::ORDER
        .into_iter()
        .find(|edit| matches_any_binding(combos(*edit), key, mods))
}

/// 키 시점에 대상이 그 편집을 할 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    /// 할 수 있음을 안다.
    Yes,
    /// 할 수 없음을 안다(선택 없음, 빈 클립보드, 입력칸 없음).
    No,
    /// 결과를 봐야 안다.
    Unknown,
}

/// 편집 키 하나의 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 편집 바인딩이 아니다. 키는 원래 경로로 간다.
    NoBinding,
    /// 지금 동작할 수 있다. 실행하고 키를 소비한다.
    Act(EditKey),
    /// 결과를 봐야 안다. 원래 키를 호출자의 보류 줄에 붙잡고 편집을 시도한다.
    Hold(EditKey),
    /// 지금 동작할 수 없다. 원래 키를 다음 처리자에 넘기고, 뒤 단계는 같은 키를 편집으로 다시 고르지 않는다.
    Pass(EditKey),
}

/// 바인딩과 대상 능력으로 판정한다. 능력은 바인딩이 있을 때만 묻는다.
pub fn verdict(
    binding: Option<EditKey>,
    capability: impl FnOnce(EditKey) -> Capability,
) -> Verdict {
    let Some(edit) = binding else {
        return Verdict::NoBinding;
    };
    match capability(edit) {
        Capability::Yes => Verdict::Act(edit),
        Capability::No => Verdict::Pass(edit),
        Capability::Unknown => Verdict::Hold(edit),
    }
}

#[cfg(test)]
mod tests;
