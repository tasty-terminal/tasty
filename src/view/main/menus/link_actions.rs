use super::super::MainView;
use crate::platform::native_menu::MenuItem;
use crate::runtime::engine::engine_read::EngineRead;
use tasty_settings::link_handlers::{LinkAction, LinkChoices};

const FIRST_ACTION: u32 = 10;

pub(in super::super) fn choices(engine: &EngineRead<'_>, sid: u32, uri: &str) -> LinkChoices {
    let Some(ws) = engine
        .find_workspace_index_for_surface(sid)
        .and_then(|(idx, _)| engine.workspace_at(idx))
    else {
        return LinkChoices::default();
    };
    let category = engine
        .categories()
        .iter()
        .find(|c| c.id == ws.category)
        .map_or("", |c| c.name.as_str());
    LinkChoices::resolve(
        &engine.settings.general.link_handlers,
        uri,
        &ws.name,
        category,
    )
}

pub(super) fn append_actions(items: &mut Vec<MenuItem>, choices: LinkChoices) -> Vec<LinkAction> {
    use crate::i18n::t;
    let mut actions = vec![];
    let mut add = |label: String, action| {
        items.push(MenuItem::new(FIRST_ACTION + actions.len() as u32, label));
        actions.push(action);
    };
    add(
        t("terminal_context_menu.link_system").into(),
        LinkAction::System,
    );
    for (label, path) in choices.programs {
        add(label, LinkAction::Program(path));
    }
    add(
        t("terminal_context_menu.link_address").into(),
        LinkAction::Clipboard,
    );
    actions
}

pub(super) fn selected(id: u32, actions: Vec<LinkAction>) -> Option<LinkAction> {
    actions
        .into_iter()
        .nth(id.checked_sub(FIRST_ACTION)? as usize)
}

impl MainView {
    pub(in super::super) fn open_external_link(
        &mut self,
        engine: &EngineRead<'_>,
        sid: u32,
        uri: String,
        x: f32,
        y: f32,
    ) {
        let mut choices = choices(engine, sid, &uri);
        let action = choices.default.take().unwrap_or(LinkAction::System);
        if action != LinkAction::Ask {
            self.run_link_action(sid, uri, action);
            return;
        }
        let mut items = Vec::new();
        let actions = append_actions(&mut items, choices);
        self.open_native_menu(engine, x, y, &items, move |this, engine, result| {
            if engine.has_surface(sid)
                && !engine.live.occupancy.is_hard_occupied(sid)
                && let Some(action) = result.and_then(|id| selected(id, actions))
            {
                this.run_link_action(sid, uri, action);
            }
        });
    }

    pub(super) fn run_link_action(&mut self, sid: u32, uri: String, action: LinkAction) {
        let scope = crate::adapters::ui::ToastScope::Surface(sid);
        let program = match action {
            LinkAction::Clipboard => {
                self.copy_text(
                    &uri,
                    false,
                    crate::clipboard::copy::CopyToast::Copied,
                    Vec::new(),
                    scope,
                );
                return;
            }
            LinkAction::Program(path) => Some(path),
            LinkAction::System => None,
            LinkAction::Ask => return,
        };
        let failure = crate::terminal_link::open_failure_message("toast.open_link_failed", &uri);
        self.state
            .pending_os_opens
            .push(crate::app::files::os_open::WindowOpen {
                program,
                uri,
                failure: Some((failure, scope)),
                run: None,
                picked: None,
            });
    }
}

#[test]
fn link_action_menu_keeps_the_system_choice_separate_from_explicit_browsers() {
    let mut items = Vec::new();
    let actions = append_actions(
        &mut items,
        LinkChoices {
            default: Some(LinkAction::Ask),
            programs: vec![
                ("Chrome".into(), "/chrome".into()),
                ("Firefox".into(), "/firefox".into()),
            ],
        },
    );
    assert_eq!(items.len(), 4);
    assert_eq!(items[1].label, "Chrome");
    assert_eq!(items[2].label, "Firefox");
    assert_eq!(
        selected(items[0].id, actions.clone()),
        Some(LinkAction::System)
    );
    assert_eq!(
        selected(items[2].id, actions.clone()),
        Some(LinkAction::Program("/firefox".into()))
    );
    assert_eq!(selected(items[3].id, actions), Some(LinkAction::Clipboard));
}
