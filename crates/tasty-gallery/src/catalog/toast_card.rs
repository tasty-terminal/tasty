//! 본체와 공유하는 토스트 종류와 카드 그리기 함수를 다시 공개한다.

pub use tasty_type_appearance::toast_kind::ToastKind;
pub use tasty_ui_widgets::{
    draw_toast_single_card as draw_single_card,
    draw_toast_single_card_capped as draw_single_card_capped,
    toast_card_width_cap as card_width_cap,
};
