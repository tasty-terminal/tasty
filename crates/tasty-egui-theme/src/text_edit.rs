//! 글자 칸 크기로 배치하는 `TextEdit`.
//!
//! egui 0.37의 `TextEdit`은 `desired_width`와 응답 rect에 여백을 넣고, `frame`을 주면 `margin`을 쓰지 않는다.
//! Tasty의 화면은 여백을 뺀 글자 칸을 기준으로 폭을 정하고 응답 rect를 쓰므로, 그 기준을 여기서 egui 값으로 옮긴다.

use egui::{Align, Align2, Frame, Margin, Response, TextEdit, Ui, text_edit::TextEditOutput};

/// egui `TextEdit`의 기본 여백(가로, 세로). egui가 정한 값이고 대응하는 디자인 토큰이 없다. 여백을 주지 않은
/// 칸의 크기를 그대로 두려고 같은 값을 쓴다.
const EGUI_TEXT_MARGIN_X: i8 = 4;
const EGUI_TEXT_MARGIN_Y: i8 = 2;

/// `TextEdit`을 감싸 여백·폭·틀을 정한다. 폭과 응답 rect는 여백을 뺀 글자 칸이다.
#[must_use = "글자 칸을 그리려면 `ui.add`나 `show`를 부른다"]
pub struct TextField<'t> {
    edit: TextEdit<'t>,
    margin: Margin,
    width: Option<f32>,
    halign: Align,
    framed: bool,
}

impl<'t> TextField<'t> {
    /// `edit`에는 여백·폭·틀·정렬을 주지 않는다. 그 넷은 이 타입이 정한다.
    pub fn new(edit: TextEdit<'t>) -> Self {
        Self {
            edit,
            margin: Margin::symmetric(EGUI_TEXT_MARGIN_X, EGUI_TEXT_MARGIN_Y),
            width: None,
            halign: Align::LEFT,
            framed: true,
        }
    }

    /// 글자 칸 둘레의 여백. 틀을 그리면 마주 보는 두 변의 여백이 같아야 한다.
    pub fn margin(mut self, margin: impl Into<Margin>) -> Self {
        self.margin = margin.into();
        self
    }

    /// 글자 칸의 폭. 주지 않으면 `Spacing::text_edit_width`다.
    pub fn desired_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn horizontal_align(mut self, align: Align) -> Self {
        self.halign = align;
        self
    }

    /// 배경과 테두리를 그리지 않는다. 여백은 그대로 둔다.
    pub fn frameless(mut self) -> Self {
        self.framed = false;
        self
    }

    pub fn show(self, ui: &mut Ui) -> TextEditOutput {
        let margin = self.margin;
        debug_assert!(
            !self.framed || (margin.left == margin.right && margin.top == margin.bottom),
            "틀을 그리는 칸은 마주 보는 여백이 같아야 한다"
        );
        let width = self.width.unwrap_or(ui.spacing().text_edit_width) + margin.sum().x;
        let mut edit = self
            .edit
            .desired_width(width)
            .align(Align2([self.halign, Align::TOP]));
        if !self.framed {
            edit = edit.frame(Frame::NONE.inner_margin(margin));
        }
        // 틀의 여백은 `TextEdit::margin`이 아니라 스타일로 준다. 앞의 것은 가리킬 때 넓어지는 만큼을 빼지 않아
        // 상자가 줄고 글자가 밀린다. 높이는 글자 줄과 여백이 정하므로 egui의 높이 하한은 없앤다.
        let spacing = ui.spacing_mut();
        let kept = (spacing.button_padding, spacing.interact_size.y);
        spacing.button_padding = egui::vec2(margin.leftf(), margin.topf());
        spacing.interact_size.y = 0.0;
        let mut output = edit.show(ui);
        let spacing = ui.spacing_mut();
        (spacing.button_padding, spacing.interact_size.y) = kept;
        let inner = output.response.rect - margin;
        output.response.response.rect = inner;
        output
    }
}

impl egui::Widget for TextField<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui).response.response
    }
}
