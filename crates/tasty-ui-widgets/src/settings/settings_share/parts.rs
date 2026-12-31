//! 내보내기와 가져오기 화면이 함께 쓰는 조각: 글, 섹션 행, 모두 고르기 상자, 알림, 상세 화면의 틀.

use std::collections::BTreeSet;

use egui::{Align, Color32, Layout, Rect, UiBuilder, pos2, vec2};
use tasty_design_tokens::generated::semantic::FONT_WEIGHT_SEMIBOLD;
use tasty_egui_theme::app_fonts::ui_family_for_weight;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::{ShareCopy, ShareTone};
use crate::controls::spinner::{busy_caption_in_ink, busy_caption_width};
use crate::hub::hub_list::hub_rule as rule;
use crate::{
    Button, ButtonVariant, ControlSize, DrillDown, DrillDownView, Ground, TagVariant,
    checkbox_mixed, checkbox_wrapping, hover_tooltip_above_end, margin_all, margin_sym, tag,
    tag_width,
};

/// 글의 크기와 글꼴.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::settings) enum Face {
    /// `font-size-max` 제목.
    Title,
    /// 팝업 제목. 굵은 `font-size-max`.
    StrongTitle,
    Body,
    /// 굵은 본문.
    Strong,
    /// 정해지지 않은 값을 대신하는 글. 기울인 본문이다.
    Absent,
    Caption,
    /// 경로·버전·시각처럼 모든 언어에서 고정폭인 caption.
    Mono,
}

impl Face {
    fn size(self, theme: &Theme) -> f32 {
        match self {
            Self::Title | Self::StrongTitle => theme.font_size_max,
            Self::Body | Self::Strong | Self::Absent => theme.font_size_body,
            Self::Caption | Self::Mono => theme.font_size_caption,
        }
        .value()
    }

    pub(in crate::settings) fn line(self, theme: &Theme) -> f32 {
        self.size(theme) * theme.line_height_ui
    }

    fn job(
        self,
        ui: &egui::Ui,
        theme: &Theme,
        text: &str,
        color: Color32,
        wrap: f32,
    ) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = wrap;
        let size = self.size(theme);
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: match self {
                    Self::Mono => egui::FontId::monospace(size),
                    Self::StrongTitle | Self::Strong => egui::FontId::new(
                        size,
                        ui_family_for_weight(ui.ctx(), FONT_WEIGHT_SEMIBOLD),
                    ),
                    _ => egui::FontId::proportional(size),
                },
                color,
                line_height: Some(self.line(theme)),
                italics: self == Self::Absent,
                ..Default::default()
            },
        );
        job
    }

    pub(in crate::settings) fn width(self, ui: &egui::Ui, theme: &Theme, text: &str) -> f32 {
        let job = self.job(ui, theme, text, Color32::PLACEHOLDER, f32::INFINITY);
        ui.fonts_mut(|f| f.layout_job(job)).size().x
    }

    /// 폭 `width`에서 줄바꿈한 높이.
    pub(in crate::settings) fn height(
        self,
        ui: &egui::Ui,
        theme: &Theme,
        text: &str,
        width: f32,
    ) -> f32 {
        let job = self.job(ui, theme, text, Color32::PLACEHOLDER, width);
        ui.fonts_mut(|f| f.layout_job(job)).size().y
    }
}

/// 남은 폭에서 줄바꿈하는 글.
pub(in crate::settings) fn text(
    ui: &mut egui::Ui,
    theme: &Theme,
    words: &str,
    face: Face,
    color: Color32,
) -> egui::Response {
    let mut job = face.job(ui, theme, words, color, ui.available_width());
    // 경로와 파일 이름은 띄어쓰기가 없어도 칸 안에서 접힌다.
    job.wrap.break_anywhere = face == Face::Mono;
    paint(ui, job)
}

/// 남은 폭에서 말줄임하는 한 줄.
pub(in crate::settings) fn one_line(
    ui: &mut egui::Ui,
    theme: &Theme,
    words: &str,
    face: Face,
    color: Color32,
) -> egui::Response {
    let mut job = face.job(ui, theme, words, color, ui.available_width());
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    paint(ui, job)
}

fn paint(ui: &mut egui::Ui, job: egui::text::LayoutJob) -> egui::Response {
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.min, galley, Color32::PLACEHOLDER);
    response
}

/// `Debug`에 내지 않는 값의 자리. 이름과 설정값은 로그에 남기지 않는다.
pub(in crate::settings) struct Hidden;

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("..")
    }
}

/// 안쪽 여백 `space-lg`의 본문 칸. 폭은 `settings-content-max-width`까지고 조각 사이는 `gap`이다.
pub(in crate::settings) fn column(
    ui: &mut egui::Ui,
    theme: &Theme,
    gap: LogicalPx,
    content: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .inner_margin(margin_all(theme.spacing_lg))
        .show(ui, |ui| {
            let width = ui
                .available_width()
                .min(theme.settings_content_max_width().value());
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = gap.value();
            content(ui);
        });
}

/// 화면을 바꾸는 버튼을 키보드로 눌렀는지 따로 기억하는 페이지. 한 페이지에서 누른 것이 다른 페이지의 포커스를 옮기지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharePage {
    /// 가져오기 / 내보내기.
    Files,
    /// Tasty Hub.
    Hub,
}

/// 화면을 바꾸는 버튼을 키보드로 눌렀는지 적어 둔다. 바뀐 화면은 누른 버튼이 사라졌으므로 포커스를 새로 정한다. 포커스를 이미
/// 가진 버튼도 마우스로 누를 수 있다.
pub(in crate::settings) fn note_press(ui: &egui::Ui, page: SharePage, pressed: &egui::Response) {
    if pressed.clicked() {
        let mouse = pressed.clicked_by(egui::PointerButton::Primary);
        remember_keyboard(ui.ctx(), page, pressed.has_focus() && !mouse);
    }
}

fn keyboard_key(page: SharePage) -> egui::Id {
    egui::Id::unique(match page {
        SharePage::Files => "tasty::settings_share::keyboard_press",
        SharePage::Hub => "tasty::settings_hub::keyboard_press",
    })
}

pub(in crate::settings) fn remember_keyboard(ctx: &egui::Context, page: SharePage, keyboard: bool) {
    ctx.data_mut(|d| d.insert_temp(keyboard_key(page), keyboard));
}

/// `rect`가 위아래로 잘리지 않고 그려졌는지.
pub(in crate::settings) fn in_view(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let clip = ui.clip_rect().y_range();
    ui.is_visible() && clip.contains(rect.top()) && clip.contains(rect.bottom())
}

/// `page`에서 마지막으로 화면을 바꾼 버튼을 키보드로 눌렀으면 한 번만 참이다.
pub(in crate::settings) fn take_keyboard(ui: &egui::Ui, page: SharePage) -> bool {
    ui.is_enabled() && ui.data_mut(|d| d.remove_temp::<bool>(keyboard_key(page))) == Some(true)
}

/// 상세 화면의 틀.
pub(in crate::settings) struct Screen<'a> {
    pub(in crate::settings) page: SharePage,
    pub(in crate::settings) id: &'a str,
    /// 화면을 새로 열 때마다 다른 값. 앞서 연 화면의 스크롤 자리를 이어받지 않는다.
    pub(in crate::settings) session: u64,
    pub(in crate::settings) title: String,
    /// 뒤로 가기 줄 오른쪽의 실행 버튼.
    pub(in crate::settings) action: Option<ScreenAction>,
    /// 실행 버튼이 없는 화면에서 뒤로 가기 줄 오른쪽에 두는 진행 문구.
    pub(in crate::settings) working: Option<String>,
    pub(in crate::settings) focus: ScreenFocus,
    /// 이번 프레임에 맨 위로 스크롤한다.
    pub(in crate::settings) to_top: bool,
}

/// 이번에 그리는 상세 화면에서 포커스를 받을 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::settings) enum ScreenFocus {
    /// 키보드로 눌러 바뀐 화면이면 뒤로 가기.
    Back,
    /// 키보드로 누르지 않았어도 뒤로 가기.
    BackAlways,
    /// 키보드로 눌러 바뀐 화면이면 실행 버튼.
    Action,
    /// 누른 일이 끝나지 않았다. 아무것도 받지 않고, 키보드로 눌렀다는 것은 기억해 둔다.
    Keep,
}

pub(in crate::settings) struct ScreenAction {
    pub(in crate::settings) label: String,
    /// 진행 중이면 버튼은 비활성이다.
    pub(in crate::settings) busy: bool,
    /// 버튼 왼쪽의 진행 문구.
    pub(in crate::settings) working: Option<String>,
    /// 누를 수 없는 이유. 버튼은 비활성이고, 비어 있지 않으면 tooltip이 된다.
    pub(in crate::settings) refused: Option<String>,
}

/// 진행 중인 일. 버튼은 바로 비활성이 되고, 문구는 `motion-busy-delay`가 지난 뒤에 보인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareWait {
    pub shown: bool,
}

/// 틀에서 누른 것.
#[derive(Default)]
pub(in crate::settings) struct ScreenPress {
    pub(in crate::settings) back: bool,
    pub(in crate::settings) action: bool,
}

impl Screen<'_> {
    pub(in crate::settings) fn show(
        self,
        ui: &mut egui::Ui,
        theme: &Theme,
        copy: ShareCopy<'_>,
        content: impl FnOnce(&mut egui::Ui),
    ) -> ScreenPress {
        let keyboard = self.focus != ScreenFocus::Keep && take_keyboard(ui, self.page);
        let focus_back = match self.focus {
            ScreenFocus::Back => keyboard,
            ScreenFocus::BackAlways => true,
            ScreenFocus::Action | ScreenFocus::Keep => false,
        };
        let focus_action = keyboard && self.focus == ScreenFocus::Action;
        let to_top = self.to_top;
        let pressed = std::cell::Cell::new(false);
        let (page, action, waiting) = (self.page, self.action, self.working);
        let actions = |ui: &mut egui::Ui, theme: &Theme| {
            if let Some(word) = &waiting {
                working(ui, theme, word);
            }
            if let Some(action) = &action
                && action.show(ui, theme, page, focus_action)
            {
                pressed.set(true);
            }
        };
        let back = copy.get("settings.share.back");
        let salt = format!("{}-{}", self.id, self.session);
        let shown = DrillDown::new(&salt)
            .view(DrillDownView::Detail)
            .title(&self.title)
            .back_label(&back)
            .focus_back(focus_back)
            .show(
                ui,
                theme,
                |_, _| {},
                |ui, theme| {
                    if to_top {
                        ui.scroll_to_cursor(Some(Align::TOP));
                    }
                    column(ui, theme, theme.spacing_md, content);
                },
                Some(&actions),
            );
        if shown.back_clicked {
            remember_keyboard(ui.ctx(), page, shown.back_focused);
        }
        ScreenPress {
            back: shown.back_clicked,
            action: pressed.get(),
        }
    }
}

impl ScreenAction {
    /// 오른쪽부터 채우는 칸에 그린다.
    fn show(&self, ui: &mut egui::Ui, theme: &Theme, page: SharePage, focus: bool) -> bool {
        let button = Button::new(&self.label)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .enabled(!self.busy && self.refused.is_none())
            .request_focus(focus)
            .show(ui, theme);
        if let Some(why) = self.refused.as_ref().filter(|why| !why.is_empty()) {
            hover_tooltip_above_end(ui, theme, &button, why);
        }
        note_press(ui, page, &button);
        if let Some(word) = &self.working {
            working(ui, theme, word);
        }
        button.clicked()
    }
}

pub(in crate::settings) fn working_width(ui: &egui::Ui, theme: &Theme, word: &str) -> f32 {
    busy_caption_width(ui, theme, word, theme.icon_glyph_size_sm.value())
}

/// 스피너와 진행 문구. 폭은 내용만큼이다.
pub(in crate::settings) fn working(ui: &mut egui::Ui, theme: &Theme, word: &str) {
    working_in(ui, theme, word, ControlSize::Sm.height(theme));
}

/// [`working`]과 같은 것을 `height`인 줄의 세로 가운데에 그린다.
pub(in crate::settings) fn working_in(ui: &mut egui::Ui, theme: &Theme, word: &str, height: f32) {
    let glyph = theme.icon_glyph_size_sm.value();
    let size = vec2(working_width(ui, theme, word), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        let ink = theme.text_secondary().to_egui();
        busy_caption_in_ink(ui, theme, word, glyph, ink);
    });
}

/// 섹션을 마지막으로 저장한 곳과 때.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareSource {
    /// 파일에 적힌 플랫폼 이름.
    pub platform: String,
    pub version: String,
    /// 이 기기의 시간대로 적은 시각.
    pub at: String,
}

/// 저장된 플랫폼 이름을 보일 글로. 모르는 이름은 그대로다.
pub(in crate::settings) fn platform_name(platform: &str) -> &str {
    match platform {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "android" => "Android",
        other => other,
    }
}

impl ShareSource {
    fn platform_name(&self) -> &str {
        platform_name(&self.platform)
    }

    fn rest(&self) -> String {
        format!("{} \u{b7} {}", self.version, self.at)
    }

    fn width(&self, ui: &egui::Ui, theme: &Theme, tagged: bool) -> f32 {
        let name = self.platform_name();
        let name_w = if tagged {
            tag_width(ui, theme, name)
        } else {
            Face::Caption.width(ui, theme, name)
        };
        name_w + theme.spacing_xs.value() + Face::Mono.width(ui, theme, &self.rest())
    }

    fn show(&self, ui: &mut egui::Ui, theme: &Theme, tagged: bool) {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let muted = theme.text_muted().to_egui();
        if tagged {
            tag(ui, theme, self.platform_name(), TagVariant::Info, false);
        } else {
            one_line(ui, theme, self.platform_name(), Face::Caption, muted);
        }
        one_line(ui, theme, &self.rest(), Face::Mono, muted);
    }
}

/// 섹션 이름 앞에 놓이는 것.
pub(in crate::settings) enum Lead<'a> {
    Pick {
        id: egui::Id,
        checked: &'a mut bool,
        enabled: bool,
    },
    /// 읽을 수 없는 섹션. 체크박스 자리에 경고 글리프를 둔다.
    Unreadable,
    /// 이 플랫폼에서 쓰지 않는 섹션. 체크박스 자리를 비우고 이름을 흐리게 쓴다.
    Unused,
}

/// 섹션 한 행.
pub(in crate::settings) struct SectionRow<'a> {
    pub(in crate::settings) lead: Lead<'a>,
    pub(in crate::settings) name: &'a str,
    pub(in crate::settings) tags: &'a [String],
    /// 마지막으로 저장한 곳과, 그 플랫폼을 Tag에 담을지.
    pub(in crate::settings) source: Option<(&'a ShareSource, bool)>,
    pub(in crate::settings) reason: Option<&'a str>,
    pub(in crate::settings) lines: &'a [String],
}

impl SectionRow<'_> {
    pub(in crate::settings) fn show(self, ui: &mut egui::Ui, theme: &Theme) {
        let detail_gap = theme.label_detail_gap.value();
        let indent = theme.checkbox_size().value() + theme.spacing_sm.value();
        let (pad, width) = (theme.spacing_xs.value(), ui.available_width());

        let name_w = indent + Face::Body.width(ui, theme, self.name);
        let tags_w: f32 = self
            .tags
            .iter()
            .map(|label| theme.spacing_sm.value() + tag_width(ui, theme, label))
            .sum();
        let source_w = self
            .source
            .map(|(source, tagged)| source.width(ui, theme, tagged));
        let beside =
            source_w.is_none_or(|w| name_w + tags_w + theme.spacing_md.value() + w <= width);

        // 내용을 먼저 그려 높이를 알고, 최소 높이에 못 미치면 가운데로 내린다. 그 높이는 앞 패스의 것을 쓴다.
        let height_key = ui.scope_id().with(("settings_share_row", self.name));
        let known: Option<f32> = ui.data(|d| d.get_temp(height_key));
        let min = theme.settings_row_min_height().value();
        let one = Face::Body.line(theme);
        let slack = ((min - pad * 2.0 - known.unwrap_or(one)) * 0.5).max(0.0);
        ui.add_space(pad + slack);
        let top = ui.cursor().top();
        let SectionRow {
            lead,
            name,
            tags,
            source,
            reason,
            lines,
        } = self;
        let line = ui
            .allocate_ui_with_layout(
                vec2(width, one),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_height(one);
                    ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                    show_lead(ui, theme, lead, name);
                    for label in tags {
                        tag(ui, theme, label, TagVariant::Default, false);
                    }
                },
            )
            .response
            .rect;
        if let (Some((source, tagged)), Some(source_w)) = (source, source_w) {
            if beside {
                let at = Rect::from_min_max(
                    pos2(ui.max_rect().left() + width - source_w, line.top()),
                    pos2(ui.max_rect().left() + width, line.bottom()),
                );
                let mut right = ui.new_child(
                    UiBuilder::new()
                        .max_rect(at)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                source.show(&mut right, theme, tagged);
            } else {
                ui.add_space(detail_gap);
                ui.allocate_ui_with_layout(
                    vec2(width, Face::Caption.line(theme)),
                    Layout::left_to_right(Align::Center),
                    |ui| source.show(ui, theme, tagged),
                );
            }
        }
        let secondary = theme.text_secondary().to_egui();
        let muted = theme.text_muted().to_egui();
        let details = reason
            .map(|reason| (reason, secondary))
            .into_iter()
            .chain(lines.iter().map(|line| (line.as_str(), muted)));
        for (words, color) in details {
            ui.add_space(detail_gap);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(indent);
                text(ui, theme, words, Face::Caption, color);
            });
        }
        let height = ui.min_rect().bottom() - top;
        if known != Some(height) {
            ui.data_mut(|d| d.insert_temp(height_key, height));
            ui.request_repaint();
        }
        ui.add_space(pad + slack);
    }
}

fn show_lead(ui: &mut egui::Ui, theme: &Theme, lead: Lead<'_>, name: &str) {
    let name_ink = match lead {
        Lead::Pick {
            id,
            checked,
            enabled,
        } => {
            checkbox_wrapping(ui, theme, id, checked, name, enabled, Ground::Panel);
            return;
        }
        Lead::Unreadable => theme.text_primary(),
        Lead::Unused => theme.text_muted(),
    };
    let slot = theme.checkbox_size().value();
    let (rect, _) = ui.allocate_exact_size(vec2(slot, slot), egui::Sense::hover());
    if matches!(lead, Lead::Unreadable) {
        let glyph = theme.icon_glyph_size_sm.value();
        tasty_icons::ALERT_TRIANGLE
            .image(glyph, theme.accent_warning_raised().to_egui())
            .paint_at(
                ui,
                Rect::from_center_size(rect.center(), vec2(glyph, glyph)),
            );
    }
    text(ui, theme, name, Face::Body, name_ink.to_egui());
}

/// `ids` 가운데 골라진 상태: (모두, 일부만).
pub(in crate::settings) fn select_state(ids: &[&str], selected: &BTreeSet<String>) -> (bool, bool) {
    let count = ids.iter().filter(|id| selected.contains(**id)).count();
    (
        count > 0 && count == ids.len(),
        count > 0 && count < ids.len(),
    )
}

/// `ids`를 모두 고르거나 모두 푼다. 다른 섹션은 그대로 둔다.
pub(in crate::settings) fn select_all(ids: &[&str], on: bool, selected: &mut BTreeSet<String>) {
    for id in ids {
        if on {
            selected.insert((*id).to_owned());
        } else {
            selected.remove(*id);
        }
    }
}

/// `ids` 위의 모두 고르기 상자. 일부만 골랐으면 대시를 보인다. 보이는 글이 없는 상자는 `name`을 접근성 이름으로 쓴다.
pub(in crate::settings) fn select_all_box(
    ui: &mut egui::Ui,
    theme: &Theme,
    ids: &[&str],
    selected: &mut BTreeSet<String>,
    (label, name): (&str, &str),
    enabled: bool,
) {
    let id = ui.scope_id().with(("settings_share_all", ids));
    let (mut checked, mixed) = select_state(ids, selected);
    let response = checkbox_mixed(
        ui,
        theme,
        id,
        &mut checked,
        mixed,
        label,
        enabled,
        Ground::Panel,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::CheckBox, enabled && ui.is_enabled(), name)
    });
    if response.changed() {
        select_all(ids, checked, selected);
    }
}

/// 목록의 머리 줄. 왼쪽은 `lead`, 오른쪽은 `trailing`이고 아래에 구분선이 있다.
pub(in crate::settings) fn head_line(
    ui: &mut egui::Ui,
    theme: &Theme,
    lead: impl FnOnce(&mut egui::Ui),
    trailing: &str,
    face: Face,
) {
    let line = theme.border_width.value();
    let height = theme.settings_row_min_height().value() - line;
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        one_line(ui, theme, trailing, face, theme.text_muted().to_egui());
        let rest = ui.available_size();
        ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), lead);
    });
    rule(ui, theme);
}

/// 색 상자 하나와 그 아래의 버튼.
pub(in crate::settings) struct Notice<'a> {
    pub(in crate::settings) page: SharePage,
    pub(in crate::settings) tone: ShareTone,
    /// 비어 있으면 그리지 않는다.
    pub(in crate::settings) title: &'a str,
    pub(in crate::settings) path: Option<&'a str>,
    /// 한 줄에 한 문장씩 놓는다.
    pub(in crate::settings) body: &'a [String],
    /// 시스템이 준 문구 한 줄.
    pub(in crate::settings) detail: Option<&'a str>,
    /// 첫 버튼은 secondary, 다음은 ghost다.
    pub(in crate::settings) buttons: &'a [&'a str],
    /// 포커스를 받을 버튼의 순번.
    pub(in crate::settings) focus: Option<usize>,
    /// 버튼을 누를 수 없는 이유. 버튼의 tooltip이 된다.
    pub(in crate::settings) refused: Option<&'a str>,
    /// 이번 프레임에 이 알림이 보이도록 스크롤한다.
    pub(in crate::settings) reveal: bool,
}

/// 그린 알림.
pub(in crate::settings) struct NoticeDrawn {
    /// 누른 버튼의 순번.
    pub(in crate::settings) pressed: Option<usize>,
    /// 제목이 위아래로 잘리지 않고 화면에 그려졌다.
    pub(in crate::settings) title_shown: bool,
}

pub(crate) fn notice_box(
    ui: &mut egui::Ui,
    theme: &Theme,
    tone: ShareTone,
    title: &str,
    path: Option<&str>,
    lines: &[String],
    detail: Option<&str>,
) -> bool {
    let (glyph, ink, fill, edge) = match tone {
        ShareTone::Danger => (
            tasty_icons::ALERT_CIRCLE,
            theme.accent_danger_raised(),
            theme.tint_danger_bg(),
            theme.tint_danger_border(),
        ),
        ShareTone::Warning => (
            tasty_icons::ALERT_TRIANGLE,
            theme.accent_warning_raised(),
            theme.tint_warning_bg(),
            theme.tint_warning_border(),
        ),
        ShareTone::Info => (
            tasty_icons::INFO,
            theme.accent_info_raised(),
            theme.tint_info_bg(),
            theme.tint_info_border(),
        ),
    };
    let ink = ink.to_egui();
    let body = theme.text_primary().to_egui();
    let border = theme.border_width.value();
    let mut title_shown = false;
    egui::Frame::new()
        .fill(fill.to_egui())
        .stroke(egui::Stroke::new(border, edge.to_egui()))
        .corner_radius(theme.corner_radius.value())
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_sm))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                let size = theme.icon_glyph_size_md.value();
                let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
                glyph.image(size, ink).paint_at(ui, rect);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                    if !title.is_empty() {
                        let title = text(ui, theme, title, Face::Body, ink).rect;
                        title_shown = in_view(ui, title);
                    }
                    if let Some(path) = path {
                        text(ui, theme, path, Face::Mono, body);
                    }
                    for words in lines {
                        text(ui, theme, words, Face::Caption, body);
                    }
                    if let Some(detail) = detail {
                        let line = one_line(ui, theme, detail, Face::Mono, body);
                        hover_tooltip_above_end(ui, theme, &line, detail);
                    }
                });
            });
        });
    title_shown
}

impl Notice<'_> {
    pub(in crate::settings) fn show(self, ui: &mut egui::Ui, theme: &Theme) -> NoticeDrawn {
        let mut title_shown = false;
        let drawn = ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            title_shown = notice_box(
                ui,
                theme,
                self.tone,
                self.title,
                self.path,
                self.body,
                self.detail,
            );
            if self.buttons.is_empty() {
                return None;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                let mut clicked = None;
                for (at, label) in self.buttons.iter().enumerate() {
                    let variant = if at == 0 {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    };
                    let button = Button::new(label)
                        .variant(variant)
                        .size(ControlSize::Sm)
                        .enabled(self.refused.is_none())
                        .request_focus(self.focus == Some(at))
                        .show(ui, theme);
                    if let Some(why) = self.refused {
                        hover_tooltip_above_end(ui, theme, &button, why);
                    }
                    note_press(ui, self.page, &button);
                    if button.clicked() {
                        clicked = Some(at);
                    }
                }
                clicked
            })
            .inner
        });
        if self.reveal {
            drawn.response.scroll_to_me(None);
        }
        NoticeDrawn {
            pressed: drawn.inner,
            title_shown,
        }
    }
}

/// 팝업의 제목과 버튼 사이.
pub(in crate::settings) struct PopupScroll {
    pub(in crate::settings) id_salt: &'static str,
    /// 아래에 남길 높이. 버튼과 그 여백이 쓴다.
    pub(in crate::settings) below: f32,
    /// 있으면 내용을 맨 위에서 이만큼 내린다.
    pub(in crate::settings) offset: Option<f32>,
}

/// 제목 아래에 간격을 두고 내용을 그린다. `scroll`이 있으면 남은 높이를 넘는 만큼 스크롤하고, 없으면 모두 펼친다.
///
/// 간격은 스크롤하지 않아서 잘린 행이 제목에 붙지 않는다. 막대는 넘치는 동안 내내 보이며, 오른쪽 여백 안에 놓여 내용의 폭을 줄이지
/// 않는다.
pub(in crate::settings) fn popup_scroll(
    ui: &mut egui::Ui,
    theme: &Theme,
    scroll: Option<PopupScroll>,
    content: impl FnOnce(&mut egui::Ui),
) -> Option<egui::scroll_area::ScrollAreaOutput<()>> {
    ui.add_space(theme.spacing_sm.value());
    let sides = margin_sym(theme.spacing_md, LogicalPx(0.0));
    let content = |ui: &mut egui::Ui| {
        egui::Frame::new().inner_margin(sides).show(ui, content);
    };
    let Some(scroll) = scroll else {
        content(ui);
        return None;
    };
    let height = (ui.available_height() - scroll.below).max(0.0);
    let inset = (crate::tokens::POPUP_SCROLLBAR_INSET * theme.ui_zoom).value();
    let mut track = ui.available_rect_before_wrap();
    track.set_height(height);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(scroll.id_salt)
        .auto_shrink([false, true])
        .min_scrolled_height(0.0)
        .max_height(height)
        .scroll_bar_rect(track.shrink2(vec2(0.0, inset.min(height / 2.0))))
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL);
    if let Some(offset) = scroll.offset {
        area = area.vertical_scroll_offset(offset);
    }
    let own = ui.style().clone();
    popup_scrollbar(ui.style_mut(), theme);
    let scrolled = area.show(ui, |ui| {
        ui.set_style(own.clone());
        content(ui);
    });
    ui.set_style(own);
    Some(scrolled)
}

/// 쉬는 때도 폭과 색이 그대로인 막대. 트랙은 칠하지 않는다.
fn popup_scrollbar(style: &mut egui::Style, theme: &Theme) {
    let width = (crate::tokens::POPUP_SCROLLBAR_WIDTH * theme.ui_zoom).value();
    let bar = &mut style.spacing.scroll;
    bar.bar_width = width;
    bar.floating_width = width;
    bar.floating_allocated_width = 0.0;
    bar.bar_outer_margin = (crate::tokens::POPUP_SCROLLBAR_INSET * theme.ui_zoom).value();
    bar.dormant_handle_opacity = 1.0;
    bar.dormant_background_opacity = 0.0;
    bar.active_background_opacity = 0.0;
    bar.interact_background_opacity = 0.0;
    let round = egui::CornerRadius::from(width / 2.0);
    let widgets = &mut style.visuals.widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        state.corner_radius = round;
    }
}

/// 넘치는 내용을 포커스가 있는 버튼에서 키로 움직인다.
pub(in crate::settings) fn scroll_by_key(
    ui: &egui::Ui,
    mut scrolled: egui::scroll_area::ScrollAreaOutput<()>,
    button: egui::Id,
) {
    let page = scrolled.inner_rect.height();
    let room = scrolled.content_size.y - page;
    // 화면 배율의 어림으로 생긴 차이는 넘친 것이 아니다.
    if room < 1.0 {
        return;
    }
    // 화살표가 egui의 포커스 이동으로 새지 않게 한다.
    let filter = egui::EventFilter {
        vertical_arrows: true,
        ..Default::default()
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(button, filter));
    let step: f32 = ui.input(|input| {
        [
            (egui::Key::ArrowUp, -0.1),
            (egui::Key::ArrowDown, 0.1),
            (egui::Key::PageUp, -0.9),
            (egui::Key::PageDown, 0.9),
        ]
        .into_iter()
        .map(|(key, step)| step * input.num_presses(key) as f32)
        .sum()
    });
    if step != 0.0 {
        let now = scrolled.state.clamped_offset();
        let y = (now.y + step * page).clamp(0.0, room);
        scrolled.state.set_offset(vec2(now.x, y));
        scrolled.state.store(ui.ctx(), scrolled.id);
        ui.ctx().request_repaint();
    }
}
