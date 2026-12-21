//! 설정 Misc › Resource budget 의 칸과 그 아래 줄. 본체와 갤러리가 같은 함수로 그린다.
//!
//! 칸은 CLI 가 받는 글자(코어 `2`·밀리코어 `1500m`, `48Gi`)를 그대로 담는 숫자 칸이다. 읽기·확정·저장은
//! 호출자가 하고 여기서는 모양만 그린다.

use tasty_type_appearance::theme::Theme;

use crate::Input;

/// 칸의 글자를 읽은 결과. 줄과 테두리가 이 값으로 정해진다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetFieldRead {
    /// 빈 칸. 칸 뒤에 빈 값의 뜻을 적는다.
    Empty,
    /// 읽을 수 없는 글자. 경고 없이 둔다(확정하면 마지막 값으로 돌아간다).
    Unreadable,
    /// 읽은 값. `zero` 는 저장하면 0 이 되는 값이다.
    Value { zero: bool },
    /// 상한을 넘는다. 상한과 확정하면 저장될 값을 적은 범위 문장.
    Above { note: String },
}

/// 칸 아래 읽기 전용 줄의 값.
#[derive(Debug, Clone, Copy)]
pub enum BudgetMeasured<'a> {
    /// 잰 값. mono 로 적는다.
    Value(&'a str),
    /// 잰 값이 없다는 문구.
    None(&'a str),
}

/// 칸 하나가 쓰는 문구.
#[derive(Debug, Clone, Copy)]
pub struct BudgetFieldCopy<'a> {
    /// 빈 칸 뒤의 말(`no limit`·`counts as 0`).
    pub empty_word: &'a str,
    /// 읽기 전용 줄의 머리말(`This machine:`·`Measured average:`). 값이 없는 세션 줄은 머리말이 없다.
    pub measured_lead: Option<&'a str>,
    pub measured: BudgetMeasured<'a>,
    /// 0 으로 저장되는 값에 붙는 경고. 세션 칸에는 없다.
    pub zero_warning: Option<&'a str>,
}

/// 칸·칸 뒤의 말·읽기 전용 줄·범위 줄·경고 줄을 그린다. 반환값은 칸의 응답이다.
pub fn budget_field(
    ui: &mut egui::Ui,
    theme: &Theme,
    buf: &mut String,
    read: &BudgetFieldRead,
    copy: &BudgetFieldCopy<'_>,
) -> egui::Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        // 남은 폭에 칸 뒤의 말이 들어가지 않으면 그 말을 칸 아래 줄로 내린다.
        let resp = ui
            .horizontal_wrapped(|ui| {
                let width = crate::number_field_width(ui, theme, buf);
                let resp = Input::new()
                    .mono(true)
                    .align(egui::Align::RIGHT)
                    .width(width.value())
                    .invalid(matches!(read, BudgetFieldRead::Above { .. }))
                    .show(ui, theme, buf);
                if *read == BudgetFieldRead::Empty {
                    crate::number_field_unit(ui, theme, copy.empty_word, false, true);
                }
                resp
            })
            .inner;
        budget_measured_line(ui, theme, copy.measured_lead, copy.measured);
        if let BudgetFieldRead::Above { note } = read {
            crate::number_field_note(ui, theme, note);
        }
        if let (Some(warning), BudgetFieldRead::Value { zero: true }) = (copy.zero_warning, read) {
            wrapped_caption(ui, theme, warning, theme.accent_warning_raised().to_egui());
        }
        resp
    })
    .inner
}

/// 칸 아래 읽기 전용 줄 — 머리말은 muted, 잰 값은 mono text-secondary. 줄을 바꾸고 자르지 않는다.
pub fn budget_measured_line(
    ui: &mut egui::Ui,
    theme: &Theme,
    lead: Option<&str>,
    measured: BudgetMeasured<'_>,
) {
    let caption = theme.font_size_caption.value();
    let muted = egui::TextFormat {
        font_id: egui::FontId::proportional(caption),
        color: theme.text_muted().to_egui(),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    if let Some(lead) = lead {
        job.append(lead, 0.0, muted.clone());
        job.append(" ", 0.0, muted.clone());
    }
    match measured {
        BudgetMeasured::Value(value) => job.append(
            value,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::monospace(caption),
                color: theme.text_secondary().to_egui(),
                ..Default::default()
            },
        ),
        BudgetMeasured::None(text) => job.append(text, 0.0, muted),
    }
    ui.scope(|ui| {
        ui.set_max_width(theme.measure_md.value().min(ui.available_width()));
        ui.add(egui::Label::new(job).wrap());
    });
}

fn wrapped_caption(ui: &mut egui::Ui, theme: &Theme, text: &str, color: egui::Color32) {
    ui.scope(|ui| {
        ui.set_max_width(theme.measure_md.value().min(ui.available_width()));
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .size(theme.font_size_caption.value())
                    .color(color),
            )
            .wrap(),
        );
    });
}

/// 구획 머리말 아래의 설명 문단(caption, muted, `measure-md`).
pub fn budget_section_caption(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    wrapped_caption(ui, theme, text, theme.text_muted().to_egui());
}
