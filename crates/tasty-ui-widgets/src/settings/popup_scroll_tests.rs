//! 설정 공유의 팝업이 넘칠 때의 스크롤 막대와 제목 아래 간격. Hub 페이지의 질문과 저장하지 않은 편집의 질문을 함께 본다.

use egui::{Color32, Pos2, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;

use super::settings_share::parts::{PopupScroll, popup_scroll};
use crate::{
    HubLoss, HubPopup, ShareCopy, ShareUnsavedFor, ShareUnsavedPhase, hub_popup, hub_popup_height,
    share_sections, share_unsaved, share_unsaved_height,
};

/// 설정 창의 기본 크기.
const WINDOW: egui::Vec2 = vec2(1100.0, 736.0);
const WIDTH: f32 = 440.0;
/// 팝업은 창의 위아래에서 이만큼 떨어진다.
const AROUND: f32 = 16.0;
const BAR: f32 = 6.0;
const EDGE: f32 = 2.0;

fn keys(key: &str, _: Option<u64>, args: &[&str]) -> String {
    let short = key.rsplit('.').next().unwrap_or(key);
    match args {
        [] => short.to_owned(),
        _ => format!("{short}({})", args.join("|")),
    }
}

const COPY: ShareCopy<'static> = ShareCopy {
    text: &keys,
    lang: "en",
};

#[derive(Clone, Copy)]
enum Shown<'a> {
    Loss(&'a [HubLoss]),
    Unsaved(&'a [String]),
}

impl Shown<'_> {
    fn phase<'a>(left: &'a [String]) -> ShareUnsavedPhase<'a> {
        ShareUnsavedPhase::Failed {
            left,
            words: Some("os error 5"),
        }
    }

    fn height(self, ui: &mut egui::Ui, theme: &Theme) -> f32 {
        let files = ShareUnsavedFor::Files;
        match self {
            Self::Loss(rows) => hub_popup_height(ui, theme, COPY, HubPopup::Loss(rows), WIDTH),
            Self::Unsaved(left) => {
                share_unsaved_height(ui, theme, COPY, files, Self::phase(left), WIDTH)
            }
        }
    }

    fn draw(self, ui: &mut egui::Ui, theme: &Theme, focus: bool) {
        match self {
            Self::Loss(rows) => {
                hub_popup(ui, theme, COPY, HubPopup::Loss(rows), focus);
            }
            Self::Unsaved(left) => {
                let files = ShareUnsavedFor::Files;
                share_unsaved(ui, theme, COPY, files, Self::phase(left), focus);
            }
        }
    }

    /// 제목, 스크롤하는 내용의 첫 글, 오른쪽 끝에 닿는 버튼.
    fn labels(self) -> [&'static str; 3] {
        match self {
            Self::Loss(_) => ["loss_title_none", "loss_body_none", "save_action"],
            Self::Unsaved(_) => ["unsaved_title", "unsaved_partial", "unsaved_save"],
        }
    }
}

struct Text {
    words: String,
    rect: Rect,
    clip: Rect,
}

struct Window {
    ctx: egui::Context,
    theme: Theme,
    first: bool,
    /// 팝업이 실제로 차지한 자리.
    popup: Rect,
    measured: f32,
    texts: Vec<Text>,
    /// 보이는 손잡이. 둥근 정도와 색을 함께 든다.
    thumbs: Vec<(Rect, u8, Color32)>,
}

impl Window {
    fn new() -> Self {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        tasty_egui_theme::apply_theme_to_egui(&theme, &ctx);
        Self {
            ctx,
            theme,
            first: true,
            popup: Rect::NOTHING,
            measured: 0.0,
            texts: Vec::new(),
            thumbs: Vec::new(),
        }
    }

    fn pass(&mut self, shown: Shown<'_>, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
            events,
            ..Default::default()
        };
        let first = std::mem::replace(&mut self.first, false);
        let theme = &self.theme;
        let (mut popup, mut measured) = (Rect::NOTHING, 0.0);
        let mut out = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    measured = shown.height(ui, theme);
                    let size = vec2(WIDTH, measured.min(WINDOW.y - 2.0 * AROUND));
                    let min = ((WINDOW - size) / 2.0).to_pos2();
                    let room = Rect::from_min_size(min, size);
                    let mut child = ui.new_child(UiBuilder::new().max_rect(room));
                    shown.draw(&mut child, theme, first);
                    popup = child.min_rect();
                })
            });
        });
        out.textures_delta.clear();
        (self.popup, self.measured) = (popup, measured);
        self.texts.clear();
        self.thumbs.clear();
        for clipped in &out.shapes {
            self.collect(&clipped.shape, clipped.clip_rect);
        }
    }

    fn collect(&mut self, shape: &egui::Shape, clip: Rect) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| self.collect(shape, clip)),
            egui::Shape::Text(text) => self.texts.push(Text {
                words: text.galley.text().to_owned(),
                rect: text.galley.rect.translate(text.pos.to_vec2()),
                clip,
            }),
            egui::Shape::Rect(rect) => {
                let thumb = [
                    self.theme.scrollbar_thumb(),
                    self.theme.scrollbar_thumb_hover(),
                ];
                let right = self.popup.right() - rect.rect.right();
                // 버튼과 줄은 오른쪽 여백 안에 들어오지 않는다.
                if (0.0..AROUND / 2.0).contains(&right)
                    && rect.rect.width() < 12.0
                    && thumb.iter().any(|t| t.to_egui() == rect.fill)
                {
                    self.thumbs
                        .push((rect.rect, rect.corner_radius.ne, rect.fill));
                }
            }
            _ => {}
        }
    }

    /// 나타나는 움직임이 끝날 때까지 그린다.
    fn settle(&mut self, shown: Shown<'_>) {
        for _ in 0..30 {
            self.pass(shown, Vec::new());
        }
    }

    fn key(&mut self, shown: Shown<'_>, key: egui::Key) {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(shown, vec![event(true)]);
        self.pass(shown, vec![event(false)]);
        self.settle(shown);
    }

    fn text(&self, words: &str) -> &Text {
        let found = self.texts.iter().find(|text| text.words.starts_with(words));
        found.unwrap_or_else(|| {
            let all: Vec<&str> = self.texts.iter().map(|text| text.words.as_str()).collect();
            panic!("{words:?} is not in {all:?}")
        })
    }

    fn thumb(&self) -> Rect {
        assert_eq!(self.thumbs.len(), 1, "one thumb");
        self.thumbs[0].0
    }
}

fn rows(count: usize) -> Vec<HubLoss> {
    let row = |id: &str| HubLoss {
        section: id.to_owned(),
        platform: "macos".to_owned(),
        count: Some(0),
        kinds: Vec::new(),
        more: false,
    };
    share_sections().take(count).map(row).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

/// 시험의 글꼴은 앱의 것보다 낮아서, 앱에서는 넘치는 11행이 여기서는 다 들어간다. 모든 섹션이면 넘친다.
const MANY: usize = usize::MAX;

/// 넘치는 둘과 넘치지 않는 둘.
fn each(mut check: impl FnMut(Shown<'_>, bool)) {
    let (many, one) = (rows(MANY), rows(1));
    let left: Vec<String> = (0..500).map(|n| format!("edit {n}")).collect();
    check(Shown::Loss(&many), true);
    check(Shown::Unsaved(&left), true);
    check(Shown::Loss(&one), false);
    check(Shown::Unsaved(&left[..1]), false);
}

/// 포인터가 창 밖에 있어도, 키로 움직여도, 끝까지 내려도 손잡이가 보인다. 넘치지 않으면 없다.
#[test]
fn the_thumb_shows_for_as_long_as_a_part_is_out_of_view() {
    each(|shown, over| {
        let mut window = Window::new();
        window.settle(shown);
        assert_eq!(window.measured > WINDOW.y - 2.0 * AROUND, over);
        if !over {
            assert!(window.thumbs.is_empty());
            return;
        }
        let top = window.thumb().top();
        window.key(shown, egui::Key::PageDown);
        let lower = window.thumb().top();
        assert!(lower > top, "{lower} {top}");
        for _ in 0..20 {
            window.key(shown, egui::Key::PageDown);
        }
        assert!(window.thumb().top() >= lower);
    });
}

/// 손잡이는 폭 6이고 양 끝이 둥글며, 스크롤하는 곳의 위와 아래, 팝업의 오른쪽에서 2 떨어진다. 포인터를 올려도 폭이 같고 트랙은
/// 칠하지 않는다.
#[test]
fn the_thumb_has_the_shape_of_the_design() {
    each(|shown, over| {
        if !over {
            return;
        }
        let mut window = Window::new();
        window.settle(shown);
        let clip = window.text(shown.labels()[1]).clip;
        let thumb = window.thumb();
        assert!(near(thumb.width(), BAR), "{thumb}");
        assert!(near(window.popup.right() - thumb.right(), EDGE), "{thumb}");
        assert!(near(thumb.top() - clip.top(), EDGE), "{thumb} {clip}");
        assert!(f32::from(window.thumbs[0].1) >= BAR / 2.0);
        assert_eq!(window.thumbs[0].2, window.theme.scrollbar_thumb().to_egui());
        for _ in 0..20 {
            window.key(shown, egui::Key::PageDown);
        }
        let end = window.thumb();
        assert!(near(clip.bottom() - end.bottom(), EDGE), "{end} {clip}");
        let on = egui::Event::PointerMoved(end.center());
        window.pass(shown, vec![on]);
        window.settle(shown);
        assert_eq!(window.thumb(), end);
        let hover = window.theme.scrollbar_thumb_hover().to_egui();
        assert_eq!(window.thumbs[0].2, hover);
    });
}

/// 막대는 자리를 차지하지 않는다. 넘쳐도 줄바꿈과 오른쪽 끝이 그대로다.
#[test]
fn the_thumb_takes_no_width_from_the_rows() {
    let place = |count: usize| {
        let rows = rows(count);
        let mut window = Window::new();
        window.settle(Shown::Loss(&rows));
        let right = window.text("loss_source").rect.right() - window.popup.left();
        (right, window.thumbs.len())
    };
    let ((fits, none), (over, one)) = (place(1), place(MANY));
    assert_eq!((none, one), (0, 1));
    assert!(near(fits, over), "{fits} {over}");
}

/// 제목 아래 8은 스크롤하지 않는다. 맨 위에 있을 때와 넘치지 않을 때는 그 간격 바로 아래에서 내용이 시작한다.
#[test]
fn the_space_under_the_title_does_not_scroll() {
    each(|shown, over| {
        let mut window = Window::new();
        window.settle(shown);
        let [title, first, button] = shown.labels();
        let under = |window: &Window| {
            let gap = window.theme.spacing_sm.value();
            window.text(title).rect.bottom() + gap
        };
        let cut = under(&window);
        assert!(near(window.popup.height(), window.measured) != over);
        assert!(window.text(first).rect.top() >= cut - 1.0);
        if !over {
            return;
        }
        assert!(near(window.text(first).clip.top(), cut));
        let start = window.text(button).rect;
        window.key(shown, egui::Key::PageDown);
        let above = window.text(title).rect.top();
        let inside = |text: &&Text| text.clip.top() > above;
        let scrolled: Vec<&Text> = window.texts.iter().filter(inside).collect();
        assert!(scrolled.iter().any(|text| text.rect.top() < cut));
        for text in scrolled {
            assert!(near(text.clip.top(), cut), "{}: {cut}", text.clip);
        }
        assert_eq!(window.text(button).rect, start);
        assert!(near(under(&window), cut));
    });
}

/// 막대의 모양은 팝업의 스크롤 영역에만 준다. 안의 내용과 바깥은 앱의 스타일 그대로다.
#[test]
fn the_shape_of_the_thumb_stays_out_of_the_content() {
    let window = Window::new();
    let mut out = window.ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            let own = ui.style().clone();
            let scroll = PopupScroll {
                id_salt: "own",
                below: 0.0,
                offset: None,
            };
            let mut inside = None;
            popup_scroll(ui, &window.theme, Some(scroll), |ui| {
                inside = Some(ui.style().clone());
            });
            assert_eq!(inside, Some(own.clone()));
            assert_eq!(*ui.style(), own);
        });
    });
    out.textures_delta.clear();
}
