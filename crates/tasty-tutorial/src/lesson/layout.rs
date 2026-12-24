//! 카드의 배치. 그리기 전에 글자를 모두 배치해 크기를 정확히 알고, 그리기는 이 값을 그대로 쓴다.
use super::{Block, CopyLabels, LessonCard, Profiles, Scene, StatusKind, Tone, text};
use egui::Galley;
use std::sync::Arc;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, Ground};

/// 그림의 가로세로 비율. 640×360 창의 캡처다.
const PICTURE_RATIO: f32 = 9.0 / 16.0;
/// 짧은 창에서도 목록만 스크롤할 때 보이는 최소 행 수. 이보다 짧으면 카드 가운데 전체가 스크롤한다.
const MIN_LIST_ROWS: usize = 2;

/// 카드가 쓸 수 있는 바깥 크기의 상한.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardBounds {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Role {
    Try,
    Topics,
    Back,
    Cancel,
    Primary,
}

pub(super) struct ButtonSlot {
    pub(super) role: Role,
    pub(super) label: String,
    /// 버튼 줄의 왼쪽 위에서 잰 자리.
    pub(super) rect: egui::Rect,
}

pub(super) struct Row {
    pub(super) height: f32,
    pub(super) title: Arc<Galley>,
    pub(super) extra: Option<Arc<Galley>>,
    pub(super) sub: Arc<Galley>,
    pub(super) selected: bool,
    pub(super) disabled: bool,
    /// 고를 수 없는 프로필의 표지.
    pub(super) mark: Option<String>,
    pub(super) tip: Option<String>,
    pub(super) label: String,
}

pub(super) enum ItemKind {
    Title(Arc<Galley>),
    Rich(Arc<Galley>),
    Picture {
        scene: Scene,
        alt: String,
        drawn_width: f32,
    },
    Rows {
        rows: Vec<Row>,
        /// 보이는 높이. 내용보다 작으면 목록이 스크롤한다.
        view: f32,
    },
    Notice {
        tone: Tone,
        text: Arc<Galley>,
    },
    Copy {
        message: bool,
        galley: Arc<Galley>,
        text: String,
        labels: CopyLabels,
    },
}

pub(super) struct Item {
    pub(super) y: f32,
    pub(super) height: f32,
    pub(super) kind: ItemKind,
}

pub(super) struct StatusLayout {
    pub(super) kind: StatusKind,
    pub(super) height: f32,
    pub(super) text: Arc<Galley>,
    pub(super) detail: Option<Arc<Galley>>,
    pub(super) reason: Option<(Arc<Galley>, String)>,
    pub(super) elapsed: Option<Arc<Galley>>,
}

pub struct LessonLayout {
    /// 테두리까지 포함한 카드의 크기.
    pub size: egui::Vec2,
    pub(super) inner: egui::Vec2,
    pub(super) number: Option<Arc<Galley>>,
    pub(super) middle: Vec<Item>,
    pub(super) middle_height: f32,
    /// 가운데가 보이는 높이. `middle_height`보다 작으면 가운데가 스크롤한다.
    pub(super) middle_view: f32,
    pub(super) status: Option<StatusLayout>,
    pub(super) buttons: Vec<ButtonSlot>,
    pub(super) buttons_height: f32,
}

/// 행 안쪽 여백과 테두리.
pub(super) fn row_inset(theme: &Theme) -> f32 {
    (theme.spacing_sm + theme.border_width).value()
}

pub(super) fn list_height(theme: &Theme, rows: &[Row]) -> f32 {
    rows.iter().map(|row| row.height).sum::<f32>()
        + theme.spacing_xs.value() * rows.len().saturating_sub(1) as f32
}

fn frame_inset(theme: &Theme) -> egui::Vec2 {
    let border = theme.border_width;
    egui::vec2(
        (theme.spacing_lg + border).value(),
        (theme.spacing_md + border).value(),
    )
}

struct Measure<'a> {
    ui: &'a egui::Ui,
    theme: &'a Theme,
    width: f32,
}

impl Measure<'_> {
    fn choice_rows(&self, choices: &[super::Choice]) -> Vec<Row> {
        let (ctx, theme) = (self.ui.ctx(), self.theme);
        let width = self.row_text_width(theme.icon_glyph_size_sm.value());
        choices
            .iter()
            .map(|choice| {
                let quiet = if choice.selected {
                    theme.text_on_active()
                } else {
                    theme.text_muted_raised()
                };
                let strong = if choice.selected {
                    theme.text_on_active()
                } else {
                    theme.text_primary()
                };
                let body = theme.font_size_body;
                let caption = theme.font_size_caption;
                let title = text::wrapped(ctx, theme, &choice.title, body, strong.to_egui(), width);
                let sub = text::wrapped(ctx, theme, &choice.desc, caption, quiet.to_egui(), width);
                Row {
                    height: title.size().y + sub.size().y + row_inset(theme) * 2.0,
                    title,
                    extra: None,
                    sub,
                    selected: choice.selected,
                    disabled: false,
                    mark: None,
                    tip: None,
                    label: format!("{}. {}", choice.title, choice.desc),
                }
            })
            .collect()
    }

    fn row_text_width(&self, mark: f32) -> f32 {
        let theme = self.theme;
        (self.width - row_inset(theme) * 2.0 - theme.spacing_sm.value() - mark).max(1.0)
    }

    fn profile_rows(&self, list: &Profiles) -> Vec<Row> {
        let (ctx, theme) = (self.ui.ctx(), self.theme);
        let gap = theme.spacing_sm.value();
        let (body, caption) = (theme.font_size_body, theme.font_size_caption);
        list.rows
            .iter()
            .map(|profile| {
                let selected = list.selected.as_ref() == Some(&profile.name);
                let disabled = profile.inactive || (list.locked && !selected);
                let ink = |on: egui::Color32| {
                    if disabled {
                        theme.text_disabled().to_egui()
                    } else if selected {
                        theme.text_on_active().to_egui()
                    } else {
                        on
                    }
                };
                let strong = ink(theme.text_primary().to_egui());
                let quiet = ink(theme.text_muted_raised().to_egui());
                let mark = profile.inactive.then(|| list.inactive.clone());
                let mark_width = mark
                    .as_ref()
                    .map_or(theme.icon_glyph_size_sm.value(), |mark| {
                        tasty_ui_widgets::tag_width(self.ui, theme, mark)
                    });
                let width = self.row_text_width(mark_width);
                let one_line = |value: &str, size, ink, width| {
                    text::one_line(ctx, theme, value, size, ink, width)
                };
                let natural = |value: &str, size| {
                    one_line(value, size, strong, f32::INFINITY).size().x.ceil()
                };
                let mut title_width = width;
                let extra = (!profile.label.is_empty()).then(|| {
                    // 라벨은 폭의 40%까지 쓰고, 모자라면 이름의 두 배로 줄어든다.
                    let label = natural(&profile.label, caption).min(width * 0.4);
                    let name = natural(&profile.name, body);
                    let over = (name + label + gap - width).max(0.0);
                    let label = label - over * 2.0 * label / (name + 2.0 * label);
                    title_width = width - gap - label;
                    one_line(&profile.label, caption, quiet, label)
                });
                let title = one_line(&profile.name, body, strong, title_width);
                let sub = text::mono(ctx, theme, &profile.target, quiet, width, 1);
                let tip = [&profile.name, &profile.label, &profile.target]
                    .into_iter()
                    .filter(|value| !value.is_empty())
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(" · ");
                Row {
                    height: title.size().y + sub.size().y + row_inset(theme) * 2.0,
                    title,
                    extra,
                    sub,
                    selected,
                    disabled,
                    mark,
                    label: tip.clone(),
                    tip: Some(tip),
                }
            })
            .collect()
    }

    fn copy(&self, value: &str, message: bool, labels: &CopyLabels) -> (f32, ItemKind) {
        let (ctx, theme) = (self.ui.ctx(), self.theme);
        let (xs, sm) = (theme.spacing_xs.value(), theme.spacing_sm.value());
        let button = ControlSize::Sm.height(theme);
        let width =
            (self.width - xs - sm * 3.0 - theme.icon_glyph_size_sm.value() - button).max(1.0);
        let galley = if message {
            text::rich(ctx, theme, value, theme.text_primary().to_egui(), width)
        } else {
            text::command(ctx, theme, value, width)
        };
        let height = (galley.size().y + xs * 2.0).max(button) + xs * 2.0;
        let kind = ItemKind::Copy {
            message,
            galley,
            text: value.to_owned(),
            labels: labels.clone(),
        };
        (height, kind)
    }

    fn block(&self, block: &Block) -> (f32, ItemKind) {
        let (ctx, theme) = (self.ui.ctx(), self.theme);
        match block {
            Block::Choices(choices) => {
                let rows = self.choice_rows(choices);
                let view = list_height(theme, &rows);
                (view, ItemKind::Rows { rows, view })
            }
            Block::Profiles(list) => {
                let rows = self.profile_rows(list);
                let xs = theme.spacing_xs.value();
                // 최대 높이는 포커스 링을 위한 위아래 안쪽 여백까지 포함한다.
                let most = theme.tutorial_profile_list_max_height().value() - xs * 2.0;
                let view = list_height(theme, &rows).min(most);
                (view, ItemKind::Rows { rows, view })
            }
            Block::Notice(tone, value) => {
                let (xs, sm) = (theme.spacing_xs.value(), theme.spacing_sm.value());
                let edge = theme.border_width.value();
                let glyph = theme.icon_glyph_size_sm.value();
                let width = (self.width - (sm + edge) * 2.0 - glyph - sm).max(1.0);
                let ink = theme.text_primary().to_egui();
                let galley = text::rich(ctx, theme, value, ink, width);
                let height = galley.size().y + (xs + edge) * 2.0;
                let tone = *tone;
                (height, ItemKind::Notice { tone, text: galley })
            }
            Block::Message(value, labels) => self.copy(value, true, labels),
            Block::Command(value, labels) => self.copy(value, false, labels),
            Block::Line(value) => self.rich(value),
        }
    }

    fn rich(&self, value: &str) -> (f32, ItemKind) {
        let ink = self.theme.text_secondary_raised().to_egui();
        let galley = text::rich(self.ui.ctx(), self.theme, value, ink, self.width);
        (galley.size().y, ItemKind::Rich(galley))
    }

    fn status(&self, status: &super::Status) -> StatusLayout {
        let (ctx, theme) = (self.ui.ctx(), self.theme);
        let gap = theme.spacing_sm.value();
        let muted = theme.text_muted_raised().to_egui();
        let secondary = theme.text_secondary_raised().to_egui();
        let elapsed = status
            .elapsed
            .as_ref()
            .map(|value| text::mono(ctx, theme, value, muted, f32::INFINITY, 1));
        let taken = elapsed.as_ref().map_or(0.0, |galley| galley.size().x + gap);
        let glyph = theme.icon_glyph_size_sm.value();
        let width = (self.width - glyph - gap - taken).max(1.0);
        let ink = if status.kind == StatusKind::Wait {
            secondary
        } else {
            theme.text_primary().to_egui()
        };
        let sentence = match &status.name {
            Some((slot, name)) => {
                text::with_name(ctx, theme, &status.text, (slot, name), ink, width)
            }
            None => text::rich(ctx, theme, &status.text, ink, width),
        };
        let detail = status
            .detail
            .as_ref()
            .map(|value| text::rich(ctx, theme, value, secondary, width));
        let reason = status.reason.as_ref().map(|value| {
            let galley = text::mono(ctx, theme, value, muted, width, 3);
            (galley, value.clone())
        });
        let height = sentence.size().y
            + detail.as_ref().map_or(0.0, |galley| galley.size().y)
            + reason.as_ref().map_or(0.0, |(galley, _)| galley.size().y);
        StatusLayout {
            kind: status.kind,
            height: height.max(text::line_height(theme)),
            text: sentence,
            detail,
            reason,
            elapsed,
        }
    }

    /// 오른쪽에 맞추고, 넘치면 다음 줄로 넘긴다.
    fn buttons(&self, card: &LessonCard) -> (Vec<ButtonSlot>, f32) {
        let theme = self.theme;
        let gap = theme.spacing_sm.value();
        let height = ControlSize::Sm.height(theme);
        let row = &card.buttons;
        let labels = [
            (Role::Try, row.try_it.as_ref()),
            (Role::Topics, row.topics.as_ref()),
            (Role::Back, row.back.as_ref()),
            (Role::Cancel, row.cancel.as_ref()),
            (Role::Primary, Some(&row.primary)),
        ];
        // 줄마다 왼쪽부터 놓은 뒤 남는 폭만큼 오른쪽으로 민다.
        let mut lines: Vec<Vec<ButtonSlot>> = Vec::new();
        for (role, label) in labels {
            let Some(label) = label else { continue };
            let width = button(role, label, true)
                .desired_width(self.ui, theme)
                .value();
            let next = lines
                .last()
                .and_then(|line| line.last())
                .map(|slot| slot.rect.right() + gap)
                .filter(|x| x + width <= self.width);
            if next.is_none() {
                lines.push(Vec::new());
            }
            let y = (lines.len() - 1) as f32 * (height + gap);
            let min = egui::pos2(next.unwrap_or(0.0), y);
            let slot = ButtonSlot {
                role,
                label: label.clone(),
                rect: egui::Rect::from_min_size(min, egui::vec2(width, height)),
            };
            lines.last_mut().expect("a line was just added").push(slot);
        }
        for line in &mut lines {
            let used = line.last().map_or(0.0, |slot| slot.rect.right());
            let shift = egui::vec2((self.width - used).max(0.0), 0.0);
            for slot in line {
                slot.rect = slot.rect.translate(shift);
            }
        }
        let total = lines.len() as f32 * (height + gap) - gap;
        (lines.into_iter().flatten().collect(), total.max(0.0))
    }
}

/// 카드 버튼. primary가 아닌 것은 모두 raised 바탕의 잉크를 쓴다.
pub(super) fn button(role: Role, label: &str, enabled: bool) -> Button<'_> {
    let variant = match role {
        Role::Primary => ButtonVariant::Primary,
        Role::Topics => ButtonVariant::Ghost,
        Role::Try | Role::Back | Role::Cancel => ButtonVariant::Secondary,
    };
    Button::new(label)
        .variant(variant)
        .size(ControlSize::Sm)
        .ground(Ground::Raised)
        .enabled(enabled)
}

impl LessonLayout {
    /// `bounds` 안에 들어가게 배치한다. 높이가 모자라면 목록이 먼저 줄고, 그다음 가운데 전체가 스크롤한다.
    pub fn new(ui: &egui::Ui, theme: &Theme, card: &LessonCard, bounds: CardBounds) -> Self {
        let target = if card.picture_width {
            theme.tutorial_picture_card_width()
        } else {
            theme.tutorial_callout_wide_width()
        };
        let inset = frame_inset(theme);
        let gap = theme.spacing_sm.value();
        let width = (target.value().min(bounds.width) - inset.x * 2.0).max(1.0);
        let measure = Measure { ui, theme, width };
        let ctx = ui.ctx();

        let number = card
            .step
            .map(|(at, total)| text::number(ctx, theme, format!("{at} / {total}")));
        let title = text::title(ctx, theme, &card.title, width);
        let mut kinds = vec![(title.size().y, ItemKind::Title(title))];
        if let Some((scene, alt)) = &card.picture {
            let drawn_width = width.max(theme.tutorial_picture_min_width().value());
            let kind = ItemKind::Picture {
                scene: *scene,
                alt: alt.clone(),
                drawn_width,
            };
            kinds.push((drawn_width * PICTURE_RATIO, kind));
        }
        kinds.push(measure.rich(&card.body));
        kinds.extend(card.blocks.iter().map(|block| measure.block(block)));

        let status = card.status.as_ref().map(|status| measure.status(status));
        let (buttons, buttons_height) = measure.buttons(card);
        let fixed = number.as_ref().map_or(0.0, |galley| galley.size().y + gap)
            + status.as_ref().map_or(0.0, |status| status.height + gap)
            + gap
            + theme.spacing_xs.value()
            + buttons_height;
        let most = (bounds.height - inset.y * 2.0 - fixed).max(text::line_height(theme));
        shrink_list(theme, &mut kinds, gap, most);

        let mut middle = Vec::with_capacity(kinds.len());
        let mut y = 0.0;
        for (height, kind) in kinds {
            middle.push(Item { y, height, kind });
            y += height + gap;
        }
        let middle_height = y - gap;
        let middle_view = middle_height.min(most);
        let inner = egui::vec2(width, fixed + middle_view);
        Self {
            size: inner + inset * 2.0,
            inner,
            number,
            middle,
            middle_height,
            middle_view,
            status,
            buttons,
            buttons_height,
        }
    }
}

/// 가운데가 `most`보다 길면 프로필 목록을 두 행까지 줄인다. 그래도 길면 목록을 모두 펴고 가운데가 스크롤한다. 그래서
/// 스크롤 영역이 겹치지 않는다.
fn shrink_list(theme: &Theme, kinds: &mut [(f32, ItemKind)], gap: f32, most: f32) {
    let total = kinds.iter().map(|(height, _)| height + gap).sum::<f32>() - gap;
    if total <= most {
        return;
    }
    for (height, kind) in kinds {
        let ItemKind::Rows { rows, view } = kind else {
            continue;
        };
        let full = list_height(theme, rows);
        let least = list_height(theme, &rows[..rows.len().min(MIN_LIST_ROWS)]);
        let room = most - (total - *height);
        *view = if room >= least { room.min(full) } else { full };
        *height = *view;
    }
}
