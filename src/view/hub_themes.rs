//! Tasty Hub의 테마를 찾고 받는 영역의 상태. 설정 창의 Theme 섹션과 첫 실행 마법사가 함께 쓴다.
//!
//! 네트워크와 파일 작업은 작업 스레드에서 하고 결과는 그리기 전에 거둔다. 사용자가 찾기를 누르기
//! 전에는 접속하지 않는다. 목록 읽기와 설치·제거는 서로 기다리지 않으며 설치·제거는 한 번에 하나다.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use tasty_hub::{Client, HubAddress, HubError, InstalledTheme, InstalledThemes, ThemePage};
use tasty_i18n::{t, t_fmt};
use tasty_settings::AppearanceSettings;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubThemeFailure, HubThemeRow, HubThemesAction, HubThemesContent, HubThemesLabels,
    HubThemesView, hub_themes, hub_themes_rule, vspace,
};

type Installed = BTreeMap<String, InstalledTheme>;
type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

/// 목록이 지금 보이는 것.
enum Listing {
    /// 아직 찾지 않았다.
    Closed,
    Loading,
    Ready(ThemePage),
    Failed(HubError),
}

/// 설치나 제거가 끝나 설정 쪽에서 할 일.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Finished {
    /// 이 테마 id의 파일을 새로 두었거나 바꿨다.
    Installed(String),
    Removed,
    /// 실패했다. 파일은 이미 바뀌었을 수 있다.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Install,
    Remove,
}

type ListResult = Result<(ThemePage, Installed), HubError>;
type ChangeResult = (Installed, Result<Finished, HubError>);

/// 진행 중인 제거. 제거하는 동안 그 테마를 고를 수 있어, 파일이 없어지면 되돌릴 선택을 함께 둔다.
struct Removal {
    theme_id: String,
    /// 제거를 시작할 때의 외관 설정.
    before: AppearanceSettings,
}

pub(crate) struct HubThemes {
    client: Client,
    store: InstalledThemes,
    dir: PathBuf,
    /// 검색 칸의 글자. 찾기를 누를 때 `searched`로 옮긴다.
    query: String,
    searched: String,
    page: u32,
    /// 마지막으로 읽은 쪽 수. 다른 쪽을 읽는 동안에도 쪽 이동이 자리를 지키게 남긴다.
    pages: u32,
    listing: Listing,
    installed: Installed,
    /// 화면을 열 때 쓰던 테마. 취소하면 이 테마로 돌아가므로 제거하지 않는다.
    opened_with: String,
    loading: Option<Receiver<ListResult>>,
    /// 진행 중인 설치·제거의 항목.
    changing: Option<(String, Change, Receiver<ChangeResult>)>,
    /// 마지막으로 시작한 작업이 제거일 때만 있다. 끝난 뒤 [`Self::selection_before_removal`]이 한 번 가져가고, 다음
    /// 작업을 시작하면 버린다.
    removal: Option<Removal>,
    /// 마지막으로 실패한 설치·제거. 다음 시도나 새 목록이 지운다.
    failed: Option<(String, Change, HubError)>,
}

impl HubThemes {
    /// 테마 폴더를 정할 수 없으면 `None`이고 화면에 영역을 두지 않는다.
    pub(crate) fn new(current_theme: &str) -> Option<Self> {
        let address = HubAddress::official();
        match tasty_themes::themes_dir() {
            Ok(dir) => Some(Self::with_dir(address, dir, current_theme.to_owned())),
            Err(error) => {
                tracing::warn!("no theme folder for hub themes: {error}");
                None
            }
        }
    }

    fn with_dir(address: HubAddress, dir: PathBuf, opened_with: String) -> Self {
        Self {
            store: InstalledThemes::new(dir.clone(), &address),
            dir,
            client: Client::new(address, env!("CARGO_PKG_VERSION")),
            query: String::new(),
            searched: String::new(),
            page: 1,
            pages: 1,
            listing: Listing::Closed,
            installed: Installed::new(),
            opened_with,
            loading: None,
            changing: None,
            removal: None,
            failed: None,
        }
    }

    /// 영역을 그리고 누른 것을 시작한다. `selected`는 지금 고른 테마가 든 외관 설정이다.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        heading: egui::RichText,
        selected: &AppearanceSettings,
    ) {
        if let Some(action) = self.draw(ui, theme, heading, &selected.theme) {
            let ctx = ui.ctx().clone();
            match action {
                HubThemesAction::Find | HubThemesAction::Search => self.search(&ctx),
                HubThemesAction::Page(page) => self.load(page, &ctx),
                HubThemesAction::Retry => self.load(self.page, &ctx),
                HubThemesAction::Install(item) => {
                    self.change(&item, Change::Install, selected, &ctx);
                }
                HubThemesAction::Remove(item) => {
                    self.change(&item, Change::Remove, selected, &ctx);
                }
            }
            ctx.request_repaint();
        }
    }

    /// 설정 창의 Theme 화면 아래에 구분선과 함께 그린다.
    pub(crate) fn show_in_settings(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        selected: &AppearanceSettings,
    ) {
        let gap = theme.spacing_md + theme.spacing_xs;
        vspace(ui, gap);
        hub_themes_rule(ui, theme);
        vspace(ui, gap);
        let heading = egui::RichText::new(t("hub.themes.title"))
            .strong()
            .color(theme.text_primary());
        self.show(ui, theme, heading, selected);
    }

    /// 끝난 작업을 거둔다. 초안이 쓰는 테마의 파일이 바뀌었으면 새 색을 초안에 넣고, 제거하는 동안 고른 테마가
    /// 없어졌으면 제거를 시작할 때의 테마와 색으로 되돌린다.
    pub(crate) fn poll_for_settings(&mut self, draft: &mut AppearanceSettings) {
        let Some(finished) = self.poll() else {
            return;
        };
        if let Some(before) = self.selection_before_removal(&draft.theme) {
            draft.theme = before.theme;
            draft.theme_base = before.theme_base;
            draft.theme_overrides = before.theme_overrides;
            draft.theme_is_light = before.theme_is_light;
            reload_colors(draft);
        } else if finished == Finished::Installed(draft.theme.clone()) {
            reload_colors(draft);
        }
    }

    /// 끝난 제거가 `selected`의 파일을 지웠으면 제거를 시작할 때의 외관 설정을 한 번 돌려준다. 되돌릴 수 있을 때
    /// 부른다. 사용자가 고쳐 남긴 파일, 지우지 못한 파일, 있는지 확인하지 못한 파일은 고른 채로 둔다.
    pub(crate) fn selection_before_removal(
        &mut self,
        selected: &str,
    ) -> Option<AppearanceSettings> {
        if self.changing.is_some() {
            return None;
        }
        let removal = self.removal.take()?;
        if removal.theme_id != selected {
            return None;
        }
        let kept = self.store.has_file(selected).unwrap_or_else(|error| {
            tracing::warn!("cannot tell whether the file of theme {selected} is left: {error}");
            true
        });
        (!kept).then_some(removal.before)
    }

    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        heading: egui::RichText,
        selected: &str,
    ) -> Option<HubThemesAction> {
        let changing = self.changing.as_ref();
        let failed = self
            .failed
            .as_ref()
            .map(|(item, change, error)| (item, *change, error));
        let failure_line = failed.map_or_else(String::new, |(item, change, error)| {
            failure_line(change, self.installed.contains_key(item), error)
        });
        let mut rows = Vec::new();
        let content = match &self.listing {
            Listing::Closed => None,
            Listing::Loading => Some(HubThemesContent::Loading),
            Listing::Failed(error) => Some(HubThemesContent::Failed {
                reason: reason(error),
            }),
            Listing::Ready(page) if page.themes.is_empty() => Some(if self.searched.is_empty() {
                HubThemesContent::Empty
            } else {
                HubThemesContent::NoMatch
            }),
            Listing::Ready(page) => {
                rows.extend(page.themes.iter().map(|item| {
                    let installed = self.installed.get(&item.id);
                    HubThemeRow {
                        id: &item.id,
                        name: &item.name,
                        summary: &item.summary,
                        author: &item.owner,
                        version: &item.version,
                        installed: installed.map(|theme| theme.version.as_str()),
                        in_use: installed.is_some_and(|theme| {
                            theme.theme_id == selected || theme.theme_id == self.opened_with
                        }),
                        busy: changing
                            .filter(|(changing, ..)| *changing == item.id)
                            .and_then(|(_, change, _)| busy_word(*change, installed.is_some())),
                        failed: failed.filter(|(failed, ..)| **failed == item.id).map(
                            |(_, change, _)| HubThemeFailure {
                                removing: change == Change::Remove,
                                line: &failure_line,
                            },
                        ),
                    }
                }));
                Some(HubThemesContent::List(&rows))
            }
        };
        let view = HubThemesView {
            heading,
            labels: labels(),
            content,
            page: self.page,
            pages: self.pages,
        };
        hub_themes(ui, theme, view, &mut self.query)
    }

    /// 검색 칸의 글자로 첫 쪽을 읽는다.
    fn search(&mut self, ctx: &egui::Context) {
        self.searched = self.query.trim().to_owned();
        self.pages = 1;
        self.load(1, ctx);
    }

    /// 보이는 검색어의 `page`쪽을 읽는다. 앞서 읽던 것은 버린다.
    fn load(&mut self, page: u32, ctx: &egui::Context) {
        self.page = page;
        self.listing = Listing::Loading;
        self.failed = None;
        let (client, store, query) = (
            self.client.clone(),
            self.store.clone(),
            self.searched.clone(),
        );
        let work = move || -> ListResult {
            let themes = client.themes(&query, page)?;
            Ok((themes, store.list()?))
        };
        match run("hub-theme-list", wake(ctx), work) {
            Ok(result) => self.loading = Some(result),
            Err(error) => self.listing = Listing::Failed(error),
        }
    }

    fn change(
        &mut self,
        item: &str,
        change: Change,
        selected: &AppearanceSettings,
        ctx: &egui::Context,
    ) {
        if self.changing.is_some() {
            return;
        }
        self.failed = None;
        self.removal = None;
        let (client, store, id) = (self.client.clone(), self.store.clone(), item.to_owned());
        let before = self.installed.clone();
        let dir = self.dir.clone();
        let work = move || -> ChangeResult {
            let result = match change {
                Change::Install => client
                    .download_theme(&id)
                    .and_then(|download| {
                        // 첫 실행 마법사는 부팅이 내장 테마를 두기 전에 열린다. 받은 파일이 먼저 생기면
                        // 부팅은 폴더가 비어 있지 않다고 보고 내장 밝은 테마를 만들지 않는다.
                        if let Err(error) = tasty_themes::ThemeFiles::new(dir).first_run_init() {
                            tracing::warn!("themes first_run_init failed: {error}");
                        }
                        store.install(&download)
                    })
                    .map(Finished::Installed),
                Change::Remove => store.remove(&id).map(|()| Finished::Removed),
            };
            let installed = store.list().unwrap_or_else(|error| {
                tracing::warn!("the record of hub themes is not readable: {error}");
                before
            });
            (installed, result)
        };
        match run("hub-theme-change", wake(ctx), work) {
            Ok(result) => {
                self.changing = Some((item.to_owned(), change, result));
                if change == Change::Remove {
                    self.removal = self.installed.get(item).map(|theme| Removal {
                        theme_id: theme.theme_id.clone(),
                        before: selected.clone(),
                    });
                }
            }
            Err(error) => self.failed = Some((item.to_owned(), change, error)),
        }
    }

    /// 끝난 작업을 거둔다. 영역이 보이지 않는 동안에도 화면을 그릴 때마다 부른다.
    pub(crate) fn poll(&mut self) -> Option<Finished> {
        if let Some(result) = self.loading.as_ref().and_then(take) {
            self.loading = None;
            self.listing = match result.unwrap_or_else(|| Err(stopped())) {
                Ok((page, installed)) => {
                    // 설치·제거 중이면 그 결과가 더 새 기록을 가져온다.
                    if self.changing.is_none() {
                        self.installed = installed;
                    }
                    self.page = page.page;
                    self.pages = page.pages;
                    Listing::Ready(page)
                }
                Err(error) => Listing::Failed(error),
            };
        }
        let result = self.changing.as_ref().and_then(|(_, _, rx)| take(rx))?;
        let (item, change, _) = self.changing.take()?;
        // 실패한 설치도 파일을 이미 썼을 수 있다.
        if let Err(error) = tasty_themes::rescan() {
            tracing::warn!("themes rescan failed: {error}");
        }
        let outcome = match result {
            Some((installed, outcome)) => {
                self.installed = installed;
                outcome
            }
            None => Err(stopped()),
        };
        match outcome {
            Ok(finished) => Some(finished),
            Err(error) => {
                self.failed = Some((item, change, error));
                Some(Finished::Failed)
            }
        }
    }

    /// 작업 스레드 없이 진행 중인 설치·제거를 둔다. 돌려준 함수에 결과를 넣으면 끝나서 거두기를 기다린다.
    #[cfg(test)]
    fn begin_change(&mut self) -> impl FnOnce(Result<Finished, HubError>) + use<> {
        let (tx, rx) = sync_channel(1);
        self.changing = Some(("item".into(), Change::Install, rx));
        let installed = self.installed.clone();
        move |outcome| {
            tx.send((installed, outcome))
                .expect("the change is still held");
        }
    }

    #[cfg(test)]
    pub(crate) fn end_change(&mut self, outcome: Result<Finished, HubError>) {
        self.begin_change()(outcome);
    }

    /// 작업 스레드 없이 `theme_id`를 제거하는 중인 상태를 둔다.
    #[cfg(test)]
    pub(crate) fn begin_removal(
        &mut self,
        theme_id: &str,
        before: &AppearanceSettings,
    ) -> impl FnOnce(Result<Finished, HubError>) + use<> {
        self.removal = Some(Removal {
            theme_id: theme_id.to_owned(),
            before: before.clone(),
        });
        self.begin_change()
    }

    /// 실패한 설치·제거를 화면에 보이고 있는지.
    #[cfg(test)]
    pub(crate) fn change_failed(&self) -> bool {
        self.failed.is_some()
    }
}

/// 업데이트와 설치는 같은 작업이고 문구만 다르다. 제거는 파일 하나를 지우는 일이라 문구가 없다.
fn busy_word(change: Change, installed: bool) -> Option<&'static str> {
    match (change, installed) {
        (Change::Install, false) => Some(t("hub.themes.installing")),
        (Change::Install, true) => Some(t("hub.themes.updating")),
        (Change::Remove, _) => None,
    }
}

fn failure_line(change: Change, installed: bool, error: &HubError) -> String {
    match (change, installed) {
        (Change::Install, false) => t_fmt("hub.themes.install_failed", reason(error)),
        (Change::Install, true) => t_fmt("hub.themes.update_failed", reason(error)),
        (Change::Remove, _) => {
            let detail = match error {
                HubError::Storage(error) => error.to_string(),
                error => error.to_string(),
            };
            t_fmt("hub.themes.remove_failed", &detail)
        }
    }
}

fn reason(error: &HubError) -> &'static str {
    match error {
        HubError::Unreachable(_) => t("hub.themes.reason_unreachable"),
        HubError::Server(_) => t("hub.themes.reason_server"),
        HubError::Mismatch => t("hub.themes.reason_mismatch"),
        HubError::Unreadable(_) => t("hub.themes.reason_unreadable"),
        HubError::Storage(_) => t("hub.themes.reason_write"),
    }
}

fn labels() -> HubThemesLabels<'static> {
    HubThemesLabels {
        intro: t("hub.themes.intro"),
        find: t("hub.themes.find"),
        search_placeholder: t("hub.themes.search_placeholder"),
        loading: t("hub.themes.loading"),
        no_match_title: t("hub.themes.no_match_title"),
        no_match_hint: t("hub.themes.no_match_hint"),
        empty_title: t("hub.themes.empty_title"),
        load_failed: t("hub.themes.load_failed"),
        try_again: t("hub.themes.try_again"),
        previous_page: t("hub.themes.previous_page"),
        next_page: t("hub.themes.next_page"),
        install: t("hub.themes.install"),
        update: t("hub.themes.update"),
        remove: t("hub.themes.remove"),
        installed: t("hub.themes.installed"),
        in_use: t("hub.themes.in_use"),
        in_use_hint: t("hub.themes.in_use_hint"),
    }
}

/// 테마의 파일이 바뀐 뒤 그 색을 설정에 다시 넣는다. 같은 테마이므로 사용자가 고친 색은 남긴다.
fn reload_colors(appearance: &mut AppearanceSettings) {
    let overrides = appearance.theme_overrides.clone();
    let theme = appearance.theme.clone();
    tasty_themes::apply_theme(appearance, &theme);
    if appearance.theme == theme {
        appearance.theme_overrides = overrides;
    }
}

/// 마법사는 테마 id만 정한다. 그 테마의 색을 설정에 넣는다. `opened_with`는 마법사를 연 때의 초안 테마다.
/// 그 테마를 그대로 두었으면 초안에서 고친 색을 남긴다.
pub(crate) fn apply_wizard_theme(opened_with: &str, appearance: &mut AppearanceSettings) {
    if appearance.theme == opened_with {
        reload_colors(appearance);
    } else {
        let theme = appearance.theme.clone();
        tasty_themes::apply_theme(appearance, &theme);
    }
}

fn wake(ctx: &egui::Context) -> Wake {
    let ctx = ctx.clone();
    std::sync::Arc::new(move || ctx.request_repaint())
}

fn run<T: Send + 'static>(
    name: &str,
    wake: Wake,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<Receiver<T>, HubError> {
    let (tx, rx) = sync_channel(1);
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            // 화면이 닫혀 받는 쪽이 없으면 깨울 창도 없다.
            if tx.send(work()).is_ok() {
                wake();
            }
        })?;
    Ok(rx)
}

/// 아직이면 `None`, 작업 스레드가 결과 없이 끝났으면 `Some(None)`.
fn take<T>(rx: &Receiver<T>) -> Option<Option<T>> {
    match rx.try_recv() {
        Ok(value) => Some(Some(value)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(None),
    }
}

fn stopped() -> HubError {
    HubError::Storage(std::io::Error::other("the hub worker stopped"))
}

#[cfg(test)]
#[path = "hub_themes_tests.rs"]
mod tests;
