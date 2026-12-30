//! 포트 팝업의 범위 탭. hover에서는 글자색만 바꾼다.
use crate::remote::remote_tool::{StripStyle, TabStripData, styled_strip};
use tasty_type_appearance::theme::Theme;

pub struct PortsTabs<'a> {
    pub label: &'a str,
    pub labels: [&'a str; 3],
    pub active: usize,
    pub focus_look: Option<usize>,
    pub hover_look: Option<usize>,
}
impl PortsTabs<'_> {
    pub fn show(&self, ui: &mut egui::Ui, th: &Theme) -> Option<usize> {
        let data = TabStripData {
            labels: &self.labels,
            active: self.active,
            x_range: ui.available_rect_before_wrap().x_range(),
        };
        styled_strip(
            ui,
            th,
            &data,
            StripStyle {
                height: th.ports_tab_height(),
                separator: th.separator.to_egui_premultiplied(),
                gap: th.ports_tab_gap(),
                hover_fill: false,
                hover_ink: th.text_secondary().into(),
                emphasize: true,
                shrink: true,
                focus_look: self.focus_look,
                hover_look: self.hover_look,
                group: Some(self.label),
            },
        )
    }
}
