//! 자동 완성 입력과 이동 버튼을 조합한 경로 필드.
//! 호출자가 입력·편집·선택 상태와 고유 ID, 아이콘을 제공한다.
//! 확정 결과는 경로 문자열이며 파일·디렉터리 해석과 실제 이동은 호출자가 맡는다.

use tasty_type_appearance::theme::Theme;

use crate::AutoCompleteAction;
use crate::controls::control::ControlSize;
use crate::controls::icon_button::IconPainter;

/// `PathField::show` 한 프레임의 확정 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathFieldOutcome {
    /// 확정 없음(편집 중 / 무입력).
    None,
    /// 경로 확정 — 이동해야 할 경로 문자열. active 후보 행 Enter/클릭이면 그 경로, 아니면
    /// 현재 버퍼. Go 클릭도 현재 버퍼를 확정한다.
    Navigate(String),
    /// 원복(Esc 또는 확정 없는 포커스 이탈) — 위젯이 `buffer` 를 `current_path` 로 되돌렸다.
    Revert,
}

/// 확정한 입력의 결과를 기다리는 상태. 필드는 입력한 경로를 그대로 두고 포커스가 없어도 포커스
/// 테두리를 유지한다. 원복·취소는 호출자가 정한다.
#[derive(Clone, Copy, Debug)]
pub struct PathFieldPending<'a> {
    /// 뒤 칸에 Spinner 를 보일 때 그 변 길이. 기다림이 아직 짧아 보이지 않을 때는 `None` 이다.
    pub spinner: Option<f32>,
    /// Spinner 도움말.
    pub tooltip: &'a str,
}

/// 편집/이동 결정(내부). `decide` 가 산출한다.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Decision {
    None,
    /// 현재 버퍼로 이동(active 행 없이 Enter, 또는 Go 클릭).
    NavigateBuffer,
    /// 선택된 후보 경로로 이동(행 클릭 / Enter-on-active).
    NavigatePick(String),
    /// 원복(Esc, 또는 확정 없는 포커스 이탈).
    Revert,
}

/// Esc, 후보 확정, 버퍼 확정, Go 클릭, 포커스 이탈 순서로 처리한다.
/// Go 클릭이 같은 프레임에 포커스도 해제하므로 이동 확정을 포커스 이탈에 따른 원복보다 먼저 처리한다.
fn decide(action: &AutoCompleteAction, lost_focus: bool, go_clicked: bool) -> Decision {
    match action {
        AutoCompleteAction::Cancel => Decision::Revert,
        AutoCompleteAction::Pick(path) => Decision::NavigatePick(path.clone()),
        AutoCompleteAction::Submit => Decision::NavigateBuffer,
        _ if go_clicked => Decision::NavigateBuffer,
        AutoCompleteAction::None | AutoCompleteAction::Edited if lost_focus => Decision::Revert,
        AutoCompleteAction::None | AutoCompleteAction::Edited => Decision::None,
    }
}

/// PathField 빌더. 프레젠테이션 설정만 담고, 상태(`buffer`/`editing`/`active`)는 `show` 인자.
pub struct PathField<'a> {
    id_salt: &'a str,
    placeholder: &'a str,
    empty_label: &'a str,
    /// 트리거·드롭다운 폭(Go 버튼 포함 총폭). `None` 이면 가용 폭.
    width: Option<f32>,
    /// 후보 필터 모드. 기본 `Substring`(디자인 typeahead).
    match_mode: crate::MatchMode,
    /// 매치 구간 highlight. 기본 `true`.
    highlight: bool,
    /// 드롭다운 최대 높이 override. `None` 이면 `theme.autocomplete_max_height()`.
    max_dropdown_height: Option<f32>,
    /// 트리거 leading 아이콘(per-surface: folderOpen / file).
    leading_icon: Option<IconPainter<'a>>,
    /// 후보 행 공통 leading 아이콘(미지정 시 `leading_icon` 재사용).
    row_icon: Option<IconPainter<'a>>,
    /// Go(arrow-right) 아이콘(per-surface baked/glyph 주입).
    go_icon: Option<IconPainter<'a>>,
    /// Go 버튼 hover tooltip(디자인 aria-label 대체). `None` 이면 tooltip 없음.
    go_tooltip: Option<&'a str>,
    /// 이번 프레임에 입력칸에 포커스를 주고 글자 전체를 고른다(주소창 포커스 단축키).
    focus: bool,
    /// 확정한 입력의 결과를 기다린다.
    pending: Option<PathFieldPending<'a>>,
    display_nfc: bool,
}

impl<'a> PathField<'a> {
    pub fn new(id_salt: &'a str) -> Self {
        Self {
            id_salt,
            placeholder: "",
            empty_label: "",
            width: None,
            match_mode: crate::MatchMode::Substring,
            highlight: true,
            max_dropdown_height: None,
            leading_icon: None,
            row_icon: None,
            go_icon: None,
            go_tooltip: None,
            focus: false,
            pending: None,
            display_nfc: false,
        }
    }

    /// 이번 프레임에 입력칸에 포커스를 주고 글자 전체를 고른다. 바로 고쳐 쓰거나 지울 수 있다.
    pub fn focus(mut self, focus: bool) -> Self {
        self.focus = focus;
        self
    }

    /// 비편집 주소만 NFC로 그린다. 원문 버퍼·후보·확정값은 유지하고 합성 표시에서 편집 진입 시 원문 전체를 고른다.
    /// 기본은 false로, 다른 소비자의 표시·클릭 동작은 바꾸지 않는다.
    pub fn display_nfc(mut self, enabled: bool) -> Self {
        self.display_nfc = enabled;
        self
    }

    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }

    /// 후보 0개일 때 드롭다운에 표시할 비상호작용 라벨(예: "No matching path").
    pub fn empty_label(mut self, empty_label: &'a str) -> Self {
        self.empty_label = empty_label;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// 기본은 Substring. 필터 없이 전체 후보를 보이려면 None을 사용한다.
    pub fn match_mode(mut self, match_mode: crate::MatchMode) -> Self {
        self.match_mode = match_mode;
        self
    }

    /// 매치 구간 highlight — 기본 `true`.
    pub fn highlight(mut self, highlight: bool) -> Self {
        self.highlight = highlight;
        self
    }

    /// 드롭다운 최대 높이(logical px) override.
    pub fn max_dropdown_height(mut self, max_height: f32) -> Self {
        self.max_dropdown_height = Some(max_height);
        self
    }

    /// 트리거 leading 아이콘 painter(text-muted/icon-fg 색으로 호출됨).
    pub fn leading_icon(mut self, icon: IconPainter<'a>) -> Self {
        self.leading_icon = Some(icon);
        self
    }

    /// 후보 행 공통 leading 아이콘 painter. 미지정 시 `leading_icon` 을 재사용한다.
    pub fn row_icon(mut self, row_icon: IconPainter<'a>) -> Self {
        self.row_icon = Some(row_icon);
        self
    }

    /// Go(arrow-right) 아이콘 painter.
    pub fn go_icon(mut self, go_icon: IconPainter<'a>) -> Self {
        self.go_icon = Some(go_icon);
        self
    }

    /// 호출자가 번역한 Go 버튼 도움말. 지정하지 않으면 표시하지 않는다.
    pub fn go_tooltip(mut self, go_tooltip: &'a str) -> Self {
        self.go_tooltip = Some(go_tooltip);
        self
    }

    /// 확정한 입력의 결과를 기다리는 동안의 모양. `None` 이면 평상시다.
    pub fn pending(mut self, pending: Option<PathFieldPending<'a>>) -> Self {
        self.pending = pending;
        self
    }

    /// 트리거(AutoComplete) + Go 버튼을 한 행에 그리고 편집/이동/원복 결정을 반환한다.
    ///
    /// - `buffer`: 편집 버퍼(트리거 텍스트). 원복 시 위젯이 `current_path` 로 되돌린다.
    /// - `editing`: 편집모드(=트리거 포커스). 위젯이 매 프레임 갱신한다.
    /// - `active`: keyboard-active 행 index(필터된 가시 목록 기준). 닫히면 리셋된다.
    /// - `candidates`: 후보 경로(최신순). 빈 슬라이스면 드롭다운은 empty 행만.
    /// - `current_path`: 원복 대상(캐노니컬 현재 경로).
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        self,
        ui: &mut egui::Ui,
        theme: &Theme,
        buffer: &mut String,
        editing: &mut bool,
        active: &mut Option<usize>,
        candidates: &[&str],
        current_path: &str,
    ) -> PathFieldOutcome {
        let total_w = self.width.unwrap_or_else(|| ui.available_width());
        let gap = theme.spacing_sm.value();
        let go_side = ControlSize::Sm.height(theme);
        let field_w = (total_w - go_side - gap).max(0.0);

        let leading = self.leading_icon;
        let row = self.row_icon.or(self.leading_icon);
        let idle_text = if self.display_nfc && !*editing && !self.focus {
            match crate::display_nfc(buffer) {
                std::borrow::Cow::Owned(text) => Some(text),
                std::borrow::Cow::Borrowed(_) => None,
            }
        } else {
            None
        };

        let mut outcome = PathFieldOutcome::None;
        let tooltip = self.pending.map_or("", |p| p.tooltip);
        let spinner = |ui: &mut egui::Ui, rect: egui::Rect, _: egui::Color32| {
            crate::Spinner::new()
                .color(theme.spinner_indicator().to_egui())
                .paint_in(ui, theme, rect);
            ui.interact(
                rect,
                ui.scope_id().with("path_field_pending"),
                egui::Sense::hover(),
            )
            .on_hover_text(tooltip);
        };

        crate::controls::inline_row::inline_row(ui, None, theme.input_height(), |ui| {
            ui.spacing_mut().item_spacing.x = gap;

            let mut ac = crate::AutoComplete::new(self.id_salt)
                .idle_text(idle_text.as_deref())
                .mono(true)
                .match_mode(self.match_mode)
                .highlight(self.highlight)
                .placeholder(self.placeholder)
                .empty_label(self.empty_label)
                .width(field_w);
            if let Some(icon) = leading {
                ac = ac.icon(icon);
            }
            if let Some(icon) = row {
                ac = ac.row_icon(icon);
            }
            if let Some(mh) = self.max_dropdown_height {
                ac = ac.max_dropdown_height(mh);
            }
            if !*editing {
                ac = ac.trigger_text_color(theme.text_secondary().to_egui());
            }
            if let Some(pending) = self.pending {
                ac = ac.focus_look(true);
                if let Some(size) = pending.spinner {
                    ac = ac.trailing(&spinner, size);
                }
            }
            let out = ac.show(ui, theme, buffer, candidates, active);
            if self.focus || (idle_text.is_some() && out.response.gained_focus()) {
                focus_all(ui.ctx(), &out.response, buffer);
            }

            // 창 포커스가 없는 재그리기에서도 편집 상태를 유지하도록 egui Memory의 위젯 포커스를 읽는다.
            // viewport 포커스에 따라 달라지는 has_focus는 편집 상태 판단에 사용하지 않는다.
            *editing = out.response.ctx.memory(|m| m.has_focus(out.response.id));

            let go_clicked = if let Some(go) = self.go_icon {
                let mut resp = crate::IconButton::new()
                    .size(ControlSize::Sm)
                    .show(ui, theme, go);
                if let Some(tip) = self.go_tooltip {
                    resp = resp.on_hover_text(tip);
                }
                resp.clicked()
            } else {
                false
            };

            outcome = match decide(&out.action, out.response.lost_focus(), go_clicked) {
                Decision::None => PathFieldOutcome::None,
                Decision::NavigateBuffer => PathFieldOutcome::Navigate(buffer.clone()),
                Decision::NavigatePick(path) => {
                    *buffer = path.clone();
                    PathFieldOutcome::Navigate(path)
                }
                Decision::Revert => {
                    *buffer = current_path.to_string();
                    out.response.surrender_focus();
                    PathFieldOutcome::Revert
                }
            };
        });

        if !*editing {
            *active = None;
        }
        outcome
    }
}

/// 입력칸에 포커스를 주고 글자 전체를 고른다.
fn focus_all(ctx: &egui::Context, response: &egui::Response, buffer: &str) {
    response.request_focus();
    if let Some(mut state) = egui::TextEdit::load_state(ctx, response.id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(buffer.chars().count()),
            )));
        state.store(ctx, response.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_submit_navigates_buffer() {
        // active 행 없이 Enter → 현재 버퍼 이동.
        assert_eq!(
            decide(&AutoCompleteAction::Submit, true, false),
            Decision::NavigateBuffer
        );
    }

    #[test]
    fn decide_pick_navigates_row_path() {
        // active 행 Enter / 행 클릭 → 그 후보 경로 이동(확정 문자열 직접).
        assert_eq!(
            decide(
                &AutoCompleteAction::Pick("/docs/readme.md".to_string()),
                true,
                false
            ),
            Decision::NavigatePick("/docs/readme.md".to_string())
        );
    }

    #[test]
    fn decide_cancel_reverts() {
        // Esc → 원복(포커스 유지/이탈 무관).
        assert_eq!(
            decide(&AutoCompleteAction::Cancel, false, false),
            Decision::Revert
        );
        assert_eq!(
            decide(&AutoCompleteAction::Cancel, true, false),
            Decision::Revert
        );
        // Esc 는 Go 클릭보다도 우선.
        assert_eq!(
            decide(&AutoCompleteAction::Cancel, true, true),
            Decision::Revert
        );
    }

    #[test]
    fn decide_blur_without_confirm_reverts() {
        // 확정 없이 포커스만 잃으면 편집 취소 → 원복.
        assert_eq!(
            decide(&AutoCompleteAction::None, true, false),
            Decision::Revert
        );
        assert_eq!(
            decide(&AutoCompleteAction::Edited, true, false),
            Decision::Revert
        );
    }

    #[test]
    fn decide_typing_is_none() {
        // 포커스 유지 중 편집/무입력 → 무동작(드롭다운 열림 유지).
        assert_eq!(
            decide(&AutoCompleteAction::None, false, false),
            Decision::None
        );
        assert_eq!(
            decide(&AutoCompleteAction::Edited, false, false),
            Decision::None
        );
    }

    #[test]
    fn decide_go_click_navigates_buffer_over_blur_revert() {
        // Go 클릭은 같은 프레임 blur 를 유발하지만 이동 확정이다(원복 아님).
        assert_eq!(
            decide(&AutoCompleteAction::None, true, true),
            Decision::NavigateBuffer
        );
        assert_eq!(
            decide(&AutoCompleteAction::Edited, true, true),
            Decision::NavigateBuffer
        );
        // 행 확정(Pick)이 있으면 Go 보다 그 경로가 우선.
        assert_eq!(
            decide(&AutoCompleteAction::Pick("/a".to_string()), true, true),
            Decision::NavigatePick("/a".to_string())
        );
    }

    /// 포커스 요청이 있는 프레임에 편집 상태가 되고 경로 전체를 고른다. 요청이 없으면 편집하지 않는다.
    #[test]
    fn a_focus_request_edits_with_the_whole_path_selected() {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let ctx = tasty_egui_theme::new_context();
        let mut buffer = String::from("/home/me/한글");
        let mut editing = false;
        let mut active = None;
        let mut run = |focus: bool, editing: &mut bool| {
            let mut id = None;
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        PathField::new("t").focus(focus).show(
                            ui,
                            &theme,
                            &mut buffer,
                            editing,
                            &mut active,
                            &[],
                            "/home/me/한글",
                        );
                        id = ui.ctx().memory(|m| m.focused());
                    })
                });
            })
            .textures_delta
            .clear();
            id
        };
        run(false, &mut editing);
        assert!(!editing);
        let focused = run(true, &mut editing).expect("the field takes the focus");
        assert!(editing);
        let range = egui::TextEdit::load_state(&ctx, focused)
            .and_then(|s| s.cursor.char_range())
            .expect("a selection");
        let chars = "/home/me/한글".chars().count();
        assert_eq!(range.primary.index.max(range.secondary.index).0, chars);
        assert_eq!(range.primary.index.min(range.secondary.index).0, 0);
    }
}
