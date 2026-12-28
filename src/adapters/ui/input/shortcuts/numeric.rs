//! 설정된 슬롯·다음·이전 키로 탭, 워크스페이스, 카테고리, 일반 메인 윈도우를 전환한다.
//! 다음·이전 키가 슬롯 키와 겹치면 다음·이전을 먼저 처리한다.
//!
//! 개별 지정은 완성된 키 조합을 사용하므로 문자 키 검사보다 먼저 처리한다.
//! 나머지 설정은 번호 오버레이와 같은 [`switch_target_for`]로 대상을 고른다.
//! 사용자 포커스를 바꾸는 동작이므로 사용자 키 입력에서만 호출하며 release IPC에는 노출하지 않는다.

use crate::runtime::engine::engine_read::EngineRead;
use winit::keyboard::{Key, ModifiersState};

use crate::adapters::ui::overlays::switch_overlay::{SwitchTarget, switch_target_for};
use crate::app::engine_registry::WindowAttachment;
use crate::settings::KeybindingSettings;
use crate::state::main_window_switch::{Switch, WindowNumber};
use tasty_key_match::matches_binding;

use super::super::key_level::NumericAxis;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwitchSlot {
    Next,
    Previous,
    Index(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumericSwitch {
    pub(crate) axis: NumericAxis,
    slot: SwitchSlot,
}

impl NumericSwitch {
    /// `window_switch`가 거짓이면 이 창은 윈도우 전환에 참가하지 않아 그 축을 보지 않는다.
    pub(crate) fn capture(
        kb: &KeybindingSettings,
        key: &Key,
        mods: ModifiersState,
        categories: bool,
        window_switch: bool,
    ) -> Option<Self> {
        let (alt, extra) = tasty_key_match::token_axes(mods);
        let modifier_axis = switch_target_for(kb, mods.control_key(), mods.shift_key(), alt, extra);
        let axes = [
            (
                NumericAxis::Tab,
                SwitchTarget::Tab,
                &kb.tab_switch_modifier,
                kb.tab_next_key(),
                kb.tab_prev_key(),
                &kb.tab_switch_slot_keys[..],
            ),
            (
                NumericAxis::Workspace,
                SwitchTarget::Workspace,
                &kb.workspace_switch_modifier,
                kb.workspace_next_key(),
                kb.workspace_prev_key(),
                &kb.workspace_switch_slot_keys[..],
            ),
            (
                NumericAxis::Category,
                SwitchTarget::Category,
                &kb.category_switch_modifier,
                kb.category_next_key(),
                kb.category_prev_key(),
                &kb.category_switch_slot_keys[..],
            ),
            (
                NumericAxis::Window,
                SwitchTarget::Window,
                &kb.window_switch_modifier,
                kb.window_next_key(),
                kb.window_prev_key(),
                &kb.window_switch_slot_keys[..],
            ),
        ];
        for individual in [true, false] {
            for (axis, target, mode, next, prev, slots) in axes {
                if (axis == NumericAxis::Category && !categories)
                    || (axis == NumericAxis::Window && !window_switch)
                    || (mode == KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER) != individual
                    || (!individual && modifier_axis != Some(target))
                {
                    continue;
                }
                let matches = |binding: &str| {
                    if individual {
                        !binding.is_empty() && matches_binding(binding, key, mods)
                    } else {
                        // 설정은 `f9`·`minus` 같은 이름으로도 녹화한다. 윈도우 축은 그 이름도 받는다.
                        matches!(key, Key::Character(c) if c.as_str() == binding)
                            || (axis == NumericAxis::Window
                                && !binding.is_empty()
                                && matches_binding(&format!("{mode}+{binding}"), key, mods))
                    }
                };
                let slot = if matches(next) {
                    SwitchSlot::Next
                } else if matches(prev) {
                    SwitchSlot::Previous
                } else if let Some(index) = slots.iter().position(|binding| matches(binding)) {
                    SwitchSlot::Index(index)
                } else {
                    continue;
                };
                return Some(Self { axis, slot });
            }
        }
        None
    }

    /// 전환했거나 이미 그 대상이면 참이다. 윈도우 전환은 포커스를 직접 옮기지 않고 `focus_window`로 넘긴다.
    pub(crate) fn apply(
        self,
        state: &mut crate::state::MainViewState,
        engine: &EngineRead<'_>,
        target: &crate::state::focusing::command_target::CommandTarget,
        focus_window: &mut dyn FnMut(WindowAttachment),
    ) -> bool {
        use NumericAxis::*;
        use SwitchSlot::*;
        match (self.axis, self.slot) {
            (Tab, Next | Previous) => state.step_visible_tab_in(engine, target, self.slot == Next),
            (Tab, Index(i)) => {
                matches!(
                    state.goto_tab_in(engine, target.pane, i),
                    tasty_model::TabSwitch::Switched | tasty_model::TabSwitch::AlreadyActive
                )
            }
            (Workspace, Next | Previous) => step_target_workspace(
                state,
                engine,
                target,
                if self.slot == Next { 1 } else { -1 },
            ),
            (Workspace, Index(i)) if engine.settings.general.workspace_categories_enabled => target
                .workspace_index(engine)
                .is_some_and(|from| state.switch_workspace_in_category_of(engine, from, i)),
            (Workspace, Index(i)) => {
                if engine.workspace_at(i).is_none() {
                    return false;
                }
                state.switch_workspace(engine, i);
                true
            }
            (Category, Next | Previous) => step_target_category(
                state,
                engine,
                target,
                if self.slot == Next { 1 } else { -1 },
            ),
            (Category, Index(i)) => state.switch_to_category(engine, i),
            (Window, slot) => {
                let Some(roster) = &state.window_switch.roster else {
                    return false;
                };
                let switch = match slot {
                    Next | Previous => roster.step(slot == Next),
                    Index(i) => WindowNumber::from_slot(i).map_or(Switch::Pass, |n| roster.goto(n)),
                };
                match switch {
                    Switch::Pass => false,
                    Switch::Consume => true,
                    Switch::Focus(window) => {
                        focus_window(window);
                        true
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn apply_numeric_key(
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    kb: &KeybindingSettings,
    key: &Key,
    mods: ModifiersState,
    target: &crate::state::focusing::command_target::CommandTarget,
) -> bool {
    NumericSwitch::capture(
        kb,
        key,
        mods,
        engine.settings.general.workspace_categories_enabled,
        state.window_keys().window_switch,
    )
    .is_some_and(|command| {
        command.apply(state, engine, target, &mut |_| panic!("no window to focus"))
    })
}

/// 명령 대상 workspace 에서 다음·이전 workspace 로 옮긴다. 대상 workspace 가 없으면 하지 않는다.
fn step_target_workspace(
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    target: &crate::state::focusing::command_target::CommandTarget,
    delta: isize,
) -> bool {
    target
        .workspace_index(engine)
        .is_some_and(|from| state.step_workspace_from(engine, from, delta))
}

/// 명령 대상 workspace 의 카테고리에서 다음·이전 카테고리로 옮긴다. 대상 workspace 가 없으면 하지 않는다.
/// 카테고리 슬롯 키는 섹션 번호로 대상을 정하고 활성 workspace 를 읽지 않으므로 대상이 필요 없다.
fn step_target_category(
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    target: &crate::state::focusing::command_target::CommandTarget,
    delta: isize,
) -> bool {
    target
        .workspace_index(engine)
        .is_some_and(|from| state.step_category_from(engine, from, delta))
}
