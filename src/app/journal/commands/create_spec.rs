//! Application inputs for kind materialization. Surface IDs are targets, never focus aliases.
use crate::app::command::{ConvertSurfaceTarget, DomainIntent};
use serde::{Deserialize, Serialize};

/// CLI가 상대 파일·폴더와 함께 보내는 호출자 폴더의 키.
const FILE_BASE_KEY: &str = "file_base";

/// 상대 `file`을 호출자 폴더 기준 절대 경로로 바꾸고 기준 키를 지운다. `local`이 거짓이면 file은
/// 원격 경로이므로 그대로 두고, 이쪽 폴더인 기준 키만 지워 플러그인과 원격에 넘기지 않는다.
pub(super) fn resolve_relative_file(params: &mut serde_json::Value, local: bool) {
    let kind = params.get("type").and_then(|v| v.as_str());
    let kind = kind.map(str::to_owned);
    resolve_relative_paths(kind.as_deref(), params, local);
}

fn resolve_relative_paths(kind: Option<&str>, params: &mut serde_json::Value, local: bool) {
    let Some(object) = params.as_object_mut() else {
        return;
    };
    let base = object.remove(FILE_BASE_KEY);
    if !local {
        return;
    }
    let base = base
        .as_ref()
        .and_then(|v| v.as_str())
        .map(std::path::Path::new);
    let extra = match kind {
        Some("explorer") => Some("path"),
        Some("html") => Some("url"),
        _ => None,
    };
    for key in std::iter::once("file").chain(extra) {
        let Some(file) = object.get(key).and_then(|v| v.as_str()) else {
            continue;
        };
        if file.is_empty()
            || std::path::Path::new(file).is_absolute()
            || key == "url"
                && (file.contains("://") || file.starts_with("about:") || file.starts_with("data:"))
        {
            continue;
        }
        let resolved = match base {
            Some(dir) => tasty_utils::path_resolve::resolve_path_against(file, dir),
            None => tasty_utils::path_resolve::resolve_path(file),
        };
        if let Ok(path) = resolved
            && let Some(path) = path.to_str()
        {
            object.insert(key.into(), serde_json::Value::from(path));
        }
    }
}

/// 인자가 정한 cwd.
pub(in crate::app) fn explicit_cwd(params: &serde_json::Value) -> Option<std::path::PathBuf> {
    params
        .get("cwd")
        .and_then(|value| value.as_str())
        .map(std::path::PathBuf::from)
}

/// 없는 폴더를 cwd 로 받은 생성 요청의 거절 사유. 제때 답하지 않는 마운트면 접수하고, 터미널을 띄우는 스레드가
/// 띄우기 직전에 다시 확인한다([`PreparationInput::cwd_required`]).
///
/// [`PreparationInput::cwd_required`]: crate::runtime::journaling::journal_product::PreparationInput::cwd_required
pub(in crate::app) fn refuse_missing_cwd(cwd: Option<&std::path::Path>) -> Result<(), String> {
    match cwd {
        Some(path) if tasty_utils::path_probe::is_dir(path) == Some(false) => {
            Err(format!("cwd does not exist: {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// 없는 키에 종류의 기본값을 넣는다. 명시 cwd 가 있으면 @home 기본값이 그 cwd 를 가리지 않게 홈을 주지 않는다.
fn fill_new_tab_defaults(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    kind: &str,
    params: &mut serde_json::Value,
    has_cwd: bool,
) {
    if let Some(definition) = engine.runtime.surface_registry.get(kind) {
        let home = (!has_cwd).then(tasty_utils::path::os_home_dir);
        engine.apply_kind_default_params(&definition, params, home.flatten().as_deref());
    }
}

/// 화면에서 연 새 탭과 탐색기로 바꾼 surface에 종류의 기본값(탐색기는 마지막 보기 방식)을 넣는다. `tab.create`는
/// 이미 채워 와 바뀌지 않는다. 여는 폴더는 화면 경로가 정하므로 @home은 해석하지 않는다.
pub(super) fn fill_view_defaults(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    spec: &mut Spec,
) {
    let fills = match spec.destination {
        Destination::Tab { .. } => true,
        Destination::Convert { .. } => spec.kind == "explorer",
        _ => false,
    };
    if fills {
        fill_new_tab_defaults(engine, &spec.kind, &mut spec.params, true);
    }
}

/// 종류를 정해 연 창의 첫 surface 인자를 `tab.create` 와 같은 규칙으로 채운다.
pub(in crate::app::journal) fn complete_first_surface_params(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    kind: &str,
    params: &mut serde_json::Value,
    has_cwd: bool,
) {
    fill_new_tab_defaults(engine, kind, params, has_cwd);
    resolve_relative_paths(Some(kind), params, true);
}

fn default_placement() -> tasty_core::Placement {
    tasty_core::Placement::After
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Destination {
    Adopt {
        pane: u32,
        pty: u32,
    },
    Workspace {
        name: Option<String>,
        subtitle: Option<String>,
        description: Option<String>,
        category: Option<u32>,
    },
    Tab {
        pane: u32,
        name: Option<String>,
        activate: bool,
    },
    Pane {
        target: u32,
        #[serde(default = "default_placement")]
        placement: tasty_core::Placement,
        anchor: Option<u32>,

        direction: tasty_model::SplitDirection,
    },
    Surface {
        target: u32,
        #[serde(default = "default_placement")]
        placement: tasty_core::Placement,

        direction: tasty_model::SplitDirection,
    },
    Convert {
        surface: u32,
        respawn: bool,
    },
}

/// 생성 요청의 cwd 상속 원본. 원격 holder 요청만 `View` 외의 값을 가진다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CwdSource {
    /// 이 인스턴스 View의 선택을 이 인스턴스의 `inherit_cwd` 설정으로 상속한다. 로컬 요청의 규칙이며,
    /// 원격 요청이 기준을 싣지 않았을 때의 fallback이다.
    View,
    /// 요청이 지목한 surface의 실행 시점 cwd. 요청자가 이미 상속을 판단했으므로 이 인스턴스의 설정으로 막지 않는다.
    Surface(u32),
    /// 상속하지 않는다. View 선택도 쓰지 않는다.
    NoInherit,
}

impl CwdSource {
    /// 원격 요청이 실은 값. 모르는 값은 접수 단계에서 거절했으므로 여기 오지 않는다.
    pub fn of_remote(value: Option<&tasty_ipc::stream::InheritCwd>) -> Self {
        use tasty_ipc::stream::InheritCwd;
        match value {
            Some(InheritCwd::Surface(surface)) => CwdSource::Surface(*surface),
            Some(InheritCwd::NoInherit | InheritCwd::Unknown(_)) => CwdSource::NoInherit,
            None => CwdSource::View,
        }
    }
}

/// 원격 요청이 명시한 상속 원본의 cwd. 로컬 상속과 같이 `local_surface_cwd`로 읽는다(비터미널은
/// `source_cwd`). 모르면 None이고 그 뒤로는 kind 기본 규칙이다. 규칙은 `workspace.create`와 같다.
pub(super) fn named_source_cwd(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    surface: u32,
) -> Option<std::path::PathBuf> {
    crate::ipc::handler::structure::workspace::named_source_cwd(engine, surface).flatten()
}

/// View가 pane에서 고른 탭의 선택 surface. 기록이 없거나 낡았으면 첫 탭·첫 surface다.
pub(super) fn selected_in_view(
    core: &crate::core::CoreState,
    view: &crate::runtime::journaling::journal_product::CompletionView,
    pane: u32,
) -> Option<u32> {
    let pane = core.find_pane_by_id(pane)?;
    let tab = view
        .selected_tabs
        .get(&pane.id)
        .and_then(|id| pane.tabs.iter().find(|tab| tab.id == *id))
        .or_else(|| pane.tabs.first())?;
    view.selected_surfaces
        .get(&tab.id)
        .copied()
        .filter(|id| tab.contains_surface(*id))
        .or_else(|| tab.first_surface_id())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Spec {
    pub destination: Destination,
    pub kind: String,
    pub cwd: Option<std::path::PathBuf>,
    pub params: serde_json::Value,
}

impl Spec {
    pub fn from_intent(intent: &DomainIntent) -> Option<Self> {
        let (destination, kind, cwd, params) = match intent {
            DomainIntent::CreateWorkspace {
                cwd,
                kind,
                surface_params,
                name,
                subtitle,
                description,
                category,
            } => (
                Destination::Workspace {
                    name: name.clone(),
                    subtitle: subtitle.clone(),
                    description: description.clone(),
                    category: *category,
                },
                kind.clone(),
                cwd.clone(),
                surface_params.clone(),
            ),
            DomainIntent::CreateTab {
                pane_id,
                cwd,
                kind,
                name,
                surface_params,
                activate,
                ..
            } => (
                Destination::Tab {
                    pane: *pane_id,
                    name: name.clone(),
                    activate: *activate,
                },
                kind.clone(),
                cwd.clone(),
                surface_params.clone(),
            ),
            DomainIntent::SplitPane {
                placement,
                anchor,
                target_pane_id,
                direction,
                cwd,
                kind,
                surface_params,
                ..
            } => (
                Destination::Pane {
                    placement: *placement,
                    anchor: *anchor,
                    target: *target_pane_id,
                    direction: *direction,
                },
                kind.clone(),
                cwd.clone(),
                surface_params.clone(),
            ),
            DomainIntent::SplitSurface {
                placement,
                target_surface_id,
                direction,
                cwd,
                kind,
                surface_params,
            } => (
                Destination::Surface {
                    placement: *placement,
                    target: *target_surface_id,
                    direction: *direction,
                },
                kind.clone(),
                cwd.clone(),
                surface_params.clone(),
            ),
            DomainIntent::ConvertSurface { surface_id, target } => {
                let (kind, cwd, params) = match target {
                    ConvertSurfaceTarget::Power { .. } => return None,
                    ConvertSurfaceTarget::Terminal { cwd } => {
                        ("terminal".into(), cwd.clone(), serde_json::json!({}))
                    }
                    ConvertSurfaceTarget::Kind { cwd, kind, params } => {
                        (kind.clone(), cwd.clone(), params.clone())
                    }
                };
                (
                    Destination::Convert {
                        surface: *surface_id,
                        respawn: false,
                    },
                    kind,
                    cwd,
                    params,
                )
            }
            _ => return None,
        };
        Some(Self {
            destination,
            kind,
            cwd,
            params,
        })
    }
}

impl Spec {
    pub fn from_public(
        request: &crate::ipc::protocol::JsonRpcRequest,
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        view: &crate::runtime::journaling::journal_product::CompletionView,
        source: CwdSource,
    ) -> Result<Self, crate::ipc::protocol::JsonRpcResponse> {
        use crate::ipc::{handler::pipeline::params, protocol::JsonRpcResponse};
        let id = serde_json::Value::Null;
        let bad = |message: String| JsonRpcResponse::invalid_params(id.clone(), message);
        let mut input = request.params.clone();
        let mut kind = input
            .get("type")
            .and_then(|value| value.as_str())
            .unwrap_or("terminal")
            .to_owned();
        let explicit_cwd = explicit_cwd(&input);
        let selected = |pane: u32| selected_in_view(engine.core, view, pane);
        // `selected`는 View 규칙의 상속 원본이다. 원격 요청이 원본을 정했으면 그 값만 쓴다.
        let inherit = |selected: Option<u32>| match source {
            CwdSource::View if engine.runtime.settings.general.inherit_cwd => {
                selected.and_then(|surface| engine.local_surface_cwd(surface))
            }
            CwdSource::View | CwdSource::NoInherit => None,
            CwdSource::Surface(surface) => named_source_cwd(engine, surface),
        };
        let (destination, cwd) = match request.method.as_str() {
            "surface.file.open" => {
                let surface = params::require_u32(&input, "surface_id", &id)?;
                let path = input
                    .get("path")
                    .and_then(|value| value.as_str())
                    .ok_or_else(|| bad("Missing required 'path' parameter".into()))?
                    .to_owned();
                if path.is_empty() {
                    return Err(bad("Empty file path".into()));
                }
                kind = input
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| bad("Missing required 'kind' parameter".into()))?
                    .to_owned();
                if !engine
                    .runtime
                    .surface_registry
                    .get_live(&kind)
                    .is_some_and(|def| def.opens_file())
                {
                    return Err(bad(format!("Surface kind '{kind}' does not accept a file")));
                }
                input = serde_json::json!({"file":path,"file_base":input.get(FILE_BASE_KEY)});
                (
                    Destination::Convert {
                        surface,
                        respawn: false,
                    },
                    None,
                )
            }
            "pty.attach_surface" => {
                kind = "terminal".into();
                (
                    Destination::Adopt {
                        pane: params::require_u32(&input, "pane_id", &id)?,
                        pty: params::require_u32(&input, "id", &id)?,
                    },
                    None,
                )
            }
            "tab.create" => {
                let pane = params::require_u32(&input, "pane_id", &id)?;
                if engine.find_pane_by_id(pane).is_none() {
                    return Err(bad(format!("Pane {pane} not found")));
                }
                fill_new_tab_defaults(engine, &kind, &mut input, explicit_cwd.is_some());
                // 명시 cwd 는 kind 와 관계없이 넘긴다. 상속은 terminal 만 한다.
                let cwd = if kind == "terminal" {
                    explicit_cwd.or_else(|| inherit(selected(pane)))
                } else {
                    explicit_cwd
                };
                (
                    Destination::Tab {
                        pane,
                        name: input
                            .get("name")
                            .and_then(|value| value.as_str())
                            .map(str::to_owned),
                        activate: false,
                    },
                    cwd,
                )
            }
            "split" => {
                let surface = crate::ipc::handler::structure::pane::resolve_surface_target(&input);
                let pane = params::optional_u32(&input, "target_pane", &id)?;
                if surface.is_none() && pane.is_none() {
                    return Err(bad("Missing target. Use 'target_surface' (surface ID or nickname) and/or 'target_pane' (pane ID)".into()));
                }
                if surface.is_some() && pane.is_some() {
                    return Err(bad(
                        "Cannot specify both 'target_surface' and 'target_pane'. Use one.".into(),
                    ));
                }
                refuse_missing_cwd(explicit_cwd.as_deref()).map_err(&bad)?;
                if let Some(definition) = engine.runtime.surface_registry.get_live(&kind)
                    && let Some(missing) = definition.first_missing_required_param(&input)
                {
                    return Err(bad(format!(
                        "Missing '{missing}' parameter for {kind} type"
                    )));
                }
                let direction = match input.get("direction").and_then(|value| value.as_str()) {
                    Some("horizontal" | "h") => tasty_model::SplitDirection::Horizontal,
                    _ => tasty_model::SplitDirection::Vertical,
                };
                match input.get("level").and_then(|value| value.as_str()) {
                    Some("pane" | "pane-group") => {
                        let target = pane
                            .or_else(|| {
                                surface.and_then(|surface| engine.find_pane_for_surface(surface))
                            })
                            .ok_or_else(|| {
                                bad(format!("Surface {} not found", surface.unwrap_or(0)))
                            })?;
                        (
                            Destination::Pane {
                                target,
                                direction,
                                placement: tasty_core::Placement::After,
                                anchor: None,
                            },
                            if kind == "terminal" {
                                explicit_cwd.or_else(|| inherit(selected(target)))
                            } else {
                                explicit_cwd
                            },
                        )
                    }
                    Some("surface") => {
                        let target = surface.ok_or_else(|| {
                            bad(
                                "Surface-level split requires 'target_surface', not 'target_pane'"
                                    .into(),
                            )
                        })?;
                        (
                            Destination::Surface {
                                target,
                                direction,
                                placement: tasty_core::Placement::After,
                            },
                            if kind == "terminal" {
                                explicit_cwd.or_else(|| inherit(Some(target)))
                            } else {
                                explicit_cwd
                            },
                        )
                    }
                    Some(other) => {
                        return Err(bad(format!("Invalid level '{other}'. Use: pane, surface")));
                    }
                    None => return Err(bad("Missing 'level' parameter".into())),
                }
            }
            "surface.respawn_terminal" => {
                kind = "terminal".into();
                let surface = params::require_u32(&input, "surface_id", &id)?;
                if engine.runtime.terminals.get(surface).is_none() {
                    return Err(bad(format!("Surface {surface} is not a terminal")));
                }
                (
                    Destination::Convert {
                        surface,
                        respawn: true,
                    },
                    explicit_cwd,
                )
            }
            _ => return Err(bad("unsupported kind creation method".into())),
        };
        refuse_missing_cwd(cwd.as_deref()).map_err(&bad)?;
        let mirror = match &destination {
            Destination::Tab { pane, .. } | Destination::Pane { target: pane, .. } => {
                selected(*pane).is_some_and(|surface| engine.is_mirror_surface(surface))
            }
            Destination::Surface { target, .. } => engine.is_mirror_surface(*target),
            Destination::Convert { surface, .. } => engine.is_mirror_surface(*surface),
            _ => false,
        };
        resolve_relative_file(&mut input, !mirror);
        Ok(Self {
            destination,
            kind,
            cwd,
            params: input,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Destination, Spec, resolve_relative_file};
    use serde_json::json;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn a_live_pane_cannot_replace_a_lost_file_dispatch_anchor() {
        let mut session = crate::state::tests::test_state().1;
        session.journal_binding =
            Some(crate::runtime::journaling::journal_product::EngineBinding {
                journal_id: "journal".into(),
                stream: "slot".into(),
                incarnation: 1,
                runtime_epoch: 1,
                published_cut: Some(1),
                revision: Some(1),
            });
        let ws = session.core_state.workspace_at(0).unwrap();
        let live = ws.all_surface_ids()[0];
        let target = session.core_state.find_pane_for_surface(live).unwrap();
        let spec = |sid| Spec {
            destination: Destination::Pane {
                target,
                anchor: Some(sid),
                placement: tasty_core::Placement::Before,
                direction: tasty_model::SplitDirection::Vertical,
            },
            kind: "terminal".into(),
            cwd: None,
            params: json!({}),
        };
        assert!(super::super::create::Request::from_spec(spec(live), &session).is_ok());
        let failure = super::super::create::Request::from_spec(spec(u32::MAX), &session)
            .err()
            .unwrap();
        assert!(failure.error.unwrap().message.contains("no longer belongs"));
    }

    fn base() -> std::path::PathBuf {
        std::path::PathBuf::from(if cfg!(windows) { r"C:\work" } else { "/work" })
    }

    #[test]
    fn creation_resolves_kind_specific_local_paths_without_rewriting_mirrors_or_urls() {
        for (kind, key) in [("explorer", "path"), ("html", "url")] {
            let mut local = json!({"type":kind,key:"docs/file","file_base":base()});
            let mut mirror = local.clone();
            resolve_relative_file(&mut local, true);
            resolve_relative_file(&mut mirror, false);
            assert_eq!(
                local[key],
                json!(base().join_local("docs").join_local("file"))
            );
            assert_eq!(mirror, json!({"type":kind,key:"docs/file"}));
        }
        for url in [
            "https://example.org/a",
            "file:///a",
            "about:blank",
            "data:text/plain,a",
        ] {
            let mut params = json!({"type":"html","url":url,"file_base":base()});
            resolve_relative_file(&mut params, true);
            assert_eq!(params, json!({"type":"html","url":url}));
        }
    }

    #[test]
    fn a_relative_file_resolves_against_the_caller_folder() {
        for (file, expected) in [
            ("a.md", base().join_local("a.md")),
            ("./a.md", base().join_local("a.md")),
            ("docs/a.md", base().join_local("docs").join_local("a.md")),
        ] {
            let mut params = json!({"file": file, "file_base": base()});
            resolve_relative_file(&mut params, true);
            assert_eq!(params, json!({"file": expected}), "{file}");
        }
    }

    #[test]
    fn an_absolute_file_is_kept_and_a_missing_base_uses_launch_dir() {
        let absolute = base().join_local("a.md");
        let mut params = json!({"file": absolute, "file_base": "/elsewhere"});
        resolve_relative_file(&mut params, true);
        assert_eq!(params, json!({"file": absolute}));
        let mut params = json!({"file": "a.md"});
        resolve_relative_file(&mut params, true);
        assert_eq!(
            params,
            json!({"file": tasty_utils::path_resolve::resolve_path("a.md").unwrap()})
        );
    }

    /// mirror 대상의 file은 원격 경로이고 기준 키는 이쪽 폴더라 원격에 보내지 않는다.
    #[test]
    fn a_mirror_target_keeps_the_remote_file_and_drops_the_local_base() {
        let mut params = json!({"file": "a.md", "file_base": base()});
        resolve_relative_file(&mut params, false);
        assert_eq!(params, json!({"file": "a.md"}));
    }

    fn view() -> crate::runtime::journaling::journal_product::CompletionView {
        crate::runtime::journaling::journal_product::CompletionView {
            mirror_count: 0,
            focused_panes: Default::default(),
            selected_tabs: Default::default(),
            selected_surfaces: Default::default(),
        }
    }

    #[test]
    fn file_open_uses_a_live_file_kind_and_the_targets_path_base() {
        use crate::runtime::surfaces::surface_registry::{KindSource, test_definition};
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let mirror = crate::state::tests::add_mirror_test_workspace(&mut state, &mut engine);
        let local = engine
            .core
            .local_workspaces()
            .first()
            .unwrap()
            .all_surface_ids()[0];
        let mut viewer = test_definition("third-party-reader");
        viewer.source = KindSource::Plugin("org.example.reader".into());
        viewer.capabilities.mirror_content = true;
        engine.runtime.surface_registry.register(viewer);
        let open = |surface: u32, kind: &str, path: &str| {
            let request = serde_json::from_value(json!({
                "jsonrpc":"2.0","method":"surface.file.open","id":1,
                "params":{"surface_id":surface,"kind":kind,"path":path,"file_base":base()}
            }))
            .unwrap();
            Spec::from_public(&request, &engine.as_ref(), &view(), super::CwdSource::View)
        };
        for (surface, expected) in [
            (local, json!(base().join_local("a.txt"))),
            (mirror, json!("a.txt")),
        ] {
            let spec = open(surface, "third-party-reader", "a.txt").unwrap();
            assert_eq!(spec.kind, "third-party-reader");
            assert!(
                matches!(spec.destination,Destination::Convert{surface:target,respawn:false} if target == surface)
            );
            assert_eq!(spec.params, json!({"file":expected}));
        }
        assert!(open(local, "terminal", "a.txt").is_err());
        assert!(open(local, "third-party-reader", "").is_err());
        engine
            .runtime
            .surface_registry
            .withdraw_plugin("org.example.reader");
        assert!(open(local, "third-party-reader", "a.txt").is_err());
    }

    /// 대상이 어느 workspace에 있는지로 file을 바꿀지 정한다.
    #[test]
    fn the_target_workspace_decides_whether_the_file_is_resolved() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let mirror = crate::state::tests::add_mirror_test_workspace(&mut state, &mut engine);
        let local = engine
            .core
            .local_workspaces()
            .first()
            .expect("local workspace")
            .all_surface_ids()[0];
        for (surface, expected) in [
            (local, json!(base().join_local("a.md"))),
            (mirror, json!("a.md")),
        ] {
            let request: crate::ipc::protocol::JsonRpcRequest = serde_json::from_value(json!({
                "jsonrpc": "2.0",
                "method": "split",
                "id": null,
                "params": {
                    "level": "surface", "target_surface": surface, "type": "empty",
                    "file": "a.md", "file_base": base(),
                },
            }))
            .expect("request");
            let spec =
                Spec::from_public(&request, &engine.as_ref(), &view(), super::CwdSource::View)
                    .expect("spec");
            assert!(matches!(spec.destination, Destination::Surface { .. }));
            assert_eq!(spec.params["file"], expected, "surface {surface}");
            assert!(spec.params.get("file_base").is_none());
        }
    }
}
