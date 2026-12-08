use crate::{MarkerTarget, TutorialRuntime, all_topics, callout, catalog, marker};
use tasty_i18n::t;
use tasty_type_appearance::theme::Theme;

pub struct OverlayLayout {
    pub content: egui::Rect,
    pub pane: Option<egui::Rect>,
    pub surface: Option<egui::Rect>,
    pub in_workspace: bool,
    pub keyboard_focus: bool,
}

pub enum TutorialAction {
    None,
    Prepare(std::sync::Weak<()>),
    Save { topic: usize, completed: bool },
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
        MarkerTarget::Summary => None,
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
        let topic = &all_topics()[a.topic];
        let step = &topic.steps[a.step];
        let OverlayLayout {
            content,
            pane,
            surface,
            in_workspace,
            keyboard_focus,
        } = layout;
        let target = in_workspace
            .then(|| {
                resolve_marker_rect(
                    step.target,
                    content,
                    pane,
                    surface,
                    theme.tab_bar_height.value(),
                )
            })
            .flatten();
        let missing = !in_workspace || (step.target != MarkerTarget::Summary && target.is_none());
        let screen = ctx.screen_rect();
        if let Some(rect) = target {
            marker::paint_spotlight(ctx, screen, rect, theme);
        }
        let mut body = if missing {
            t("tutorial.target_missing").to_owned()
        } else {
            t(step.body_key).to_owned()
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
        if self.setup_error {
            body.push_str(&format!("\n\n{}", t("tutorial.setup_error")));
        }
        let prepare = step.requirement == catalog::Requirement::Prepare && !ready;
        let size = callout::measure_callout(ctx, theme, t(step.title_key), &body, screen.size());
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
        let click = callout::draw_callout(
            ctx,
            theme,
            placement,
            callout::CalloutProps {
                step: a.step + 1,
                total: topic.steps.len(),
                title: t(step.title_key),
                body: &body,
                first: a.step == 0,
                last: a.step + 1 == topic.steps.len(),
                size,
                ready: ready || (prepare && !self.preparing),
                prepare,
                keyboard_focus,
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang/en.toml");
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
