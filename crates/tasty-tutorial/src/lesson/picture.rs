//! 그림 단계의 화면 캡처. 테마의 밝기에 맞는 쪽을 쓴다.
use tasty_type_appearance::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scene {
    Center,
    Join,
    Hand,
    Result,
}

impl Scene {
    pub(super) fn keys(self) -> [&'static str; 3] {
        match self {
            Self::Center => [
                "tutorial.net_pic_center_title",
                "tutorial.net_pic_center_body",
                "tutorial.net_pic_center_alt",
            ],
            Self::Join => [
                "tutorial.net_pic_join_title",
                "tutorial.net_pic_join_body",
                "tutorial.net_pic_join_alt",
            ],
            Self::Hand => [
                "tutorial.net_pic_hand_title",
                "tutorial.net_pic_hand_body",
                "tutorial.net_pic_hand_alt",
            ],
            Self::Result => [
                "tutorial.net_pic_result_title",
                "tutorial.net_pic_result_body",
                "tutorial.net_pic_result_alt",
            ],
        }
    }

    pub(super) fn bytes(self, light: bool) -> &'static [u8] {
        macro_rules! png {
            ($name:literal) => {
                if light {
                    include_bytes!(concat!("../../assets/network-", $name, "-light.png")).as_slice()
                } else {
                    include_bytes!(concat!("../../assets/network-", $name, "-dark.png")).as_slice()
                }
            };
        }
        match self {
            Self::Center => png!("center"),
            Self::Join => png!("join"),
            Self::Hand => png!("hand"),
            Self::Result => png!("result"),
        }
    }

    pub(super) fn texture(self, ctx: &egui::Context, theme: &Theme) -> egui::TextureHandle {
        let id = egui::Id::unique(("tutorial_picture", self, theme.is_light));
        if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
            return texture;
        }
        let image = image::load_from_memory(self.bytes(theme.is_light))
            .expect("bundled tutorial picture")
            .to_rgba8();
        let pixels = egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        );
        let texture = ctx.load_texture("tutorial picture", pixels, egui::TextureOptions::LINEAR);
        ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    }
}
