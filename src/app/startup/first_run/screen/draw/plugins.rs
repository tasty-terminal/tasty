//! 6단계의 그리기: 공식 플러그인 목록, 고정 띠, 버튼 줄. 흐름은 [`super::super::plugins`]가 맡는다.

use std::collections::BTreeMap;

use egui::Ui;
use tasty_i18n::{t, t_fmt, t_fmt2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    PluginStatus, SetupGetAll, SetupPinned, SetupPluginMark, SetupPluginRow, SetupPluginsAction,
    SetupPluginsAll, SetupPluginsContent, SetupPluginsView, StatusTone, VersionWarningView,
    setup_plugins,
};

use super::super::super::bundle::Label;
use super::super::plugins::{HubList, Run, Source, left_out_reason};
use super::super::{PluginJob, Screen};

/// 6단계의 버튼 줄과 그 위의 고정 띠.
#[derive(Default)]
pub(super) struct Footer {
    /// 주 버튼. 없으면 다음 단계로 가는 버튼이다.
    pub(super) primary: Option<&'static str>,
    /// 주 버튼이 OS 인증으로 이어진다.
    pub(super) locks: bool,
    pub(super) skip: bool,
    pub(super) retry: bool,
    pub(super) pinned: Option<Pinned>,
}

pub(super) enum Pinned {
    Progress(String),
    Waiting,
    Installing,
    Line(StatusTone, String),
    /// 다른 Tasty 버전용인 것이 있다. 이름을 모두 적는다.
    Warning {
        body: String,
        /// 경고가 막 열렸다. 취소 버튼이 포커스를 받는다.
        focus_cancel: bool,
    },
}

impl Pinned {
    pub(super) fn view(&self) -> SetupPinned<'_> {
        SetupPinned::Status(match self {
            Self::Progress(text) => PluginStatus::Progress(text),
            Self::Waiting => PluginStatus::Waiting {
                text: t("plugin_auth.waiting"),
                note: t("plugin_auth.waiting_note"),
            },
            Self::Installing => PluginStatus::Working(t("plugin_auth.installing")),
            Self::Line(tone, text) => PluginStatus::Line { tone: *tone, text },
            Self::Warning { body, focus_cancel } => {
                return SetupPinned::Warning(VersionWarningView {
                    title: t("hub.plugins.version_warn_title"),
                    body,
                    cancel: t("button.cancel"),
                    go: t("hub.plugins.install_anyway"),
                    plain: true,
                    focus_cancel: *focus_cancel,
                });
            }
        })
    }
}

/// 행 하나가 빌려 쓰는 문구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct Row {
    pub(in super::super) id: String,
    pub(in super::super) name: String,
    pub(in super::super) id_only: bool,
    pub(in super::super) version: String,
    pub(in super::super) tag: Option<&'static str>,
    pub(in super::super) detail: String,
    pub(in super::super) warning: Option<String>,
    pub(in super::super) mark: SetupPluginMark,
}

impl Screen {
    /// 버전 경고를 묻는 중이다.
    pub(in super::super) fn warns(&self) -> bool {
        matches!(self.official.run, Run::Warning { .. })
    }

    /// 그릴 때마다 한 번 부른다. 막 열린 경고의 포커스는 처음 부를 때만 나간다.
    pub(super) fn plugins_footer(&mut self) -> Footer {
        let mut footer = Footer {
            pinned: self.plugins_pinned(),
            ..Footer::default()
        };
        if let Run::Warning { focus } = &mut self.official.run {
            *focus = false;
        }
        if self.bundle.is_none() && self.loading.is_none() {
            // 동봉 플러그인을 읽지 못했다. 다시 읽거나 두고 지나간다.
            footer.primary = self.error.is_some().then(|| t("setup.try_again"));
            footer.skip = true;
            return footer;
        }
        let listed = !self.official.items().is_empty();
        let installing = self
            .loading
            .as_ref()
            .is_some_and(|(job, _)| *job != PluginJob::Scan);
        let working = !matches!(self.official.run, Run::Rest | Run::Ended) || installing;
        if self.next_installs() || (listed && working) {
            footer.primary = Some(t(if self.refusal().is_some() {
                "setup.try_again"
            } else {
                "setup.plugins_install"
            }));
            footer.locks = true;
            footer.skip = true;
        }
        footer.retry =
            matches!(self.official.run, Run::Ended) && !self.official.left_out.is_empty();
        footer
    }

    /// 버전 경고가 보이면 이번 프레임에 취소 버튼이 포커스를 받는지.
    #[cfg(test)]
    pub(in super::super) fn warning_focus_for_test(&mut self) -> Option<bool> {
        match self.plugins_footer().pinned {
            Some(Pinned::Warning { focus_cancel, .. }) => Some(focus_cancel),
            _ => None,
        }
    }

    fn plugins_pinned(&self) -> Option<Pinned> {
        match &self.loading {
            Some((PluginJob::Authorize, _)) => return Some(Pinned::Waiting),
            Some((PluginJob::Install, _)) => return Some(Pinned::Installing),
            Some((PluginJob::Scan, _)) | None => {}
        }
        let left_out = self.official.left_out.len();
        match &self.official.run {
            Run::Fetching(fetch) => Some(Pinned::Progress(t_fmt2(
                "setup.plugins_downloading",
                &(fetch.done + 1).min(fetch.ids.len()).to_string(),
                &fetch.ids.len().to_string(),
            ))),
            Run::Warning { focus } => {
                let names: Vec<_> = self
                    .official
                    .received
                    .iter()
                    .filter(|(_, item)| item.package.other_tasty().is_some())
                    .map(|(id, _)| self.plugin_name(id))
                    .collect();
                Some(Pinned::Warning {
                    body: t_fmt("setup.plugins_version_warn", &names.join(", ")),
                    focus_cancel: *focus,
                })
            }
            Run::Ended if left_out > 0 => {
                let installed = self.bundle.as_ref().map_or(0, |b| b.step.installed().len());
                Some(if installed == 0 {
                    let line = t("plugin_auth.nothing_installed").to_owned();
                    Pinned::Line(StatusTone::Danger, line)
                } else {
                    let line = t_fmt2(
                        "setup.plugins_partial",
                        &installed.to_string(),
                        &left_out.to_string(),
                    );
                    Pinned::Line(StatusTone::Warning, line)
                })
            }
            Run::Ended | Run::Rest => None,
        }
    }

    pub(super) fn plugins(&self, ui: &mut Ui, th: &Theme, action: &mut Option<SetupPluginsAction>) {
        let rows = self.plugin_rows();
        let views: Vec<_> = rows
            .iter()
            .map(|row| SetupPluginRow {
                id: &row.id,
                name: &row.name,
                id_only: row.id_only,
                version: &row.version,
                tag: row.tag,
                detail: &row.detail,
                warning: row.warning.as_deref(),
                mark: row.mark,
            })
            .collect();
        let pending = self.bundled_pending();
        let selected = self.official.selected.len();
        let count = t_fmt("setup.plugins_selected", &(pending + selected).to_string());
        let resting = matches!(self.official.run, Run::Rest) && !self.plugins_locked();
        let scanning = matches!(self.loading, Some((PluginJob::Scan, _)));
        let later = t("setup.install_later");
        let content = match &self.official.list {
            HubList::Closed => SetupPluginsContent::Closed {
                intro: t("setup.plugins_intro"),
                show: t("setup.plugins_show"),
                get_all: self.can_get_all().then(|| SetupGetAll {
                    label: t("setup.plugins_get_all"),
                    note: t("setup.plugins_get_all_note"),
                }),
            },
            HubList::NothingToGet => SetupPluginsContent::NothingToGet {
                title: t("setup.plugins_release_nothing"),
                show: t("setup.plugins_show"),
            },
            HubList::Loading(_) => SetupPluginsContent::Loading {
                title: t("hub.plugins.loading"),
            },
            HubList::Ready(_) if scanning => SetupPluginsContent::Loading {
                title: t("hub.plugins.loading"),
            },
            HubList::Failed(error) => SetupPluginsContent::Unreachable {
                title: t("hub.plugins.load_failed"),
                reason: self.official.source.reason(*error),
                try_again: t("setup.try_again"),
                later,
            },
            HubList::Ready(items) if items.is_empty() => SetupPluginsContent::Empty {
                title: t("hub.plugins.empty_title"),
                later,
            },
            HubList::Ready(_) => {
                let choices = self.choosable().count();
                SetupPluginsContent::List {
                    all: (resting && choices > 0).then(|| SetupPluginsAll {
                        label: t("setup.plugins_all_official"),
                        count: &count,
                        checked: selected == choices,
                        mixed: selected > 0 && selected < choices,
                    }),
                    rows: &views,
                }
            }
        };
        let refused = self.refusal().filter(|_| resting).map(|refusal| {
            let (tone, line) = refusal.line();
            (
                tone,
                format!("{line} {}", t("plugin_auth.nothing_installed")),
            )
        });
        let done = matches!(self.official.run, Run::Ended) && self.official.left_out.is_empty();
        let result = match &refused {
            Some((tone, text)) => Some(PluginStatus::Line { tone: *tone, text }),
            None => done.then(|| PluginStatus::Line {
                tone: StatusTone::Success,
                text: t("setup.plugins_installed_note"),
            }),
        };
        let asks = resting && refused.is_none() && pending + selected > 0;
        let view = SetupPluginsView {
            content,
            needs_confirm: asks.then(|| t("plugin_auth.needs_confirm")),
            result,
        };
        *action = setup_plugins(ui, th, &view);
    }

    /// 목록에서 누른 것을 반영한다.
    pub(in super::super) fn plugins_pressed(
        &mut self,
        action: SetupPluginsAction,
        ctx: &egui::Context,
    ) {
        if self.plugins_locked() {
            return;
        }
        match action {
            SetupPluginsAction::Show => {
                self.load_plugins(Source::Hub, crate::view::hub_themes::wake(ctx))
            }
            SetupPluginsAction::GetAll => {
                self.load_plugins(Source::Release, crate::view::hub_themes::wake(ctx))
            }
            SetupPluginsAction::Retry => {
                self.load_plugins(self.official.source, crate::view::hub_themes::wake(ctx))
            }
            SetupPluginsAction::All(true) => {
                self.official.selected = self.choosable().map(str::to_owned).collect();
            }
            SetupPluginsAction::All(false) => self.official.selected.clear(),
            SetupPluginsAction::Select(id, true) => {
                self.official.selected.insert(id);
            }
            SetupPluginsAction::Select(id, false) => {
                self.official.selected.remove(&id);
            }
        }
        ctx.request_repaint();
    }

    /// 동봉 후보의 id와 버전. 설치하는 동안에도 같다.
    fn candidates(&self) -> Option<&BTreeMap<String, String>> {
        let bundle = self.bundle.as_ref().map(|it| it.step.candidates());
        bundle.or_else(|| Some(&self.official.moved.as_ref()?.candidates))
    }

    /// 동봉 후보의 이름과 설명. 설치하는 동안에도 같다.
    pub(in super::super) fn labels(&self) -> Option<&BTreeMap<String, Label>> {
        let bundle = self.bundle.as_ref().map(|it| &it.labels);
        bundle.or_else(|| Some(&self.official.moved.as_ref()?.labels))
    }

    fn is_received(&self, id: &str) -> bool {
        let moved = self.official.moved.as_ref();
        self.official.received.contains_key(id)
            || moved.is_some_and(|it| it.received.contains_key(id))
    }

    /// 받은 것이 다른 Tasty 버전용이면 그 버전과 실행 중인 버전.
    fn other_tasty(&self, id: &str) -> Option<(String, String)> {
        match self.official.received.get(id) {
            Some(item) => item.package.other_tasty(),
            None => {
                let moved = self.official.moved.as_ref()?.received.get(id)?;
                moved.other_tasty.clone()
            }
        }
    }

    fn is_installed(&self, id: &str) -> bool {
        let moved = self.official.moved.as_ref();
        self.before().is_some_and(|it| it.contains_key(id))
            || moved.is_some_and(|it| it.installed.contains(id))
            || self
                .bundle
                .as_ref()
                .is_some_and(|bundle| bundle.step.installed().iter().any(|it| it == id))
    }

    /// 마법사 전에 설치돼 있던 플러그인의 id와 버전. 설치하는 동안에도 같다.
    fn before(&self) -> Option<&BTreeMap<String, Option<String>>> {
        let bundle = self.bundle.as_ref().map(|it| &it.before);
        bundle.or_else(|| Some(&self.official.moved.as_ref()?.before))
    }

    /// 행에 보일 버전. 설치되는(된) 것의 버전이고, 아직 받지 않았으면 hub의 최신인 `latest`다. 설치본의 버전을 읽지
    /// 못했으면 비었다.
    fn row_version(&self, id: &str, latest: &str) -> String {
        if let Some(bundled) = self.candidates().and_then(|it| it.get(id)) {
            return bundled.clone();
        }
        if let Some(version) = self.before().and_then(|it| it.get(id)) {
            return version.clone().unwrap_or_default();
        }
        let official = &self.official;
        let received = || Some(official.received.get(id)?.package.version());
        let moved = || Some(official.moved.as_ref()?.received.get(id)?.version.as_str());
        let installed = official.installed.get(id).map(String::as_str);
        installed
            .or_else(received)
            .or_else(moved)
            .unwrap_or(latest)
            .to_owned()
    }

    fn is_bundled(&self, id: &str) -> bool {
        self.candidates().is_some_and(|it| it.contains_key(id))
    }

    /// 사용자가 고를 수 있는 플러그인의 id.
    fn choosable(&self) -> impl Iterator<Item = &str> {
        self.official
            .items()
            .iter()
            .map(|item| item.plugin_id.as_str())
            .filter(|id| !self.is_installed(id) && !self.is_bundled(id))
    }

    pub(in super::super) fn plugin_rows(&self) -> Vec<Row> {
        let items = self.official.items();
        let mut rows: Vec<_> = items
            .iter()
            .map(|item| {
                let id = item.plugin_id.as_str();
                let mark = self.mark(id);
                let left_out = (mark == SetupPluginMark::LeftOut)
                    .then(|| self.official.left_out.get(id))
                    .flatten();
                let installed = self.is_installed(id);
                Row {
                    id: id.to_owned(),
                    name: item.name.clone(),
                    id_only: item.id_only,
                    version: self.row_version(id, &item.version),
                    tag: if item.id_only {
                        None
                    } else if installed {
                        Some(t("setup.plugin_installed"))
                    } else if left_out.is_none() && item.certified {
                        Some(t("setup.plugin_certified"))
                    } else {
                        None
                    },
                    detail: match left_out {
                        Some(error) => left_out_reason(self.official.source, *error),
                        None if item.id_only => String::new(),
                        None => item.summary.clone(),
                    },
                    warning: self.other_tasty(id).filter(|_| !item.id_only).map(
                        |(target, current)| {
                            t_fmt2("hub.plugins.version_warn_body", &target, &current)
                        },
                    ),
                    mark,
                }
            })
            .collect();
        // Tasty Hub의 목록에 없는 동봉 플러그인도 설치하므로 함께 보인다.
        if let Some(candidates) = self.candidates() {
            let unlisted = candidates
                .iter()
                .filter(|(id, _)| items.iter().all(|item| item.plugin_id != **id));
            rows.extend(unlisted.map(|(id, version)| {
                Row {
                    id: id.clone(),
                    name: self.plugin_name(id),
                    id_only: false,
                    version: version.clone(),
                    tag: self.is_installed(id).then(|| t("setup.plugin_installed")),
                    detail: self
                        .labels()
                        .and_then(|labels| labels.get(id))
                        .map(|label| label.summary.clone())
                        .unwrap_or_default(),
                    warning: None,
                    mark: self.mark(id),
                }
            }));
        }
        rows
    }

    fn mark(&self, id: &str) -> SetupPluginMark {
        if self.is_installed(id) {
            return SetupPluginMark::Done;
        }
        if self.is_bundled(id) {
            return SetupPluginMark::Fixed;
        }
        let official = &self.official;
        let resting = matches!(official.run, Run::Rest) && !self.plugins_locked();
        // 인증이 거절된 뒤에도 받지 못한 이유는 다시 시도할 때까지 남긴다.
        if official.left_out.contains_key(id) && (!resting || self.refusal().is_some()) {
            return SetupPluginMark::LeftOut;
        }
        if resting {
            let checked = official.selected.contains(id);
            return SetupPluginMark::Choice {
                checked,
                enabled: true,
            };
        }
        if let Run::Fetching(fetch) = &official.run
            && fetch.ids.get(fetch.done).is_some_and(|it| it == id)
        {
            return SetupPluginMark::Running;
        }
        if self.is_received(id) && !self.warns() {
            return SetupPluginMark::Done;
        }
        if matches!(official.run, Run::Ended) {
            return SetupPluginMark::None;
        }
        SetupPluginMark::Choice {
            checked: official.selected.contains(id),
            enabled: false,
        }
    }
}
