//! HTML notices share the surface queue with plugin cards. Only the current
//! snapshot can perform an action. The queue stores no document or transfer handles.
use super::*;

pub(crate) const SIZE: BannerId = "html-size";
pub(crate) const REMOTE: BannerId = "html-remote";
pub(crate) const SCRIPT: BannerId = "html-script";

const NOTICE: BannerDecl = BannerDecl {
    scope_kind: BannerScopeKind::Surface,
    ttl_seconds: None,
    size_hint: None,
};

#[derive(Default, Clone, Copy)]
pub(crate) struct WebNotices {
    pub size: bool,
    pub remote: bool,
    pub script: bool,
}

impl BannerManager {
    /// Reconcile one surface only. Leave unchanged instance IDs and the position of
    /// other producers intact. A full queue is retried on the next frame.
    pub(crate) fn sync_web_notices(&mut self, sid: u32, desired: WebNotices) {
        let scope = BannerScope::Surface(sid);
        let notices = [
            (SIZE, desired.size),
            (REMOTE, desired.remote),
            (SCRIPT, desired.script),
        ];
        for (id, visible) in notices {
            if !visible
                && let Some(instance) = self.scopes.get(&scope).and_then(|lane| {
                    lane.shown
                        .iter()
                        .chain(lane.queue.iter())
                        .find(|entry| entry.id == id && entry.plugin().is_none())
                        .map(|entry| entry.instance_id)
                })
            {
                self.remove(&scope, instance, BannerCloseReason::HostShutdown);
            }
        }
        for (id, visible) in notices {
            if visible {
                self.push_from(
                    BannerOrigin::User,
                    BannerState::from_decl(id, scope.clone(), NOTICE),
                );
            }
        }
    }
}

use crate::adapters::ui::surface::html_script_banner::{self, Notice};
use crate::runtime::{
    surfaces::html_receive::{ReceiveAction, ReceiveSnapshot},
    surfaces::html_script::{HtmlAction, HtmlSnapshot},
};

pub(crate) struct WebFrame {
    pub top: f32,
    pub script: Option<HtmlSnapshot>,
    pub receive: Option<ReceiveSnapshot>,
}
#[derive(Default, Clone)]
pub(crate) struct WebActions {
    pub script: Vec<HtmlAction>,
    pub receive: Vec<ReceiveAction>,
}
impl WebFrame {
    pub(super) fn draw(
        &self,
        id: BannerId,
        ui: &mut egui::Ui,
        theme: &Theme,
        narrow: bool,
        hovered: bool,
        actions: &mut WebActions,
    ) -> Option<egui::Rect> {
        let notice = match id {
            SIZE => {
                return crate::adapters::ui::surface::html_receive::size_banner(
                    ui,
                    theme,
                    self.receive.as_ref()?,
                    narrow,
                    &mut actions.receive,
                );
            }
            REMOTE => Notice::Remote,
            SCRIPT => Notice::Script,
            _ => return None,
        };
        html_script_banner::draw_one(
            ui,
            theme,
            self.script.as_ref()?,
            &mut actions.script,
            narrow,
            notice,
            hovered,
        )
    }
}
impl BannerManager {
    pub(crate) fn web_queued(&self, sid: u32, id: BannerId) -> bool {
        self.queued_banners(&BannerScope::Surface(sid))
            .any(|b| b.plugin().is_none() && b.id == id)
    }
    pub(crate) fn set_web_frame(&mut self, sid: u32, frame: WebFrame) {
        use tasty_html_script::BannerPhase;
        let html = frame.script.as_ref().filter(|s| !s.load_failed);
        let notices = WebNotices {
            size: frame
                .receive
                .as_ref()
                .is_some_and(|s| s.paused || s.size_notice.is_some()),
            remote: html.is_some_and(|s| s.remote_phase != BannerPhase::Hidden),
            script: html.is_some_and(|s| s.phase != BannerPhase::Hidden),
        };
        self.sync_web_notices(sid, notices);
        self.web_frames.insert(sid, frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_frames_keep_ids_and_hidden_notices_leave_only_their_own_queue() {
        let mut manager = BannerManager::new();
        let scope = BannerScope::Surface(1);
        let all = WebNotices {
            size: true,
            remote: true,
            script: true,
        };
        manager.push(BannerState::persistent("earlier", scope.clone()));
        manager.sync_web_notices(1, all);
        let queued = |m: &BannerManager| {
            m.queued_banners(&scope)
                .map(|b| (b.id, b.instance_id))
                .collect::<Vec<_>>()
        };
        let initial = queued(&manager);
        assert_eq!(
            initial.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [SIZE, REMOTE, SCRIPT]
        );
        manager.sync_web_notices(2, all);
        manager.sync_web_notices(1, all);
        assert_eq!(queued(&manager), initial);
        manager.sync_web_notices(
            1,
            WebNotices {
                remote: false,
                ..all
            },
        );
        assert_eq!(queued(&manager), [initial[0], initial[2]]);
        manager.close_shown(&scope);
        assert_eq!(manager.close_shown(&scope).unwrap().id, SIZE);
        assert_eq!(manager.close_shown(&scope).unwrap().id, SCRIPT);
        assert_eq!(manager.total_queued(), 2);
        assert_eq!(
            manager.shown_banners().next().unwrap().scope,
            BannerScope::Surface(2)
        );
    }
}
