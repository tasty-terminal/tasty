//! 단축키 녹화 슬롯 — 설정 Keybindings 의 바인딩 버튼, 추가(+) 버튼, 바인딩이 없는 행의 None 슬롯.
//! 본체 설정과 갤러리가 같은 그리기를 쓴다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 슬롯 하나의 종류.
#[derive(Debug, Clone, Copy)]
pub enum KbRecordSlot<'a> {
    /// 지정된 바인딩. mono caption 글자, surface-raised 채움.
    Binding(&'a str),
    /// 녹화 중인 슬롯의 안내 문구. surface-hover 채움, disabled 글자.
    Recording(&'a str),
    /// 바인딩을 하나 더하는 버튼. 테두리와 plus 아이콘만 그린다.
    Add,
    /// 바인딩이 없는 행의 슬롯. 테두리와 흐린 caption 글자만 그린다. 누르면 첫 바인딩을 녹화한다.
    Empty(&'a str),
    /// 해석하지 못한 설정 파일 원문. [`Binding`](Self::Binding) 과 같은 채움·글자에 오류 테두리
    /// (`kb-plugin-error-fg`)를 두르고, 호버해도 테두리를 바꾸지 않는다.
    Invalid(&'a str),
    /// 키 하나를 녹화하는 슬롯(KeyRecorder)의 빈 슬롯. [`Binding`](Self::Binding) 과 같은 채움에
    /// `kb-record-empty-fg` UI 글꼴 글자. 단축키 행의 [`Empty`](Self::Empty) 와 달리 채움이 있다.
    AnyKeyEmpty(&'a str),
    /// KeyRecorder 의 녹화 중 슬롯. [`Binding`](Self::Binding) 과 같은 채움에 `border-focus` 테두리(호버해도
    /// 그대로)와 `text-muted-raised` UI 글꼴 안내 문구.
    AnyKeyRecording(&'a str),
}

/// 슬롯을 그린다. 폭은 `width` 이상이고 글자가 더 길면 넓어진다. 높이는 `kb-record-height` 다.
/// 호버하면 채움은 그대로 두고 테두리만 `kb-record-border-hover` 로 바꾼다.
/// 다른 녹화가 대기 중이면(`enabled=false`) disabled 상자 role 과 disabled ink 로 그리고 클릭을 받지 않는다.
pub fn kb_record_slot(
    ui: &mut egui::Ui,
    theme: &Theme,
    slot: KbRecordSlot<'_>,
    width: LogicalPx,
    enabled: bool,
) -> egui::Response {
    kb_record_slot_sized(ui, theme, slot, width, theme.kb_record_height(), enabled)
}

/// [`kb_record_slot`] 과 같고 높이만 `height` 다. 한 줄의 컨트롤 높이를 맞추는 화면(Plugins 서브탭)이 쓴다.
pub fn kb_record_slot_sized(
    ui: &mut egui::Ui,
    theme: &Theme,
    slot: KbRecordSlot<'_>,
    width: LogicalPx,
    height: LogicalPx,
    enabled: bool,
) -> egui::Response {
    kb_record_slot_drawn(ui, theme, slot, width, height, enabled, true)
}

/// 슬롯 글자의 배치. 재기와 그리기가 같은 글꼴과 글자를 읽는다.
fn slot_galley(
    ui: &egui::Ui,
    theme: &Theme,
    slot: KbRecordSlot<'_>,
) -> std::sync::Arc<egui::Galley> {
    let caption = theme.font_size_caption.value();
    let font = match slot {
        KbRecordSlot::Empty(_)
        | KbRecordSlot::AnyKeyEmpty(_)
        | KbRecordSlot::AnyKeyRecording(_) => egui::FontId::proportional(caption),
        _ => egui::FontId::monospace(caption),
    };
    let text = match slot {
        KbRecordSlot::Binding(s)
        | KbRecordSlot::Recording(s)
        | KbRecordSlot::Empty(s)
        | KbRecordSlot::Invalid(s)
        | KbRecordSlot::AnyKeyEmpty(s)
        | KbRecordSlot::AnyKeyRecording(s) => s,
        KbRecordSlot::Add => "",
    };
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER))
}

/// 글자 양옆에 `space-sm`을 둔 폭. `min_width`보다 좁아지지 않는다.
fn slot_width(theme: &Theme, galley: &egui::Galley, min_width: LogicalPx) -> LogicalPx {
    min_width.max(LogicalPx(galley.size().x) + theme.spacing_sm * 2.0)
}

/// 그리기 전에 재는 슬롯 폭. 슬롯을 다른 부품과 묶는 위젯이 묶음의 폭을 미리 정할 때 쓴다.
pub(crate) fn kb_record_slot_width(
    ui: &egui::Ui,
    theme: &Theme,
    slot: KbRecordSlot<'_>,
    min_width: LogicalPx,
) -> LogicalPx {
    slot_width(theme, &slot_galley(ui, theme, slot), min_width)
}

/// [`kb_record_slot_sized`] 과 같다. `interactive` 가 거짓이면 같은 모양을 그리되 클릭·포커스·호버를 받지 않는다
/// (갤러리의 고정 상태 표).
pub(crate) fn kb_record_slot_drawn(
    ui: &mut egui::Ui,
    theme: &Theme,
    slot: KbRecordSlot<'_>,
    width: LogicalPx,
    height: LogicalPx,
    enabled: bool,
    interactive: bool,
) -> egui::Response {
    let galley = slot_galley(ui, theme, slot);
    let size = egui::vec2(slot_width(theme, &galley, width).value(), height.value());
    let sense = if enabled && interactive {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = interactive && resp.hovered();

    let (fill, border, fg) = if !enabled {
        (
            Some(theme.state_disabled_fill()),
            theme.state_disabled_border(),
            theme.state_disabled_fg(),
        )
    } else {
        let border = if hovered {
            theme.kb_record_border_hover()
        } else {
            theme.kb_record_border()
        };
        match slot {
            KbRecordSlot::Binding(_) => {
                (Some(theme.surface_raised()), border, theme.text_primary())
            }
            KbRecordSlot::Recording(_) => {
                (Some(theme.surface_hover()), border, theme.text_disabled())
            }
            KbRecordSlot::Add => (None, border, theme.text_muted_raised()),
            KbRecordSlot::Empty(_) => (None, border, theme.kb_record_empty_fg()),
            KbRecordSlot::Invalid(_) => (
                Some(theme.surface_raised()),
                theme.kb_plugin_error_fg(),
                theme.text_primary(),
            ),
            KbRecordSlot::AnyKeyEmpty(_) => (
                Some(theme.surface_raised()),
                border,
                theme.kb_record_empty_fg(),
            ),
            KbRecordSlot::AnyKeyRecording(_) => (
                Some(theme.surface_raised()),
                theme.border_focus(),
                theme.text_muted_raised(),
            ),
        }
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        theme.corner_radius.value(),
        fill.map_or(egui::Color32::TRANSPARENT, |c| c.to_egui()),
        egui::Stroke::new(theme.border_width.value(), border.to_egui()),
        egui::StrokeKind::Inside,
    );
    if matches!(slot, KbRecordSlot::Add) {
        let icon = theme.icon_glyph_size_sm.value();
        let at = egui::Rect::from_center_size(rect.center(), egui::vec2(icon, icon));
        tasty_icons::PLUS.image(icon, fg.to_egui()).paint_at(ui, at);
    } else {
        let pos = rect.center() - galley.size() * 0.5;
        painter.galley(pos, galley, fg.to_egui());
    }
    resp
}
