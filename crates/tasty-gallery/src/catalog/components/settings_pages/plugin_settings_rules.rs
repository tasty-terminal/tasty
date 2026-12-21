//! 플러그인 설정 페이지의 관계 규칙 표본(디자인 `plugin-settings-rules-rows` · `plugin-settings-rules-save`).
//! 규칙을 어긴 require 항목은 행 아래에 플러그인의 문장을 한 줄씩 보이고, Save 는 어긋남이 있으면 아무것도
//! 저장하지 않고 푸터에 개수와 Show 를 보인다. 값은 모두 고정이고 판정은 디자인 표본의 판정을 옮겼다.
//! 문장은 플러그인의 글이라 번역 키가 아니다(디자인 예시 그대로).

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, RowLine, RowLineTone, SaveBlockedNotice, SettingsRow, elided_line,
    paint_relation_mark, relation_l2_title_width, relation_mark_width, save_blocked_notice, select,
    settings_label_column, switch,
};

use super::super::settings_pages::settings::{L1_TAB_PAD_X, L2_ITEM_PAD_Y, L2_LIST_PAD, L2_WIDTH};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::{t, t_count, t_lang};

/// 디자인 행 프레임 폭(`size-620`)과 창 일부 폭(`size-880`), 창 일부 본문 최소 높이(`size-300`).
const ROWS_W: LogicalPx = LogicalPx(620.0);
const WINDOW_W: LogicalPx = LogicalPx(880.0);
const WINDOW_BODY_H: LogicalPx = LogicalPx(300.0);

/// 항목 값. 선택 항목은 선택지 값, 토글은 켬·끔.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum V {
    On(bool),
    Pick(&'static str),
}

struct Item {
    key: &'static str,
    label: &'static str,
    /// (값, 라벨). 비어 있으면 토글이다.
    options: &'static [(&'static str, &'static str)],
}

/// `when` 의 항목이 모두 그 값 중 하나일 때 `require` 의 항목마다 그 값 중 하나여야 한다.
struct Rule {
    when: &'static [(&'static str, &'static [V])],
    require: &'static [(&'static str, &'static [V])],
    message: &'static str,
}

struct Page {
    name: &'static str,
    items: &'static [Item],
    rules: &'static [Rule],
}

/// codex 의 세 항목(en 라벨). 규칙과 문장은 디자인의 예시다.
const CODEX: Page = Page {
    name: "codex",
    items: &[
        Item {
            key: "approval",
            label: "Default approval policy",
            options: &[
                ("inherit", "Codex setting (no -a)"),
                ("on_request", "On request (model decides)"),
                ("never", "Never (no approval prompts)"),
            ],
        },
        Item {
            key: "sandbox",
            label: "Default sandbox mode",
            options: &[
                ("inherit", "Inherit (codex default)"),
                ("read_only", "Read-only"),
                ("workspace_write", "Workspace write"),
                ("danger_full_access", "Danger: full access"),
            ],
        },
        Item {
            key: "bypass",
            label: "Skip approvals and the sandbox (--dangerously-bypass-approvals-and-sandbox)",
            options: &[],
        },
    ],
    rules: &[
        Rule {
            when: &[("bypass", &[V::On(true)])],
            require: &[
                ("approval", &[V::Pick("inherit")]),
                ("sandbox", &[V::Pick("inherit")]),
            ],
            message: "Skip approvals and the sandbox is on. Set this to the Codex default, or turn that off.",
        },
        Rule {
            when: &[("sandbox", &[V::Pick("danger_full_access")])],
            require: &[("approval", &[V::Pick("on_request")])],
            message: "Full access needs approval On request.",
        },
    ],
};

/// 선택 항목이 요구하는 토글을 보이는 갤러리 전용 플러그인.
const SYNC: Page = Page {
    name: "sync-tool",
    items: &[
        Item {
            key: "mode",
            label: "Sync mode",
            options: &[
                ("manual", "Manual"),
                ("on_save", "On save"),
                ("live", "Live"),
            ],
        },
        Item {
            key: "watch",
            label: "Watch files",
            options: &[],
        },
    ],
    rules: &[Rule {
        when: &[("mode", &[V::Pick("live")])],
        require: &[("watch", &[V::On(true)])],
        message: "Live sync needs Watch files on.",
    }],
};

type Values = &'static [(&'static str, V)];

const OK_CODEX: Values = &[
    ("approval", V::Pick("inherit")),
    ("sandbox", V::Pick("inherit")),
    ("bypass", V::On(false)),
];
const BAD_CODEX: Values = &[
    ("approval", V::Pick("on_request")),
    ("sandbox", V::Pick("workspace_write")),
    ("bypass", V::On(true)),
];
const OK_SYNC: Values = &[("mode", V::Pick("live")), ("watch", V::On(true))];
const BAD_SYNC: Values = &[("mode", V::Pick("live")), ("watch", V::On(false))];
/// 우회 켬, 승인 정책은 창 안에서 Codex 기본값이다(창 밖에서 Never 로 바뀌었다).
const SKIP_CODEX: Values = &[
    ("approval", V::Pick("inherit")),
    ("sandbox", V::Pick("inherit")),
    ("bypass", V::On(true)),
];
/// 위에 더해 샌드박스도 기본값이 아니다(ko·ja·zh-Hans 예시).
const OUT_CODEX: Values = &[
    ("approval", V::Pick("inherit")),
    ("sandbox", V::Pick("workspace_write")),
    ("bypass", V::On(true)),
];
/// 창 밖에서 바뀐 값.
const OUT_APPROVAL: Values = &[("approval", V::Pick("never"))];

/// 창 값 위에 창 밖 값을 덮은 판정용 값.
fn value(values: Values, outside: Values, key: &str) -> Option<V> {
    outside
        .iter()
        .chain(values)
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
}

/// 이 항목이 어긴 규칙의 문장(선언 순서).
fn broken_by(page: &Page, values: Values, outside: Values, key: &str) -> Vec<&'static str> {
    let holds =
        |(k, want): &(&str, &[V])| value(values, outside, k).is_some_and(|v| want.contains(&v));
    page.rules
        .iter()
        .filter(|r| r.when.iter().all(holds))
        .filter(|r| r.require.iter().any(|req| req.0 == key && !holds(req)))
        .map(|r| r.message)
        .collect()
}

fn broken_count(page: &Page, values: Values, outside: Values) -> usize {
    page.items
        .iter()
        .filter(|it| !broken_by(page, values, outside, it.key).is_empty())
        .count()
}

/// 한 플러그인 페이지의 행들. 본체 `plugin_setting_row` 처럼 행 앞에 `spacing_sm` 을 두고 그린다.
fn page_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    salt: &str,
    page: &Page,
    values: Values,
    outside: Values,
    lang: &str,
) {
    let labels: Vec<SettingsRow<'_>> = page
        .items
        .iter()
        .map(|it| SettingsRow::new(it.label))
        .collect();
    let col = settings_label_column(ui, theme, &labels);
    for (item, label) in page.items.iter().zip(labels) {
        let mut lines: Vec<RowLine<'_>> = broken_by(page, values, outside, item.key)
            .into_iter()
            .map(|text| RowLine {
                text,
                tone: RowLineTone::Danger,
            })
            .collect();
        if outside.iter().any(|(k, _)| *k == item.key) {
            lines.push(RowLine {
                text: t_lang(lang, "settings.relation.changed_outside"),
                tone: RowLineTone::Secondary,
            });
        }
        ui.add_space(theme.spacing_sm.value());
        let held = value(values, &[], item.key);
        label.show_with_lines(ui, theme, col, &lines, |ui| match held {
            Some(V::Pick(v)) => {
                let labels: Vec<&str> = item.options.iter().map(|o| o.1).collect();
                let mut idx = item.options.iter().position(|o| o.0 == v).unwrap_or(0);
                let salt = format!("rules_{salt}_{}_{}", page.name, item.key);
                select(
                    ui,
                    theme,
                    &salt,
                    &mut idx,
                    &labels,
                    theme.field_width_md.value(),
                    true,
                );
            }
            Some(V::On(on)) => {
                let mut on = on;
                switch(ui, theme, &mut on, None, true);
            }
            None => {}
        });
    }
}

/// 행만 그리는 프레임: 설정 콘텐츠 열 하나(`bg-panel`).
fn rows_frame(ui: &mut egui::Ui, theme: &Theme, caption: &str, page: &Page, values: Values) {
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        frame_caption(ui, theme, caption);
        kit::frame_card_flat(ui, theme, ROWS_W, theme.bg_panel().to_egui(), |ui| {
            kit::region_sym(ui, theme.spacing_lg, theme.spacing_lg, |ui| {
                page_rows(ui, theme, caption, page, values, &[], "en");
            });
        });
    });
}

fn frame_caption(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(theme.font_size_micro.value())
            .color(theme.text_muted().to_egui()),
    );
}

pub fn draw_rows(ui: &mut egui::Ui, theme: &Theme) {
    let both: Values = &[
        ("approval", V::Pick("never")),
        ("sandbox", V::Pick("danger_full_access")),
        ("bypass", V::On(true)),
    ];
    let fixed: Values = &[
        ("approval", V::Pick("on_request")),
        ("sandbox", V::Pick("workspace_write")),
        ("bypass", V::On(false)),
    ];
    let skip: Values = &[
        ("approval", V::Pick("on_request")),
        ("sandbox", V::Pick("inherit")),
        ("bypass", V::On(true)),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let frames: [(&str, &Page, Values); 6] = [
            (
                "select row breaks a rule · skip on, approval policy not the Codex default",
                &CODEX,
                skip,
            ),
            (
                "toggle row breaks a rule · Sync mode Live, Watch files off",
                &SYNC,
                BAD_SYNC,
            ),
            (
                "one rule, two require items · the sentence under each",
                &CODEX,
                BAD_CODEX,
            ),
            (
                "one item breaks two rules · both sentences, in declared rule order",
                &CODEX,
                both,
            ),
            (
                "window just opened on values saved this way, nothing edited · the lines show at once",
                &SYNC,
                BAD_SYNC,
            ),
            ("condition changed back · no line", &CODEX, fixed),
        ];
        for (caption, page, values) in frames {
            rows_frame(ui, theme, caption, page, values);
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "applies to",
                "a require item of a broken rule · select, toggle and number rows",
            ),
            (
                "control",
                "unchanged: Select trigger and Switch keep every state they have",
            ),
            (
                "line",
                "the rule's sentence from the plugin · caption · accent-danger-raised · measure-md · control column",
            ),
            (
                "control → line",
                "settings-row-caption-gap · line → line the same",
            ),
            (
                "several rules broken",
                "one line per rule, declared rule order",
            ),
            ("condition items", "no mark"),
            (
                "when",
                "whenever the window holds the value: after each edit, and on open",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger-raised",
                "rule line",
                theme.accent_danger_raised().to_egui(),
            ),
            TokenChip::new(
                "text-secondary",
                "row label",
                theme.text_secondary().to_egui(),
            ),
        ],
    );
}

/// 창 일부 한 장의 상태.
struct Crop {
    /// L1 이 Plugins 인가(아니면 General).
    plugins: bool,
    codex: Values,
    sync: Values,
    outside: Values,
    notice: bool,
    lang: &'static str,
}

fn window_frame(ui: &mut egui::Ui, theme: &Theme, caption: &str, c: &Crop) {
    let codex_n = broken_count(&CODEX, c.codex, c.outside);
    let sync_n = broken_count(&SYNC, c.sync, &[]);
    let count = codex_n + sync_n;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        frame_caption(ui, theme, caption);
        kit::frame_card_flat(ui, theme, WINDOW_W, theme.bg_panel().to_egui(), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            l1_band(ui, theme, c, count > 0);
            kit::hsep(ui, theme);
            // 사이드바 바탕과 세로 구분선은 줄 높이를 안 뒤 항목 아래에 깐다.
            let ground = ui.painter().add(egui::Shape::Noop);
            let row = ui
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    let entries: [(&str, bool); 3] = if c.plugins {
                        [
                            ("codex", codex_n > 0),
                            ("git-helper", false),
                            ("sync-tool", sync_n > 0),
                        ]
                    } else {
                        [
                            (t("settings.tab.general"), false),
                            (t("settings.tab.notifications"), false),
                            (t("settings.misc.subtab.accessibility"), false),
                        ]
                    };
                    l2_sidebar(ui, theme, &entries, c.lang);
                    ui.add_space(theme.border_width.value());
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                        kit::region_sym(ui, theme.spacing_lg, theme.spacing_lg, |ui| {
                            ui.set_min_height(
                                WINDOW_BODY_H.value() - theme.item_height_interactive.value(),
                            );
                            if c.plugins {
                                page_rows(ui, theme, caption, &CODEX, c.codex, c.outside, c.lang);
                            } else {
                                general_rows(ui, theme, caption);
                            }
                        });
                        kit::hsep(ui, theme);
                        footer(ui, theme, c, count);
                    });
                })
                .response
                .rect;
            let side =
                egui::Rect::from_min_size(row.min, egui::vec2(L2_WIDTH.value(), row.height()));
            ui.painter().set(
                ground,
                egui::Shape::rect_filled(side, 0.0, theme.bg_sidebar().to_egui()),
            );
            let bw = theme.border_width.value();
            ui.painter().vline(
                side.right() + bw * 0.5,
                side.y_range(),
                egui::Stroke::new(bw, theme.separator.to_egui_premultiplied()),
            );
        });
    });
}

/// General › General 의 두 행(어긋남 없음).
fn general_rows(ui: &mut egui::Ui, theme: &Theme, salt: &str) {
    let labels = [
        t("settings.general.restore_layout_label"),
        t("settings.general.close_behavior_label"),
    ]
    .map(SettingsRow::new);
    let col = settings_label_column(ui, theme, &labels);
    let [restore, close] = labels;
    ui.add_space(theme.spacing_sm.value());
    restore.show(ui, theme, col, |ui| {
        switch(ui, theme, &mut true, None, true);
    });
    ui.add_space(theme.spacing_sm.value());
    close.show(ui, theme, col, |ui| {
        let opts = [
            t("settings.general.close_behavior_ask"),
            t("settings.general.close_behavior_minimize"),
            t("settings.general.close_behavior_quit"),
        ];
        let salt = format!("rules_close_{salt}");
        select(
            ui,
            theme,
            &salt,
            &mut 0,
            &opts,
            theme.field_width_md.value(),
            true,
        );
    });
}

/// L1 띠: 탭 라벨, 선택 탭 밑줄, 어긋남이 있으면 Plugins 라벨 뒤 표지.
fn l1_band(ui: &mut egui::Ui, theme: &Theme, c: &Crop, marked: bool) {
    let band_h = (theme.titlebar_height + theme.spacing_sm).value();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), band_h),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 0.0, theme.bg_sidebar().to_egui());
    let font = egui::FontId::proportional(theme.font_size_body.value());
    let mut x = rect.left() + theme.spacing_md.value();
    let tabs = [
        ("settings.tab.general", !c.plugins, false),
        ("settings.tab.appearance", false, false),
        ("settings.tab.keybindings", false, false),
        ("settings.tab.plugin", c.plugins, marked),
    ];
    for (key, active, mark) in tabs {
        let galley = ui.painter().layout_no_wrap(
            t_lang(c.lang, key).to_owned(),
            font.clone(),
            egui::Color32::PLACEHOLDER,
        );
        let pad = L1_TAB_PAD_X.value();
        let mark_w = if mark {
            relation_mark_width(theme)
        } else {
            0.0
        };
        let tab = egui::Rect::from_min_size(
            egui::pos2(x, rect.top()),
            egui::vec2(galley.size().x + mark_w + pad * 2.0, band_h),
        );
        let fg = if active {
            theme.text_primary()
        } else {
            theme.text_muted()
        };
        let text_x = tab.left() + pad;
        let glyph_w = galley.size().x;
        ui.painter().galley(
            egui::pos2(text_x, tab.center().y - galley.size().y * 0.5),
            galley,
            fg.to_egui(),
        );
        if mark {
            let size = theme.icon_glyph_size_xs.value();
            let left = text_x + glyph_w + theme.spacing_xs.value();
            let at = egui::Rect::from_min_size(
                egui::pos2(left, tab.center().y - size * 0.5),
                egui::vec2(size, size),
            );
            paint_relation_mark(
                ui,
                theme,
                ui.scope_id().with(("rules_l1", key)),
                at,
                false,
                t_lang(c.lang, "settings.relation.tab_mark"),
            );
        }
        if active {
            let w = theme.tab_indicator_width().value();
            let bar = egui::Rect::from_min_size(
                egui::pos2(tab.left(), tab.bottom() - w),
                egui::vec2(tab.width(), w),
            );
            ui.painter()
                .rect_filled(bar, 0.0, theme.accent_primary().to_egui());
        }
        x = tab.right();
    }
}

/// L2 사이드바: 첫 항목이 선택되어 있고, 어긋난 항목 끝에 표지가 있다.
fn l2_sidebar(ui: &mut egui::Ui, theme: &Theme, entries: &[(&str, bool)], lang: &str) {
    ui.vertical(|ui| {
        ui.set_width(L2_WIDTH.value());
        kit::region_sym(ui, L2_LIST_PAD, L2_LIST_PAD, |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            let font = egui::FontId::proportional(theme.font_size_body.value());
            let row_h = ui.fonts_mut(|f| f.row_height(&font));
            for (i, (label, mark)) in entries.iter().enumerate() {
                let active = i == 0;
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row_h + L2_ITEM_PAD_Y.value() * 2.0),
                    egui::Sense::hover(),
                );
                if active {
                    ui.painter().rect_filled(
                        rect,
                        theme.corner_radius_sm.value(),
                        theme.surface_active().to_egui(),
                    );
                }
                let fg = if active {
                    theme.text_on_active()
                } else {
                    theme.text_muted()
                };
                let pad_x = theme.spacing_sm.value();
                let max_w = relation_l2_title_width(theme, rect.width() - pad_x * 2.0, *mark);
                let galley = elided_line(ui, label, font.clone(), fg.to_egui(), max_w);
                let at = egui::pos2(rect.left() + pad_x, rect.center().y - galley.size().y * 0.5);
                ui.painter().galley(at, galley, fg.to_egui());
                if *mark {
                    let size = theme.icon_glyph_size_xs.value();
                    let at = egui::Rect::from_min_size(
                        egui::pos2(rect.right() - pad_x - size, rect.center().y - size * 0.5),
                        egui::vec2(size, size),
                    );
                    paint_relation_mark(
                        ui,
                        theme,
                        ui.scope_id().with(("rules_l2", i)),
                        at,
                        active,
                        t_lang(lang, "settings.relation.tab_mark"),
                    );
                }
            }
        });
    });
}

/// 푸터 좌우 여백. 정본 footer `padding: space-md size-14` 의 size-14(본체 `SETTINGS_FOOTER_PAD_X` 와 같다).
/// primitive 는 공개되지 않아 이름을 둔다.
const FOOTER_PAD_X: LogicalPx = LogicalPx(14.0);

/// 푸터: 알림이 있으면 Cancel 왼쪽에 개수·Show, 오른쪽에 Cancel · Save. 여백은 정본 `space-md size-14`.
fn footer(ui: &mut egui::Ui, theme: &Theme, c: &Crop, count: usize) {
    let margin =
        egui::Margin::symmetric(FOOTER_PAD_X.value() as i8, theme.spacing_md.value() as i8);
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            Button::new(t_lang(c.lang, "button.save"))
                .variant(ButtonVariant::Primary)
                .show(ui, theme);
            Button::new(t_lang(c.lang, "button.cancel"))
                .variant(ButtonVariant::Ghost)
                .show(ui, theme);
            if c.notice && count > 0 {
                let message = notice_message(c.lang, count);
                let notice = SaveBlockedNotice {
                    message: &message,
                    outside: (!c.outside.is_empty())
                        .then(|| t_lang(c.lang, "settings.relation.save_blocked_outside")),
                    joiner: if message.ends_with('。') { "" } else { " " },
                    show: t_lang(c.lang, "settings.relation.show"),
                };
                save_blocked_notice(ui, theme, &notice);
            }
        });
    });
}

/// 개수 문장. 갤러리 언어(en)면 단수 변형을 고르는 `t_count`, 나란히 그리는 다른 언어면 그 언어 문장.
fn notice_message(lang: &str, count: usize) -> String {
    let n = count.to_string();
    if lang == "en" {
        t_count("settings.relation.save_blocked", count as u64, &[&n])
    } else {
        t_lang(lang, "settings.relation.save_blocked").replacen("{}", &n, 1)
    }
}

pub fn draw_save(ui: &mut egui::Ui, theme: &Theme) {
    let crop = |plugins, codex, sync, outside, notice, lang| Crop {
        plugins,
        codex,
        sync,
        outside,
        notice,
        lang,
    };
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        let frames = [
            (
                "before Save · marks on Plugins, codex and sync-tool · no notice",
                crop(true, BAD_CODEX, BAD_SYNC, &[], false, "en"),
            ),
            (
                "Save pressed on General › General · the mismatches are on another tab · nothing saved, window stays",
                crop(false, BAD_CODEX, BAD_SYNC, &[], true, "en"),
            ),
            (
                "codex fixed · count follows (en singular) · codex mark gone · Show goes to sync-tool",
                crop(true, OK_CODEX, BAD_SYNC, &[], true, "en"),
            ),
            (
                "Save pressed · approval policy was changed outside the window while it was open, so the window can't fix it",
                crop(true, SKIP_CODEX, OK_SYNC, OUT_APPROVAL, true, "en"),
            ),
        ];
        for (caption, c) in &frames {
            window_frame(ui, theme, caption, c);
        }
        for lang in crate::i18n::translated_languages() {
            let caption = format!("{lang} · notice for a value changed outside the window");
            window_frame(
                ui,
                theme,
                &caption,
                &crop(true, OUT_CODEX, OK_SYNC, OUT_APPROVAL, true, lang),
            );
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "Save",
                "enabled in every state · with a mismatch it writes nothing and the window stays open with every tab's edits",
            ),
            (
                "notice",
                "footer, left of Cancel · alertCircle icon-size-sm accent-danger · caption text-primary · Show ghost sm",
            ),
            (
                "count",
                "mismatched items in the whole window · follows edits · notice goes at 0",
            ),
            (
                "outside the window",
                "second sentence text-secondary · row: the rule line, then the outside line",
            ),
            (
                "Show",
                "first mismatched item in window order: L1, L2, row · again: the next, wrapping",
            ),
            (
                "marks",
                "alertCircle icon-size-xs accent-danger · selected L2 entry: accent-danger-on-active",
            ),
        ],
        &[
            TokenChip::new(
                "accent-danger",
                "notice glyph · marks",
                theme.accent_danger().to_egui(),
            ),
            TokenChip::new(
                "accent-danger-on-active",
                "mark on the selected L2 entry",
                theme.accent_danger_on_active().to_egui(),
            ),
            TokenChip::new("text-primary", "notice", theme.text_primary().to_egui()),
            TokenChip::new(
                "text-secondary",
                "outside sentence · outside line",
                theme.text_secondary().to_egui(),
            ),
        ],
    );
}
