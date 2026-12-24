use crate::lesson::{CardBounds, LessonCard, LessonEvent, LessonLayout, LessonResponse, draw_card};
use crate::{ActiveTutorial, MarkerTarget, TutorialRuntime, callout, catalog, marker};
use tasty_i18n::t;
use tasty_type_appearance::theme::Theme;

pub struct OverlayLayout {
    pub content: egui::Rect,
    pub sidebar: [Option<egui::Rect>; 4],
    pub categories_enabled: bool,
    pub pane: Option<egui::Rect>,
    pub surface: Option<egui::Rect>,
    pub in_workspace: bool,
    pub keyboard_focus: bool,
}

pub enum TutorialAction {
    None,
    Prepare(std::sync::Weak<()>),
    /// 고른 프로필의 확인을 시작했다. 값은 `begin_check`가 준 표다.
    Check(std::sync::Weak<()>),
    Save {
        topic: usize,
        completed: bool,
    },
    OpenCatalog,
}

pub fn resolve_marker_rect(
    target: MarkerTarget,
    content: egui::Rect,
    pane: Option<egui::Rect>,
    surface: Option<egui::Rect>,
    tab_height: f32,
) -> Option<egui::Rect> {
    match target {
        MarkerTarget::ContentArea => Some(content),
        MarkerTarget::Pane => pane,
        MarkerTarget::Surface => surface,
        MarkerTarget::TabHeader => pane.map(|p| {
            egui::Rect::from_min_size(p.min, egui::vec2(p.width(), tab_height.min(p.height())))
        }),
        MarkerTarget::WorkspaceList
        | MarkerTarget::Tools
        | MarkerTarget::Plugins
        | MarkerTarget::Settings
        | MarkerTarget::Summary => None,
    }
}

fn shortcut_or_unset(
    step: &catalog::Step,
    shortcut: Option<String>,
    text: impl Fn(&str) -> String,
) -> String {
    shortcut.unwrap_or_else(|| text(step.binding_unset_key()))
}

impl TutorialRuntime {
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        theme: &Theme,
        layout: OverlayLayout,
        shortcut_for: impl Fn(&str) -> Option<String>,
    ) -> TutorialAction {
        let Some(a) = self.active else {
            return TutorialAction::None;
        };
        let Some(position) = self.position() else {
            return TutorialAction::None;
        };
        let topic = self.entry(a.topic);
        let step = &topic.steps[a.step];
        let title = t(topic
            .plugin
            .map_or(step.title_key, |p| p.title_key.as_str()))
        .to_owned();
        let OverlayLayout {
            content,
            sidebar,
            categories_enabled,
            pane,
            surface,
            in_workspace,
            keyboard_focus,
        } = layout;
        let target = in_workspace
            .then(|| match step.target {
                MarkerTarget::WorkspaceList => sidebar[0],
                MarkerTarget::Tools => sidebar[1],
                MarkerTarget::Plugins => sidebar[2],
                MarkerTarget::Settings => sidebar[3],
                other => {
                    resolve_marker_rect(other, content, pane, surface, theme.tab_bar_height.value())
                }
            })
            .flatten();
        let missing = !in_workspace || (step.target != MarkerTarget::Summary && target.is_none());
        let screen = ctx.viewport_rect();
        if let Some(rect) = target {
            marker::paint_spotlight(ctx, screen, rect, theme);
        }
        let card = self.lesson_card(&|key| t(key).to_owned());
        if let Some(card) = card {
            let card = if missing {
                card.target_missing(&|key| t(key).to_owned())
            } else {
                card
            };
            return self.draw_lesson(ctx, theme, card, target, keyboard_focus);
        }
        let dots = topic.branches.is_empty();
        let mut body = if missing {
            t("tutorial.target_missing").to_owned()
        } else {
            t(if step.id == "sidebar_groups" && categories_enabled {
                "tutorial.groups_enabled"
            } else {
                topic.plugin.map_or(step.body_key, |p| p.body_key.as_str())
            })
            .to_owned()
        };
        if let Some(action) = step.action {
            let shortcut = shortcut_or_unset(step, shortcut_for(action), |key| t(key).to_owned());
            body.push_str(&format!(
                "\n\n{}: {}",
                t("tutorial.binding_label"),
                shortcut
            ));
        }
        let ready = self.ready() && !missing;
        if step.requirement != catalog::Requirement::Read && ready {
            body.push_str(&format!("\n\n{}", t("tutorial.action_done")));
        }
        if self.save_error {
            body.push_str(&format!("\n\n{}", t("tutorial.save_error")));
        }
        if self.setup_error.is_some() {
            body.push_str(&format!("\n\n{}", t("tutorial.setup_error")));
        }
        let prepare = step.requirement == catalog::Requirement::Prepare && !ready;
        let mut size = callout::measure_callout(ctx, theme, &title, &body, screen.size());
        let screenshot =
            (step.id == "remote_badge" && !missing).then(|| callout::remote_badge(ctx));
        if let Some(image) = screenshot.as_ref() {
            size.y = (size.y + size.x * image.aspect_ratio().recip()).min(screen.height());
        }
        let placement = callout::place_callout(
            target.unwrap_or(egui::Rect::from_center_size(
                screen.center(),
                egui::Vec2::ZERO,
            )),
            size,
            screen,
            theme.spacing_md.value(),
            theme.spacing_sm.value(),
        );
        let button_enabled = ready || (prepare && !self.preparing);
        let focus_next = keyboard_focus
            && button_enabled
            && (self.focused_step != Some(a) || ctx.memory(|m| m.focused().is_none()));
        if focus_next {
            self.focused_step = Some(a);
        }
        let click = callout::draw_callout(
            ctx,
            theme,
            placement,
            callout::CalloutProps {
                screenshot: screenshot.as_ref(),
                step: position.number,
                total: position.total,
                dots,
                title: &title,
                body: &body,
                first: position.first,
                last: position.last,
                size,
                ready: button_enabled,
                prepare,
                focus_next,
                anchored: target.is_some_and(|target| {
                    !target.intersects(egui::Rect::from_min_size(placement.pos, size))
                }),
            },
        );
        self.callout_rect = Some(click.rect);
        self.callout_drawn = true;
        if click.clicked
            || !matches!(
                click.action,
                callout::CalloutClick::None | callout::CalloutClick::Practice
            )
        {
            self.keyboard_focus = true;
        }
        match click.action {
            callout::CalloutClick::Next if prepare => {
                TutorialAction::Prepare(self.begin_preparation())
            }
            callout::CalloutClick::Next => TutorialAction::Save {
                topic: a.topic,
                completed: self.advance(),
            },
            callout::CalloutClick::Back => {
                self.back();
                TutorialAction::Save {
                    topic: a.topic,
                    completed: false,
                }
            }
            callout::CalloutClick::Skip => TutorialAction::OpenCatalog,
            callout::CalloutClick::Practice => {
                self.keyboard_focus = false;
                TutorialAction::None
            }
            callout::CalloutClick::None => TutorialAction::None,
        }
    }
}

impl TutorialRuntime {
    fn draw_lesson(
        &mut self,
        ctx: &egui::Context,
        theme: &Theme,
        card: LessonCard,
        target: Option<egui::Rect>,
        keyboard_focus: bool,
    ) -> TutorialAction {
        let Some(active) = self.active else {
            return TutorialAction::None;
        };
        let screen = ctx.viewport_rect();
        if card.is_picture() {
            marker::paint_backdrop(ctx, screen, theme);
        }
        let waited = self.waited(ctx, active, card.waiting_on());
        let card = card.waited(waited, &|key| t(key).to_owned());
        let margin = theme.spacing_lg.value() * 2.0;
        let bounds = CardBounds {
            width: screen.width() - margin,
            height: screen.height() - margin,
        };
        let layer = callout::callout_layer();
        let measure = egui::Ui::new(
            ctx.clone(),
            egui::Id::unique("tutorial_card_measure"),
            egui::UiBuilder::new().layer_id(layer).invisible(),
        );
        let layout = LessonLayout::new(&measure, theme, &card, bounds);
        let (gap, safe) = (theme.spacing_md.value(), theme.spacing_sm.value());
        let (pos, placement) = callout::place_card(target, layout.size, screen, gap, safe);
        let focus = keyboard_focus
            && (self.focused_step != Some(active) || ctx.memory(|m| m.focused().is_none()));
        let id = egui::Id::unique(("tutorial_card", active.topic, active.step));
        let area = egui::Area::new(layer.id)
            .order(layer.order)
            .fixed_pos(pos)
            .show(ctx, |ui| draw_card(ui, theme, &card, &layout, id, focus));
        let LessonResponse {
            event,
            rect,
            focused,
        } = area.inner;
        if let Some(placement) = placement {
            let painter = ctx.layer_painter(area.response.layer_id);
            callout::paint_tail(&painter, rect, theme, placement);
        }
        if focused {
            self.focused_step = Some(active);
        }
        self.callout_rect = Some(rect);
        self.callout_drawn = true;
        let pressed = ctx.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|at| rect.contains(at))
        });
        if pressed || !matches!(event, LessonEvent::None | LessonEvent::Practice) {
            self.keyboard_focus = true;
        }
        self.apply_lesson(ctx, active, event)
    }

    /// 같은 상태를 기다린 초. 단계나 기다리는 것이 바뀌면 다시 센다.
    fn waited(&mut self, ctx: &egui::Context, active: ActiveTutorial, on: Option<&str>) -> u64 {
        let Some(on) = on else {
            self.waiting = None;
            return 0;
        };
        let now = ctx.input(|input| input.time);
        let since = match &self.waiting {
            Some((step, text, since)) if *step == active && text == on => *since,
            _ => {
                self.waiting = Some((active, on.to_owned(), now));
                now
            }
        };
        // 움직임을 줄인 화면에서도 시간 글이 바뀐다.
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        (now - since).max(0.0) as u64
    }

    fn apply_lesson(
        &mut self,
        ctx: &egui::Context,
        active: ActiveTutorial,
        event: LessonEvent,
    ) -> TutorialAction {
        let requirement = self.requirement();
        match event {
            LessonEvent::None => TutorialAction::None,
            LessonEvent::Move(direction) => {
                self.move_choice(direction);
                TutorialAction::None
            }
            LessonEvent::Choose(row) => {
                self.choose_row(row);
                TutorialAction::None
            }
            LessonEvent::Primary if self.ready() => TutorialAction::Save {
                topic: active.topic,
                completed: self.advance(),
            },
            LessonEvent::Primary if requirement == Some(catalog::Requirement::Prepare) => {
                TutorialAction::Prepare(self.begin_preparation())
            }
            LessonEvent::Primary => self
                .begin_check()
                .map_or(TutorialAction::None, TutorialAction::Check),
            LessonEvent::Cancel => {
                self.cancel_check();
                self.cancel_preparation();
                TutorialAction::None
            }
            LessonEvent::Back => {
                self.back();
                TutorialAction::Save {
                    topic: active.topic,
                    completed: false,
                }
            }
            LessonEvent::Topics => TutorialAction::OpenCatalog,
            LessonEvent::Practice => {
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                self.keyboard_focus = false;
                TutorialAction::None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    fn r(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    #[test]
    fn content_area_target_always_resolves() {
        let content = r(100.0, 0.0, 900.0, 600.0);
        let got = resolve_marker_rect(MarkerTarget::ContentArea, content, None, None, 24.0);
        assert_eq!(got, Some(content));
    }

    #[test]
    fn tab_header_is_top_strip_of_pane() {
        let content = r(100.0, 0.0, 900.0, 600.0);
        let pane = r(100.0, 0.0, 900.0, 580.0);
        let got = resolve_marker_rect(MarkerTarget::TabHeader, content, Some(pane), None, 24.0)
            .expect("resolves");
        assert_eq!(got.min, pane.min);
        assert_eq!(got.width(), pane.width());
        assert_eq!(got.height(), 24.0);
    }

    #[test]
    fn pane_and_surface_pass_through() {
        let content = r(100.0, 0.0, 900.0, 600.0);
        let pane = r(100.0, 24.0, 900.0, 556.0);
        let surface = r(108.0, 32.0, 884.0, 540.0);
        assert_eq!(
            resolve_marker_rect(MarkerTarget::Pane, content, Some(pane), Some(surface), 24.0),
            Some(pane)
        );
        assert_eq!(
            resolve_marker_rect(
                MarkerTarget::Surface,
                content,
                Some(pane),
                Some(surface),
                24.0
            ),
            Some(surface)
        );
    }

    /// Given 단축키가 지정되지 않은 분할 단계와 다른 단계, When 단축키 줄 글을 만들면, Then 분할 단계는 명령
    /// 팔레트를 쓰라는 문구를, 다른 단계는 기존 미지정 문구를 보인다. 단축키가 있으면 그 표시가 그대로 간다.
    /// 번역표는 시험이 내장 영어 파일에서 직접 만든다. 전역 번역 저장소와 사용자 덮어쓰기 파일을 읽지 않는다.
    #[test]
    fn an_unset_split_shortcut_points_at_the_command_palette() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join_local("../../lang/en.toml");
        let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut table = std::collections::HashMap::new();
        tasty_i18n::flatten_catalog_toml("", &doc, &mut table);
        let text = |key: &str| table[key].clone();
        let steps: Vec<&catalog::Step> = catalog::all_topics()
            .iter()
            .flat_map(|topic| topic.steps)
            .filter(|step| step.action.is_some())
            .collect();
        let split = steps
            .iter()
            .find(|step| step.id == "split_pane")
            .expect("분할 단계");
        let other = steps
            .iter()
            .find(|step| step.id != "split_pane")
            .expect("다른 단계");
        assert_eq!(
            shortcut_or_unset(split, None, text),
            "Unassigned — use the command palette"
        );
        assert_eq!(
            shortcut_or_unset(other, None, text),
            "Unassigned — use the menu"
        );
        assert_eq!(
            shortcut_or_unset(split, Some("Ctrl+Shift+D".to_owned()), text),
            "Ctrl+Shift+D"
        );
    }

    #[test]
    fn unresolved_pane_surface_is_none() {
        let content = r(100.0, 0.0, 900.0, 600.0);
        assert_eq!(
            resolve_marker_rect(MarkerTarget::Pane, content, None, None, 24.0),
            None
        );
        assert_eq!(
            resolve_marker_rect(MarkerTarget::Surface, content, None, None, 24.0),
            None
        );
    }
}
