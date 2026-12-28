//! 계정 창에 페이지 하나를 등록하는 플러그인. 계정은 메모리에만 두는 보기용 목록이다.
//!
//! `account_page/one`·`two`는 이 실행 파일 하나를 서로 다른 플러그인으로 설치하는 매니페스트와 번역이다.
//! `tool-only`는 도구만 선언해 계정 창에 나오지 않는 매니페스트다. 설치 방법은
//! `docs/dev-guide/plugin-development.md`의 "계정 페이지"에 있다.

use std::collections::HashMap;

use tasty_plugin_sdk::{
    BusHandle, EguiMeshPopup, HostHandle, LogicalPx, Plugin, PluginEnv, PopupClosedCtx,
    PopupDeclSpec, PopupOpenCtx, PopupOpenResult, PopupScopeKind, PopupSetContextCtx, PopupSize,
    SurfaceCreateCtx, SurfaceResult, Translator,
};

/// 매니페스트 `[[contributes.account_pages]]`의 `popup_id`와 같다.
const PAGE_POPUP: &str = "accounts";

/// 이 플러그인의 번역. 호스트가 읽는 키는 모든 플러그인이 함께 쓰므로 플러그인마다 접두를 달리한다.
struct Texts {
    lang: Translator,
    prefix: String,
}

impl Texts {
    fn new(env: &PluginEnv) -> Self {
        let name = env.plugin_id.rsplit('.').next().unwrap_or_default();
        Self {
            lang: Translator::from_plugin_env(env),
            prefix: name.replace('-', "_"),
        }
    }

    fn t(&self, key: &str) -> String {
        self.lang.t(&format!("{}.{key}", self.prefix)).to_string()
    }
}

struct AccountPage {
    env: PluginEnv,
    texts: Texts,
    pages: HashMap<u64, EguiMeshPopup>,
    accounts: Vec<String>,
    draft: String,
}

impl Plugin for AccountPage {
    fn id(&self) -> &str {
        &self.env.plugin_id
    }

    fn version(&self) -> &str {
        "0.1.0"
    }

    fn on_start(&mut self, host: HostHandle, _bus: BusHandle) {
        // 계정 창은 자기 페이지 영역의 크기를 보내므로 이 크기는 팝업으로 열 때만 쓰인다.
        let size = PopupSize {
            width: LogicalPx(480.0),
            height: LogicalPx(320.0),
        };
        if let Err(error) =
            host.declare_popup(PAGE_POPUP, PopupDeclSpec::new(PopupScopeKind::Window, size))
        {
            tracing::warn!("could not declare the account page: {error}");
        }
    }

    fn create_surface(&mut self, _ctx: SurfaceCreateCtx) -> SurfaceResult {
        SurfaceResult::default()
    }

    fn open_popup(&mut self, ctx: PopupOpenCtx) -> PopupOpenResult {
        self.pages
            .insert(ctx.instance_id, EguiMeshPopup::new(ctx.instance_id));
        PopupOpenResult::default()
    }

    fn paint_popup(&mut self, ctx: PopupSetContextCtx) {
        let Some(page) = self.pages.get_mut(&ctx.params.instance_id) else {
            return;
        };
        let theme = ctx.params.theme.as_ref();
        let (texts, accounts, draft) = (&self.texts, &mut self.accounts, &mut self.draft);
        let painted = page.paint(&ctx.host, &ctx.params, |egui_ctx| {
            if let Some(theme) = theme {
                egui_ctx.set_visuals(if theme.is_light {
                    egui::Visuals::light()
                } else {
                    egui::Visuals::dark()
                });
            }
            draw(egui_ctx, texts, accounts, draft);
        });
        if let Err(error) = painted {
            tracing::warn!("could not draw the account page: {error}");
        }
    }

    fn on_popup_closed(&mut self, ctx: PopupClosedCtx) {
        self.pages.remove(&ctx.instance_id);
    }
}

fn draw(ctx: &egui::Context, texts: &Texts, accounts: &mut Vec<String>, draft: &mut String) {
    ctx.root_ui(|root| {
        egui::CentralPanel::default().show(root, |ui| {
            ui.heading(texts.t("page_title"));
            ui.horizontal(|ui| {
                let ink = ui.visuals().weak_text_color();
                let field = ui.add(
                    egui::TextEdit::singleline(draft)
                        .hint_text(egui::RichText::new(texts.t("name_hint")).color(ink)),
                );
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let add = ui.button(texts.t("add")).clicked();
                if (add || entered) && !draft.trim().is_empty() {
                    accounts.push(draft.trim().to_string());
                    draft.clear();
                }
            });
            let scroll =
                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Never,
                    ..Default::default()
                });
            scroll.show(ui, |ui| {
                let mut removed = None;
                for (index, account) in accounts.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(account);
                        if ui.button(texts.t("remove")).clicked() {
                            removed = Some(index);
                        }
                    });
                }
                if let Some(index) = removed {
                    accounts.remove(index);
                }
            });
        })
    });
}

fn main() -> anyhow::Result<()> {
    let env = PluginEnv::load()?;
    let texts = Texts::new(&env);
    tasty_plugin_sdk::run(AccountPage {
        env,
        texts,
        pages: HashMap::new(),
        accounts: Vec::new(),
        draft: String::new(),
    })
}
