//! Non-journal execution requests carry targets observed by a View, never a mutable Engine borrow.
//! 여기의 일반 명령은 일반 dispatch만 실행한다. 프레임 단계 효과는 `super::frame_effect`에 있다.
use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::surfaces::surface_binding::SurfaceBinding;

impl SurfaceBinding {
    #[cfg(feature = "gui")]
    pub(crate) fn take_mouse_capture_hint(
        &self,
        engine: &mut EngineMut<'_>,
        foreground_generation: u64,
    ) -> Option<u32> {
        if !self.current(&engine.as_ref())
            || engine.foreground_generation(self.surface_id()) != foreground_generation
            || !engine.runtime.settings.general.mouse_capture_hint
            || engine
                .foreground_name(self.surface_id())
                .is_some_and(|name| {
                    engine
                        .runtime
                        .settings
                        .general
                        .mouse_capture_banner_disabled_for(name)
                })
        {
            return None;
        }
        engine
            .runtime
            .terminals
            .get_mut(self.surface_id())?
            .take_mouse_capture_hint()
            .then_some(self.surface_id())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ZoomChange {
    In,
    Out,
    Reset,
}

#[derive(Clone, Debug)]
pub(crate) enum SettingsPatch {
    FontSize {
        kind: Option<String>,
        change: ZoomChange,
    },
    ExplorerMode(String),
    SuppressMouseHint(String),
    DisableMouseCapture(String),
    /// 테마를 이 id로 바꾼다.
    Theme(&'static str),
    /// 단축키 도움말의 자리와 크기.
    ModifierHint(egui::Rect),
}
impl SettingsPatch {
    pub(crate) fn apply(&self, settings: &mut crate::settings::Settings) {
        match self {
            Self::FontSize { kind, change } => {
                let appearance = &mut settings.appearance;
                let current = match kind {
                    Some(kind) => appearance.effective_font_for_kind(kind).font_size,
                    None => appearance.effective_terminal_font().font_size,
                };
                let size = match change {
                    ZoomChange::In => Some((current + 1.0).min(72.0)),
                    ZoomChange::Out => Some((current - 1.0).max(6.0)),
                    ZoomChange::Reset => None,
                };
                let font = match kind {
                    Some(kind) => appearance
                        .plugin_font_overrides
                        .entry(kind.clone())
                        .or_default(),
                    None => &mut appearance.terminal_font,
                };
                font.font_size = size;
            }
            Self::ExplorerMode(mode) => settings.general.explorer_view_mode = mode.clone(),
            Self::SuppressMouseHint(name) => {
                add_app_pattern(&mut settings.general.mouse_capture_banner_blacklist, name)
            }
            Self::DisableMouseCapture(name) => {
                add_app_pattern(&mut settings.general.mouse_capture_blacklist, name)
            }
            Self::Theme(id) => tasty_themes::apply_theme(&mut settings.appearance, id),
            Self::ModifierHint(rect) => {
                use tasty_type_geometry::length::LogicalPx;
                settings.modifier_hint.pos = Some((LogicalPx(rect.left()), LogicalPx(rect.top())));
                settings.modifier_hint.size =
                    Some((LogicalPx(rect.width()), LogicalPx(rect.height())));
            }
        }
    }
}

/// 매칭은 trim·ASCII 소문자화한 패턴으로 하고 빈 패턴을 건너뛴다(`tasty_settings` `matches_blacklist`).
/// 빈 이름은 아무 프로그램에도 맞지 않고, 같은 패턴을 다시 넣으면 결과는 같고 목록만 늘어난다.
/// 두 경우 모두 목록을 바꾸지 않는다.
fn add_app_pattern(list: &mut Vec<String>, name: &str) {
    let name = name.trim();
    let key = tasty_settings::general::mouse_capture_pattern(name);
    if key.is_empty()
        || list
            .iter()
            .any(|existing| tasty_settings::general::mouse_capture_pattern(existing) == key)
    {
        return;
    }
    list.push(name.to_string());
}

/// 프레임 단계와 무관한 일반 명령. 프레임 drain은 이것을 실행하지 않고 일반 dispatch에 넘긴다.
#[derive(Clone, Debug)]
pub(crate) enum EngineAction {
    #[cfg(feature = "gui")]
    PasteImage {
        target: SurfaceBinding,
        view: std::sync::Weak<()>,
        bracketed: bool,
        file_name: String,
        png_bytes: Vec<u8>,
        /// 연속 캡처 대기열의 붙여넣기. 원본 파일의 사본을 보내고 결과로 번호표를 끝낸다.
        /// 대기열 실행기만 만들고 일반 dispatch를 거치지 않는다.
        queue_ticket: Option<crate::app::screenshot::screenshot_queue::run::QueueTicket>,
    },
    #[cfg(feature = "gui")]
    ImageUpload {
        target: SurfaceBinding,
        request: crate::core::PendingImageUpload,
    },
    #[cfg(feature = "gui")]
    Explorer(super::requests_in::requests::explorer::BoundExplorerCommand),
    /// 탐색기 미리보기 패널의 토글·폭을 model 에 남겨 레이아웃 스냅샷에 싣는다.
    #[cfg(feature = "gui")]
    ExplorerPreview {
        target: SurfaceBinding,
        preview: tasty_model::ExplorerPreview,
    },
    /// 탐색기의 숨김 파일 표시 여부를 model 에 남겨 레이아웃 스냅샷에 싣는다.
    #[cfg(feature = "gui")]
    ExplorerHidden { target: SurfaceBinding, show: bool },
    #[cfg(feature = "gui")]
    ChildGraphTarget {
        target: SurfaceBinding,
        base: Option<u32>,
        full_tree: bool,
    },
    #[cfg(feature = "gui")]
    WorkflowSelection {
        target: SurfaceBinding,
        workflow_id: Option<String>,
        direction: tasty_model::WorkflowDirection,
    },
    RecordTyping {
        target: SurfaceBinding,
        at: std::time::Instant,
    },
    ExplorerCwd {
        target: SurfaceBinding,
        folder: std::path::PathBuf,
    },
    #[cfg(feature = "gui")]
    MirrorFavorite {
        target: SurfaceBinding,
        change: tasty_ipc::favorites::Change,
    },
    #[cfg(feature = "gui")]
    RemoveExplorerFavorite { path: std::path::PathBuf },
    #[cfg(feature = "gui")]
    AddExplorerFavorite {
        path: std::path::PathBuf,
        label: String,
    },
    #[cfg(feature = "gui")]
    TogglePortFavorite {
        address: std::net::IpAddr,
        port: u16,
        label: String,
    },
    #[cfg(feature = "gui")]
    RemovePortFavorite {
        address: std::net::IpAddr,
        port: u16,
    },
    /// 번호만 지정한 즐겨찾기를 더한다. 이미 있으면 그대로 둔다.
    #[cfg(feature = "gui")]
    AddPortNumberFavorite { port: u16 },
    #[cfg(feature = "gui")]
    RemovePortNumberFavorite { port: u16 },
    #[cfg(feature = "gui")]
    DetachSurface { surface: u32, grant: u64 },
    #[cfg(feature = "gui")]
    PreviewHeld {
        surface: u32,
        grant: u64,
        show: bool,
    },
    #[cfg(feature = "gui")]
    ShareStructure {
        workspace: u32,
        grant: u64,
        shared: bool,
    },
    DetachWorkspace {
        workspace: u32,
        holder: u32,
        grant: u64,
    },
    #[cfg(feature = "gui")]
    ListDirectory {
        request: crate::core::PendingListDirForward,
        projection: std::sync::Weak<()>,
        target: Option<SurfaceBinding>,
    },
}
impl EngineAction {
    pub(crate) fn apply(&self, engine: &mut EngineMut<'_>) {
        match self {
            #[cfg(feature = "gui")]
            Self::Explorer(request) => {
                super::files::explorer_action::apply_bound_explorer_command(engine, request);
            }
            #[cfg(feature = "gui")]
            Self::ExplorerPreview { .. } => self.apply_explorer_preview(engine),
            #[cfg(feature = "gui")]
            Self::ExplorerHidden { target, show } => {
                crate::app::files::explorer_hidden::apply(engine, target, *show)
            }
            #[cfg(feature = "gui")]
            Self::ChildGraphTarget {
                target,
                base,
                full_tree,
            } => {
                if target.current(&engine.as_ref())
                    && let Some(panel) =
                        engine
                            .surface_object_mut(target.surface_id())
                            .and_then(|s| {
                                s.as_any_mut()
                                    .downcast_mut::<tasty_model::ChildGraphSurface>()
                            })
                {
                    panel.base = *base;
                    panel.full_tree = Some(*full_tree);
                    engine.mark_layout_dirty();
                }
            }
            #[cfg(feature = "gui")]
            Self::WorkflowSelection { .. } => self.apply_workflow_selection(engine),
            #[cfg(feature = "gui")]
            Self::ImageUpload { target, request } => {
                if target.current(&engine.as_ref()) {
                    engine
                        .remote
                        .client
                        .pending_image_uploads
                        .push(request.clone());
                }
            }
            #[cfg(feature = "gui")]
            Self::PasteImage { .. } => {
                if let Some(end) = self.apply_paste_image(engine) {
                    tracing::warn!(?end, "queue paste applied outside its executor");
                }
            }
            #[cfg(feature = "gui")]
            Self::AddExplorerFavorite { path, label } => {
                engine
                    .runtime
                    .explorer_favorites
                    .change(|favorites| favorites.add(path.clone(), label.clone()));
            }
            #[cfg(feature = "gui")]
            Self::TogglePortFavorite {
                address,
                port,
                label,
            } => {
                // 사본이 아직 다른 윈도우의 변경을 받지 못했을 수 있으므로 원본 기준으로 뒤집는다.
                engine.runtime.port_favorites.change(|favorites| {
                    if favorites.contains(*address, *port) {
                        favorites.remove(*address, *port);
                    } else {
                        favorites.add(*address, *port, label.clone());
                    }
                });
            }
            #[cfg(feature = "gui")]
            Self::RemovePortFavorite { address, port } => {
                engine
                    .runtime
                    .port_favorites
                    .change(|favorites| favorites.remove(*address, *port));
            }
            #[cfg(feature = "gui")]
            Self::AddPortNumberFavorite { port } => {
                engine
                    .runtime
                    .port_favorites
                    .change(|favorites| favorites.add_port(*port));
            }
            #[cfg(feature = "gui")]
            Self::RemovePortNumberFavorite { port } => {
                engine
                    .runtime
                    .port_favorites
                    .change(|favorites| favorites.remove_port(*port));
            }
            #[cfg(feature = "gui")]
            Self::DetachSurface { surface, grant } => {
                if engine
                    .live
                    .occupancy
                    .occupancy_of(*surface)
                    .is_some_and(|lock| lock.granted_seq == *grant)
                {
                    engine.release_occupancy(*surface);
                }
            }
            #[cfg(feature = "gui")]
            Self::PreviewHeld {
                surface,
                grant,
                show,
            } => {
                engine
                    .live
                    .occupancy
                    .set_readonly_view(*surface, *grant, *show);
            }
            #[cfg(feature = "gui")]
            Self::ShareStructure {
                workspace,
                grant,
                shared,
            } => {
                if !engine
                    .live
                    .occupancy
                    .set_shared_structure(*workspace, *grant, *shared)
                {
                    tracing::debug!("workspace control request expired with its grant");
                }
            }
            Self::DetachWorkspace {
                workspace,
                holder,
                grant,
            } => {
                if engine
                    .live
                    .occupancy
                    .workspaces_snapshot()
                    .into_iter()
                    .any(|(id, lock)| {
                        id == *workspace && lock.holder == *holder && lock.granted_seq == *grant
                    })
                {
                    engine.force_detach_workspace(*workspace);
                }
            }
            Self::ExplorerCwd { .. } => self.apply_explorer_cwd(engine),
            #[cfg(feature = "gui")]
            Self::MirrorFavorite { target, change } => {
                if target.mirror_workspace().is_some() && target.current(&engine.as_ref()) {
                    engine
                        .remote
                        .client
                        .pending_favorites
                        .push((target.clone(), change.clone()));
                }
            }
            #[cfg(feature = "gui")]
            Self::RemoveExplorerFavorite { path } => {
                engine
                    .runtime
                    .explorer_favorites
                    .change(|favorites| favorites.remove(path));
            }
            Self::RecordTyping { target, at } if target.current(&engine.as_ref()) => {
                engine.live.last_key_input.insert(target.surface_id(), *at);
            }
            Self::RecordTyping { .. } => {}
            #[cfg(feature = "gui")]
            Self::ListDirectory {
                request,
                projection,
                target,
            } => {
                if engine.matches_mirror_projection(request.local_ws_id, projection)
                    && target
                        .as_ref()
                        .is_none_or(|target| target.current(&engine.as_ref()))
                {
                    engine
                        .remote
                        .client
                        .pending_list_dir_forward
                        .push(request.clone());
                }
            }
        }
    }

    /// 대기열 번호표가 있는 요청이 그 자리에서 끝나면 그 결과를 돌려준다. 저장 요청을 남겼거나
    /// 번호표가 없으면 `None`이다.
    #[cfg(feature = "gui")]
    pub(crate) fn apply_paste_image(
        &self,
        engine: &mut EngineMut<'_>,
    ) -> Option<crate::app::screenshot::screenshot_queue::run::TicketEnd> {
        use crate::app::screenshot::screenshot_queue::run::{
            PasteRejection, TicketEnd, TicketOutcome,
        };
        let Self::PasteImage {
            target,
            view,
            bracketed,
            file_name,
            png_bytes,
            queue_ticket,
        } = self
        else {
            unreachable!("variant-specific action dispatch")
        };
        let rejected = |reason| {
            queue_ticket.as_ref().map(|queued| TicketEnd {
                ticket: queued.ticket,
                outcome: TicketOutcome::Rejected(reason),
            })
        };
        if !target.current(&engine.as_ref()) {
            return rejected(PasteRejection::TargetRetired);
        }
        if let Some(workspace) = target.mirror_workspace() {
            if queue_ticket.is_some() {
                // 수락 회신을 받을 수 없어 실행기가 시작 때 거절한다. 그래도 왔으면 보내지 않는다.
                return rejected(PasteRejection::Unsupported);
            }
            engine
                .remote
                .client
                .pending_image_uploads
                .push(crate::core::PendingImageUpload {
                    origin_view: view.clone(),
                    mirror_ws_id: workspace,
                    surface_id: target.surface_id(),
                    bracketed: *bracketed,
                    file_name: file_name.clone(),
                    png_bytes: png_bytes.clone(),
                });
        } else {
            // 파일 저장은 App worker 가 하고, 완료 때 이 대상을 다시 확인해 경로를 입력한다.
            engine.remote.client.pending_image_saves.push(
                crate::app::files::image_jobs::paste::PendingImageSave {
                    target: target.clone(),
                    origin_view: view.clone(),
                    bracketed: *bracketed,
                    file_name: file_name.clone(),
                    png_bytes: png_bytes.clone(),
                    queue_ticket: queue_ticket.clone(),
                },
            );
        }
        None
    }
    #[cfg(feature = "gui")]
    fn apply_explorer_preview(&self, engine: &mut EngineMut<'_>) {
        let Self::ExplorerPreview { target, preview } = self else {
            unreachable!("variant-specific action dispatch")
        };
        if target.current(&engine.as_ref())
            && let Some(panel) =
                engine
                    .surface_object_mut(target.surface_id())
                    .and_then(|surface| {
                        surface
                            .as_any_mut()
                            .downcast_mut::<tasty_model::ExplorerPanel>()
                    })
            && panel.preview != *preview
        {
            panel.preview = *preview;
            engine.mark_layout_dirty();
        }
    }
    #[cfg(feature = "gui")]
    fn apply_workflow_selection(&self, engine: &mut EngineMut<'_>) {
        let Self::WorkflowSelection {
            target,
            workflow_id,
            direction,
        } = self
        else {
            unreachable!("variant-specific action dispatch")
        };
        if target.current(&engine.as_ref())
            && let Some(workflow) =
                engine
                    .surface_object_mut(target.surface_id())
                    .and_then(|surface| {
                        surface
                            .as_any_mut()
                            .downcast_mut::<tasty_model::WorkflowGraphSurface>()
                    })
        {
            workflow.workflow_id = workflow_id.clone();
            workflow.direction = *direction;
            engine.mark_layout_dirty();
        }
    }

    fn apply_explorer_cwd(&self, engine: &mut EngineMut<'_>) {
        let Self::ExplorerCwd { target, folder } = self else {
            unreachable!("variant-specific action dispatch")
        };
        if !target.current(&engine.as_ref()) {
            return;
        }
        if let Some(explorer) = engine
            .surface_object_mut(target.surface_id())
            .and_then(|surface| {
                surface
                    .as_any_mut()
                    .downcast_mut::<tasty_model::ExplorerPanel>()
            })
        {
            explorer.active_tab_mut().set_cwd(folder.clone());
            #[cfg(feature = "gui")]
            engine.publish_explorer_navigation(target.surface_id());
            engine.mark_layout_dirty();
        }
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::EngineAction;

    #[test]
    fn an_empty_app_name_is_not_added_to_either_blacklist() {
        use super::SettingsPatch;
        let mut settings = crate::settings::Settings::default();
        let banner_before = settings.general.mouse_capture_banner_blacklist.clone();
        let capture_before = settings.general.mouse_capture_blacklist.clone();
        SettingsPatch::SuppressMouseHint(String::new()).apply(&mut settings);
        SettingsPatch::SuppressMouseHint(" \t".into()).apply(&mut settings);
        SettingsPatch::DisableMouseCapture(String::new()).apply(&mut settings);
        SettingsPatch::DisableMouseCapture("  ".into()).apply(&mut settings);
        assert_eq!(
            settings.general.mouse_capture_banner_blacklist,
            banner_before
        );
        assert_eq!(settings.general.mouse_capture_blacklist, capture_before);
    }

    #[test]
    fn mouse_capture_deduplicates_literals_but_not_globs() {
        let mut list = vec!["OpenCode.EXE".to_owned(), "*".to_owned()];
        super::add_app_pattern(&mut list, "opencode");
        super::add_app_pattern(&mut list, "*.exe");
        assert_eq!(list, ["OpenCode.EXE", "*", "*.exe"]);
    }

    #[test]
    fn the_same_app_pattern_is_added_once_and_trimmed() {
        use super::SettingsPatch;
        let mut settings = crate::settings::Settings::default();
        settings.general.mouse_capture_banner_blacklist.clear();
        settings.general.mouse_capture_blacklist.clear();
        for name in ["vim", "vim", " vim ", "VIM"] {
            SettingsPatch::SuppressMouseHint(name.into()).apply(&mut settings);
            SettingsPatch::DisableMouseCapture(name.into()).apply(&mut settings);
        }
        assert_eq!(
            settings.general.mouse_capture_banner_blacklist,
            vec!["vim".to_string()]
        );
        assert_eq!(
            settings.general.mouse_capture_blacklist,
            vec!["vim".to_string()]
        );
    }

    /// 설정 화면에서 넣은 공백·대문자 항목도 같은 패턴으로 본다(매칭이 trim·소문자화하므로).
    #[test]
    fn a_stored_pattern_with_spaces_counts_as_the_same_name() {
        use super::SettingsPatch;
        let mut settings = crate::settings::Settings::default();
        settings.general.mouse_capture_blacklist = vec![" HTOP ".to_string()];
        SettingsPatch::DisableMouseCapture("htop".into()).apply(&mut settings);
        assert_eq!(
            settings.general.mouse_capture_blacklist,
            vec![" HTOP ".to_string()]
        );
    }

    fn engine_with(
        registries: &crate::runtime::engine::registries::RuntimeRegistries,
    ) -> crate::runtime::engine::engine_session::EngineSession {
        let memory: std::sync::Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> =
            std::sync::Arc::new(std::sync::Mutex::new(
                tasty_memory::MemoryStore::open_in_memory().expect("in-memory store"),
            ));
        crate::runtime::engine::engine_session::EngineSession::for_journal(
            crate::runtime::engine::engine_session::EngineSessionSpec {
                cols: 80,
                rows: 24,
                waker: std::sync::Arc::new(|| {}),
                shared_ids: None,
                layout_slot: None,
                memory: tasty_memory::writer::MemoryAccess::inline(memory),
                runner_registry: std::sync::Arc::new(tasty_task_runtime::RunnerRegistry::new()),
            },
            crate::settings::Settings::default(),
            registries.clone(),
        )
        .expect("engine")
    }

    fn favorites_writer(
        registries: &crate::runtime::engine::registries::RuntimeRegistries,
    ) -> crate::app::files::file_writer::FileWriterParts {
        let parts = crate::app::files::file_writer::start(
            std::sync::Arc::new(tasty_settings::FileSettingsStorage),
            tasty_utils::batch_writer::Limits::default(),
            std::sync::Arc::new(tasty_utils::batch_writer::SystemClock),
            std::sync::Arc::new(|| {}),
        )
        .unwrap();
        crate::app::files::file_consumers::attach(registries, parts.writer.handle());
        parts
    }

    fn wait_favorites(registries: &crate::runtime::engine::registries::RuntimeRegistries) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // poll 은 끝난 저장 영수증만 거두므로 기한 뒤 관측에서도 거둔 뒤 읽는다.
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |_| {
                assert!(registries.explorer_favorites.poll().is_empty());
                assert!(registries.port_favorites.poll().is_empty());
                [
                    registries.explorer_favorites.save_status(),
                    registries.port_favorites.save_status(),
                ]
                .into_iter()
                .all(|(visible, committed, pending)| visible == committed && pending == 0)
            }),
            "favorites not saved"
        );
    }

    fn stop_favorites_writer(writer: &mut crate::app::files::file_writer::FileWriterParts) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // writer 의 poll_shutdown 은 끝난 worker 를 join 할 뿐 새 작업을 만들지 않는다.
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || writer.writer.poll_shutdown() == 0),
            "favorites writer not drained"
        );
    }

    /// 윈도우마다 engine 이 있어도 즐겨찾기 추가가 서로를 지우지 않고, 다른 윈도우의 사본도 맞춰진다.
    #[test]
    fn favorites_added_in_two_windows_both_survive_a_restart() {
        let _home = crate::test_support::IsolatedHome::new();
        // Engine test owners push nested thread-local homes; retain the registry's actual file.
        let explorer_path =
            crate::core::explorer_favorites::ExplorerFavorites::config_path().unwrap();
        let registries = crate::runtime::engine::registries::RuntimeRegistries::new(None);
        let mut writer = favorites_writer(&registries);
        let mut first = engine_with(&registries);
        let mut second = engine_with(&registries);
        let add = |session: &mut crate::runtime::engine::engine_session::EngineSession,
                   name: &str| {
            EngineAction::AddExplorerFavorite {
                path: crate::test_support::abs_path(name),
                label: String::new(),
            }
            .apply(&mut session.borrow_mut());
        };
        add(&mut first, "w/alpha");
        add(&mut second, "w/beta");
        let labels = |favorites: &crate::core::explorer_favorites::ExplorerFavorites| {
            favorites
                .items
                .iter()
                .map(|f| f.label.clone())
                .collect::<Vec<_>>()
        };

        // 재시작: 새 프로세스 원본은 파일에서 읽는다.
        wait_favorites(&registries);
        let restarted = crate::core::shared_list::SharedList::<
            crate::core::explorer_favorites::ExplorerFavorites,
        >::load_at(explorer_path.clone());
        assert_eq!(labels(&restarted.copy().1), ["alpha", "beta"]);

        // 첫 윈도우의 사본은 다음 그리기 전에 다른 윈도우의 추가를 받는다.
        assert_eq!(labels(&first.runtime.explorer_favorites), ["alpha"]);
        assert!(first.runtime.sync_shared_lists());
        assert_eq!(labels(&first.runtime.explorer_favorites), ["alpha", "beta"]);
        assert!(!first.runtime.sync_shared_lists(), "already current");

        EngineAction::RemoveExplorerFavorite {
            path: crate::test_support::abs_path("w/alpha"),
        }
        .apply(&mut second.borrow_mut());
        wait_favorites(&registries);
        assert_eq!(
            labels(
                &crate::core::shared_list::SharedList::<
                    crate::core::explorer_favorites::ExplorerFavorites,
                >::load_at(explorer_path)
                .copy()
                .1
            ),
            ["beta"]
        );
        stop_favorites_writer(&mut writer);
    }

    /// 포트 즐겨찾기도 윈도우마다 다른 항목을 바꿔도 서로 지우지 않는다. 다른 윈도우의 변경을 아직 받지 못한
    /// 사본에서 같은 항목을 누르면 원본 기준으로 해제된다.
    #[test]
    fn port_favorites_toggled_in_two_windows_both_survive_a_restart() {
        let _home = crate::test_support::IsolatedHome::new();
        // Engine test owners push nested thread-local homes; retain the registry's actual file.
        let port_path = crate::core::port_favorites::PortFavorites::config_path().unwrap();
        let registries = crate::runtime::engine::registries::RuntimeRegistries::new(None);
        let mut writer = favorites_writer(&registries);
        let mut first = engine_with(&registries);
        let mut second = engine_with(&registries);
        let localhost: std::net::IpAddr = "127.0.0.1".parse().expect("address");
        let toggle = |session: &mut crate::runtime::engine::engine_session::EngineSession,
                      port: u16| {
            EngineAction::TogglePortFavorite {
                address: localhost,
                port,
                label: format!("p{port}"),
            }
            .apply(&mut session.borrow_mut());
        };
        let ports = |favorites: &crate::core::port_favorites::PortFavorites| {
            favorites.items.iter().map(|f| f.port).collect::<Vec<_>>()
        };
        toggle(&mut first, 47811);
        toggle(&mut second, 47812);
        wait_favorites(&registries);
        let restarted = crate::core::shared_list::SharedList::<
            crate::core::port_favorites::PortFavorites,
        >::load_at(port_path.clone());
        assert_eq!(ports(&restarted.copy().1), [47811, 47812]);

        assert_eq!(ports(&first.runtime.port_favorites), [47811]);
        toggle(&mut first, 47812);
        wait_favorites(&registries);
        assert_eq!(
            ports(&crate::core::shared_list::SharedList::<crate::core::port_favorites::PortFavorites>::load_at(port_path).copy().1),
            [47811]
        );
        assert_eq!(ports(&first.runtime.port_favorites), [47811]);
        assert!(second.runtime.sync_shared_lists());
        assert_eq!(ports(&second.runtime.port_favorites), [47811]);
        stop_favorites_writer(&mut writer);
    }

    /// 번호만 지정한 포트 즐겨찾기는 다른 윈도우의 추가를 아직 받지 못한 사본에서 다시 더해도 하나로 남고,
    /// 지워도 번호가 같은 주소 지정 항목은 남는다.
    #[test]
    fn port_favorites_added_by_number_stay_single_across_windows() {
        use crate::core::port_favorites::{PortFavorite, PortFavorites};
        let _home = crate::test_support::IsolatedHome::new();
        // Engine test owners push nested thread-local homes; retain the registry's actual file.
        let port_path = PortFavorites::config_path().unwrap();
        let registries = crate::runtime::engine::registries::RuntimeRegistries::new(None);
        let mut writer = favorites_writer(&registries);
        let mut first = engine_with(&registries);
        let mut second = engine_with(&registries);
        let saved = || {
            wait_favorites(&registries);
            crate::core::shared_list::SharedList::<PortFavorites>::load_at(port_path.clone())
                .copy()
                .1
                .items
        };
        let by_number = PortFavorite {
            label: String::new(),
            addr: None,
            port: 47811,
        };
        let by_address = PortFavorite {
            label: "web".into(),
            addr: Some("127.0.0.1".parse().expect("address")),
            port: 47811,
        };

        let add = EngineAction::AddPortNumberFavorite { port: 47811 };
        add.apply(&mut first.borrow_mut());
        assert!(second.runtime.port_favorites.items.is_empty(), "stale copy");
        add.apply(&mut second.borrow_mut());
        assert_eq!(saved(), std::slice::from_ref(&by_number));

        EngineAction::TogglePortFavorite {
            address: by_address.addr.expect("address"),
            port: by_address.port,
            label: by_address.label.clone(),
        }
        .apply(&mut second.borrow_mut());
        assert_eq!(saved(), [by_number, by_address.clone()]);

        EngineAction::RemovePortNumberFavorite { port: 47811 }.apply(&mut second.borrow_mut());
        assert_eq!(saved(), std::slice::from_ref(&by_address));
        assert!(first.runtime.sync_shared_lists());
        assert_eq!(first.runtime.port_favorites.items, [by_address]);
        // 두 윈도우에서 같은 행을 지워도 먼저 지운 주소가 되살아나지 않는다.
        let remove = EngineAction::RemovePortFavorite {
            address: "127.0.0.1".parse().unwrap(),
            port: 47811,
        };
        remove.apply(&mut second.borrow_mut());
        remove.apply(&mut first.borrow_mut());
        assert!(saved().is_empty());
        stop_favorites_writer(&mut writer);
    }
}
