//! Tasty Hub의 테마를 찾고 받는 영역의 상태. 설정 창의 Theme 섹션과 첫 실행 마법사가 함께 쓴다.
//!
//! 네트워크와 파일 작업은 작업 스레드에서 하고 결과는 그리기 전에 거둔다. 사용자가 찾기를 누르기
//! 전에는 접속하지 않는다. 목록 읽기와 설치·제거는 서로 기다리지 않으며 설치·제거는 한 번에 하나다. 설정 창이나 마법사 창을
//! 닫은 뒤에도 끝나지 않은 것은 다음에 여는 창이 이어받는다([`Changes`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};

use tasty_hub::{Client, HubAddress, HubError, InstalledTheme, InstalledThemes, ThemePage};
use tasty_i18n::{t, t_fmt};
use tasty_settings::AppearanceSettings;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubListAction, HubListContent, HubListLabels, HubThemeFailure, HubThemeRow, HubThemesAction,
    HubThemesLabels, HubThemesView, hub_rule, hub_themes, vspace,
};

type Installed = BTreeMap<String, InstalledTheme>;
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// 목록이 지금 보이는 것.
enum Listing {
    /// 아직 찾지 않았다.
    Closed,
    Loading,
    Ready(ThemePage),
    Failed(HubError),
}

/// 설치나 제거가 끝나 설정 쪽에서 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Finished {
    /// 이 테마 id의 파일을 새로 두었거나 바꿨다.
    Installed(String),
    /// 다른 화면에서 시작한 설치가 이 테마 id의 파일을 새로 두었거나 바꿨다. 고르지는 않고, 이미 쓰는 테마이면
    /// 색을 다시 읽는다.
    InstalledElsewhere(String),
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

/// 제거 하나. 제거하는 동안 그 테마를 고를 수 있어, 파일이 없어지면 되돌릴 선택을 함께 둔다.
#[derive(Clone)]
struct Removal {
    theme_id: String,
    /// 제거를 시작할 때의 외관 설정.
    before: AppearanceSettings,
}

/// 진행 중인 설치·제거.
struct Running {
    /// 이 작업을 맡은 화면([`HubThemes::id`]).
    owner: u64,
    item: String,
    change: Change,
    /// 제거일 때만 있다.
    removal: Option<Removal>,
    result: Receiver<ChangeResult>,
    screen: WaitingScreen,
}

/// 작업이 끝나면 다시 그릴 화면. 시작한 화면이 닫혔으면 이어받은 화면으로 바꾼다.
#[derive(Clone)]
struct WaitingScreen(Arc<Mutex<egui::Context>>);

impl WaitingScreen {
    fn new(ctx: &egui::Context) -> Self {
        Self(Arc::new(Mutex::new(ctx.clone())))
    }

    fn set(&self, ctx: &egui::Context) {
        *self.lock() = ctx.clone();
    }

    fn wake(&self) {
        // 다시 그리기 요청이 부르는 콜백을 잠금 밖에서 돌린다.
        let ctx = self.lock().clone();
        ctx.request_repaint();
    }

    fn lock(&self) -> MutexGuard<'_, egui::Context> {
        static REPORTED: AtomicBool = AtomicBool::new(false);
        tasty_utils::poison::recover_mutex(self.0.lock(), "hub theme waiting screen", &REPORTED)
    }
}

/// 읽고 있는 목록.
struct Loading {
    result: Receiver<ListResult>,
    /// 읽기 시작할 때까지 끝난 설치·제거의 수. 그 뒤에 끝난 것은 이 목록의 설치 기록에 없을 수 있다.
    done_before: usize,
}

/// 끝난 설치·제거.
#[derive(Clone)]
struct Done {
    owner: u64,
    item: String,
    change: Change,
    removal: Option<Removal>,
    /// 작업 뒤의 설치 기록. 작업 스레드가 결과 없이 끝났으면 없다.
    installed: Option<Installed>,
    outcome: Result<Finished, Rc<HubError>>,
}

/// 같은 테마 폴더를 쓰는 설정 창과 마법사의 설치·제거. 창을 닫아도 다음에 여는 창이 이어받도록 작업을 남긴다.
struct Changes {
    dir: PathBuf,
    /// 열린 화면이 없을 때 연 화면이 쓰던 테마. 설정 창에서는 저장된 테마이고, 설정을 취소하면 이 테마로 돌아간다.
    saved: String,
    /// 다음에 여는 화면의 번호.
    next_id: u64,
    running: Option<Running>,
    /// 끝난 차례대로다. 화면마다 어디까지 봤는지 따로 센다.
    done: Vec<Done>,
}

thread_local! {
    /// 화면들이 함께 쓰는 [`Changes`]. 화면은 모두 UI 스레드에서 열린다.
    static SHARED: RefCell<Option<Rc<RefCell<Changes>>>> = const { RefCell::new(None) };
}

impl Changes {
    /// 같은 폴더를 쓰는 화면의 것을 함께 쓰고, 없으면 새로 만든다. 열린 화면이 없는 동안 끝난 작업은 테마 목록을 다시 읽고,
    /// 설치·업데이트만 남겨 이 화면이 거두게 한다. 쓰고 있는 테마이면 새 색을 읽어야 한다. 실패와 제거는 버린다.
    fn join(dir: &std::path::Path, opened_with: &str) -> Rc<RefCell<Self>> {
        SHARED.with_borrow_mut(|shared| {
            if let Some(changes) = shared.as_ref().filter(|it| it.borrow().dir == dir) {
                // 남은 하나는 `SHARED`의 것이다.
                if Rc::strong_count(changes) == 1 {
                    let mut changes = changes.borrow_mut();
                    changes.done.clear();
                    changes.collect();
                    changes
                        .done
                        .retain(|done| matches!(done.outcome, Ok(Finished::Installed(_))));
                    changes.saved = opened_with.to_owned();
                }
                return changes.clone();
            }
            let changes = Rc::new(RefCell::new(Self {
                dir: dir.to_owned(),
                saved: opened_with.to_owned(),
                next_id: 0,
                running: None,
                done: Vec::new(),
            }));
            *shared = Some(changes.clone());
            changes
        })
    }

    /// 작업이 끝났으면 결과를 거둔다. 테마 목록은 작업 스레드가 이미 다시 읽었다([`RescanOnDrop`]).
    fn collect(&mut self) {
        let Some(result) = self.running.as_ref().and_then(|it| take(&it.result)) else {
            return;
        };
        let Some(running) = self.running.take() else {
            return;
        };
        let (installed, outcome) = match result {
            Some((installed, outcome)) => (Some(installed), outcome),
            None => (None, Err(stopped())),
        };
        self.done.push(Done {
            owner: running.owner,
            item: running.item,
            change: running.change,
            removal: running.removal,
            installed,
            outcome: outcome.map_err(Rc::new),
        });
    }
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
    loading: Option<Loading>,
    changes: Rc<RefCell<Changes>>,
    /// `changes`에서 이 화면의 번호.
    id: u64,
    /// `changes`의 끝난 작업 중 이 화면이 본 수.
    seen: usize,
    /// 마지막으로 끝난 작업이 제거일 때만 있다. [`Self::selection_before_removal`]이 한 번 가져가고, 다음 작업을
    /// 시작하면 버린다.
    removal: Option<Removal>,
    /// 이 화면에서 마지막으로 실패한 설치·제거. 다음 시도나 새 목록이 지운다.
    failed: Option<(String, Change, Rc<HubError>)>,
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
        let changes = Changes::join(&dir, &opened_with);
        let first = Rc::strong_count(&changes) == 2;
        let (id, seen) = {
            let mut changes = changes.borrow_mut();
            changes.next_id += 1;
            // 첫 화면은 열린 화면이 없는 동안 끝난 설치를 본다. 나머지 하나는 `SHARED`의 것이다.
            let seen = if first { 0 } else { changes.done.len() };
            (changes.next_id, seen)
        };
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
            changes,
            id,
            seen,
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
        self.show_with(ui, theme, heading, selected, false);
    }

    fn show_with(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        heading: egui::RichText,
        selected: &AppearanceSettings,
        settings_note: bool,
    ) {
        if let Some(action) = self.draw(ui, theme, heading, &selected.theme, settings_note) {
            let ctx = ui.ctx().clone();
            match action {
                HubThemesAction::List(HubListAction::Find | HubListAction::Search) => {
                    self.search(&ctx);
                }
                HubThemesAction::List(HubListAction::Page(page)) => self.load(page, &ctx),
                HubThemesAction::List(HubListAction::Retry) => self.load(self.page, &ctx),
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
        hub_rule(ui, theme);
        vspace(ui, gap);
        let heading = egui::RichText::new(t("hub.themes.title"))
            .strong()
            .color(theme.text_primary());
        self.show_with(ui, theme, heading, selected, true);
    }

    /// 끝난 작업을 거둔다. 초안이 쓰는 테마의 파일이 바뀌었으면 새 색을 초안에 넣고, 제거하는 동안 고른 테마가
    /// 없어졌으면 제거를 시작할 때의 테마와 색으로 되돌린다.
    pub(crate) fn poll_for_settings(
        &mut self,
        draft: &mut AppearanceSettings,
        ctx: &egui::Context,
    ) {
        while let Some(finished) = self.poll() {
            if let Some(before) = self.selection_before_removal(&draft.theme) {
                draft.theme = before.theme;
                draft.theme_base = before.theme_base;
                draft.theme_overrides = before.theme_overrides;
                draft.theme_is_light = before.theme_is_light;
                reload_colors(draft);
            } else if let Finished::Installed(theme) | Finished::InstalledElsewhere(theme) =
                finished
                && theme == draft.theme
            {
                reload_colors(draft);
            }
        }
        self.take_over(draft, ctx);
    }

    /// 연 때의 테마가 제거되어 마법사의 바탕이 `theme`으로 바뀌었다. 취소해도 이 테마로 돌아간다.
    pub(crate) fn set_opened_with(&mut self, theme: &str) {
        self.opened_with = theme.to_owned();
    }

    /// 테마 `theme`을 제거하는 중이다. 끝나야 그 테마로 저장할 수 있는지 안다.
    pub(crate) fn is_removing(&self, theme: &str) -> bool {
        let changes = self.changes.borrow();
        let removal = changes.running.as_ref().and_then(|it| it.removal.as_ref());
        removal.is_some_and(|removal| removal.theme_id == theme)
    }

    /// 닫힌 마법사나 닫힌 설정 창이 시작한 작업을 새로 연 창이 맡는다. 끝나면 이 창을 다시 그리고, 제거라면 되돌릴
    /// 선택은 닫힌 화면이 아니라 새 창의 것이다.
    pub(crate) fn take_over(&self, draft: &AppearanceSettings, ctx: &egui::Context) {
        self.resume(draft, ctx, true);
    }

    /// 앞 창에서 시작한 설치가 끝나도 마법사에서 새로 고른 테마를 덮지 않는다.
    pub(crate) fn resume_wizard(&self, opened: &AppearanceSettings, ctx: &egui::Context) {
        self.resume(opened, ctx, false);
    }

    fn resume(&self, draft: &AppearanceSettings, ctx: &egui::Context, adopt_install: bool) {
        let mut changes = self.changes.borrow_mut();
        let Some(running) = changes.running.as_mut().filter(|it| it.owner != self.id) else {
            return;
        };
        if adopt_install || running.removal.is_some() {
            running.owner = self.id;
        }
        running.screen.set(ctx);
        if let Some(removal) = &mut running.removal {
            removal.before = draft.clone();
        }
    }

    /// 끝난 제거가 지운 테마. [`Self::selection_before_removal`]이 결과를 가져가기 전까지 있다.
    pub(crate) fn removed_theme(&self) -> Option<&str> {
        self.removal.as_ref().map(|it| it.theme_id.as_str())
    }

    /// 끝난 제거가 `selected`의 파일을 지웠으면 제거를 시작할 때의 외관 설정을 한 번 돌려준다. 되돌릴 수 있을 때
    /// 부른다. 사용자가 고쳐 남긴 파일, 지우지 못한 파일, 있는지 확인하지 못한 파일은 고른 채로 둔다.
    pub(crate) fn selection_before_removal(
        &mut self,
        selected: &str,
    ) -> Option<AppearanceSettings> {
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
        settings_note: bool,
    ) -> Option<HubThemesAction> {
        let changes = self.changes.borrow();
        let running = changes.running.as_ref();
        let failed = self
            .failed
            .as_ref()
            .map(|(item, change, error)| (item, *change, &**error));
        let failure_line = failed.map_or_else(String::new, |(item, change, error)| {
            failure_line(change, self.installed.contains_key(item), error)
        });
        let mut rows = Vec::new();
        let content = match &self.listing {
            Listing::Closed => None,
            Listing::Loading => Some(HubListContent::Loading),
            Listing::Failed(error) => Some(HubListContent::Failed {
                reason: reason(error),
                note: None,
            }),
            Listing::Ready(page) if page.themes.is_empty() => Some(if self.searched.is_empty() {
                HubListContent::Empty
            } else {
                HubListContent::NoMatch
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
                            [selected, &self.opened_with, &changes.saved]
                                .contains(&theme.theme_id.as_str())
                        }),
                        busy: running
                            .filter(|running| running.item == item.id)
                            .and_then(|running| busy_word(running.change, installed.is_some())),
                        failed: failed.filter(|(failed, ..)| **failed == item.id).map(
                            |(_, change, _)| HubThemeFailure {
                                removing: change == Change::Remove,
                                line: &failure_line,
                            },
                        ),
                    }
                }));
                Some(HubListContent::List)
            }
        };
        let view = HubThemesView {
            heading,
            labels: labels(),
            settings_note,
            content,
            rows: &rows,
            page: self.page,
            pages: self.pages,
            locked: running.is_some(),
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
            Ok(result) => self.await_list(result),
            Err(error) => self.listing = Listing::Failed(error),
        }
    }

    fn await_list(&mut self, result: Receiver<ListResult>) {
        self.loading = Some(Loading {
            result,
            done_before: self.changes.borrow().done.len(),
        });
    }

    /// 목록과 함께 읽은 설치 기록보다 새 기록이 있거나 곧 오는지.
    fn has_newer_record(&self, done_before: usize) -> bool {
        let changes = self.changes.borrow();
        // 이어받은 화면은 아직 기록이 없어, 진행 중인 작업이 끝날 때까지 목록의 것을 쓴다.
        (changes.running.is_some() && !self.installed.is_empty())
            || changes.done[done_before..]
                .iter()
                .any(|done| done.installed.is_some())
    }

    fn change(
        &mut self,
        item: &str,
        change: Change,
        selected: &AppearanceSettings,
        ctx: &egui::Context,
    ) {
        if self.changes.borrow().running.is_some() {
            return;
        }
        self.failed = None;
        self.removal = None;
        let (client, store, id) = (self.client.clone(), self.store.clone(), item.to_owned());
        let before = self.installed.clone();
        let dir = self.dir.clone();
        let work = move || -> ChangeResult {
            let _rescan = RescanOnDrop(dir.clone());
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
        let screen = WaitingScreen::new(ctx);
        let waiting = screen.clone();
        match run("hub-theme-change", Arc::new(move || waiting.wake()), work) {
            Ok(result) => {
                let removal = (change == Change::Remove)
                    .then(|| self.installed.get(item))
                    .flatten()
                    .map(|theme| Removal {
                        theme_id: theme.theme_id.clone(),
                        before: selected.clone(),
                    });
                self.changes.borrow_mut().running = Some(Running {
                    owner: self.id,
                    item: item.to_owned(),
                    change,
                    removal,
                    result,
                    screen,
                });
            }
            Err(error) => self.failed = Some((item.to_owned(), change, Rc::new(error))),
        }
    }

    /// 끝난 작업을 하나 거둔다. 영역이 보이지 않는 동안에도 화면을 그릴 때마다 부른다.
    pub(crate) fn poll(&mut self) -> Option<Finished> {
        if let Some((result, done_before)) = self
            .loading
            .as_ref()
            .and_then(|it| Some((take(&it.result)?, it.done_before)))
        {
            self.loading = None;
            self.listing = match result.unwrap_or_else(|| Err(stopped())) {
                Ok((page, installed)) => {
                    if !self.has_newer_record(done_before) {
                        self.installed = installed;
                    }
                    self.page = page.page;
                    self.pages = page.pages;
                    Listing::Ready(page)
                }
                Err(error) => Listing::Failed(error),
            };
        }
        let done = {
            let mut changes = self.changes.borrow_mut();
            changes.collect();
            changes.done.get(self.seen)?.clone()
        };
        self.seen += 1;
        if let Some(installed) = done.installed {
            self.installed = installed;
        }
        self.removal = done.removal;
        let own = done.owner == self.id;
        Some(match done.outcome {
            Ok(Finished::Installed(theme)) if !own => Finished::InstalledElsewhere(theme),
            Ok(finished) => finished,
            Err(error) => {
                if own {
                    self.failed = Some((done.item, done.change, error));
                }
                Finished::Failed
            }
        })
    }

    /// 작업 스레드 없이 진행 중인 설치·제거를 둔다. 돌려준 함수에 결과를 넣으면 끝나서 거두기를 기다린다.
    #[cfg(test)]
    fn begin_change(
        &mut self,
        change: Change,
        removal: Option<Removal>,
    ) -> impl FnOnce(Result<Finished, HubError>) + use<> {
        // 제거한 테마는 작업 뒤의 설치 기록에 없다.
        let gone = removal.as_ref().map(|it| it.theme_id.clone());
        let mut installed = self.installed.clone();
        installed.retain(|_, theme| Some(&theme.theme_id) != gone.as_ref());
        let (tx, rx) = sync_channel(1);
        self.changes.borrow_mut().running = Some(Running {
            owner: self.id,
            item: "item".into(),
            change,
            removal,
            result: rx,
            screen: WaitingScreen::new(&tasty_egui_theme::new_context()),
        });
        move |outcome| {
            if let Err(error) = tasty_themes::rescan() {
                tracing::warn!("themes rescan failed: {error}");
            }
            tx.send((installed, outcome))
                .expect("the change is still held");
        }
    }

    /// 작업 스레드 없이 목록을 읽는 중인 상태를 둔다. 돌려준 함수에 응답을 넣으면 거두기를 기다린다.
    #[cfg(test)]
    fn begin_load(&mut self) -> impl FnOnce(ListResult) + use<> {
        let (tx, rx) = sync_channel(1);
        self.listing = Listing::Loading;
        self.await_list(rx);
        move |result| tx.send(result).expect("the list is still awaited")
    }

    #[cfg(test)]
    pub(crate) fn end_change(&mut self, outcome: Result<Finished, HubError>) {
        self.begin_change(Change::Install, None)(outcome);
    }

    /// 작업 스레드 없이 `theme_id`를 제거하는 중인 상태를 둔다.
    #[cfg(test)]
    pub(crate) fn begin_removal(
        &mut self,
        theme_id: &str,
        before: &AppearanceSettings,
    ) -> impl FnOnce(Result<Finished, HubError>) + use<> {
        let removal = Removal {
            theme_id: theme_id.to_owned(),
            before: before.clone(),
        };
        self.begin_change(Change::Remove, Some(removal))
    }

    /// 작업 스레드 없이 진행 중인 설치를 둔다.
    #[cfg(test)]
    pub(crate) fn begin_install(&mut self) -> impl FnOnce(Result<Finished, HubError>) + use<> {
        self.begin_change(Change::Install, None)
    }

    /// `theme_id`를 제거하다가 결과 없이 패닉하는 작업 스레드를 띄운다. 돌려준 송신기에 값을 넣으면 패닉한다.
    #[cfg(test)]
    pub(crate) fn begin_crashing_removal(
        &mut self,
        theme_id: &str,
        before: &AppearanceSettings,
        ctx: &egui::Context,
    ) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel();
        let screen = WaitingScreen::new(ctx);
        let waiting = screen.clone();
        let dir = self.dir.clone();
        let work = move || -> ChangeResult {
            let _rescan = RescanOnDrop(dir);
            wait.recv().expect("the test lets the worker go");
            panic!("the worker stops without a result")
        };
        let result = run("hub-theme-change", Arc::new(move || waiting.wake()), work);
        self.changes.borrow_mut().running = Some(Running {
            owner: self.id,
            item: "item".into(),
            change: Change::Remove,
            removal: Some(Removal {
                theme_id: theme_id.to_owned(),
                before: before.clone(),
            }),
            result: result.expect("the worker starts"),
            screen,
        });
        go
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
        HubError::Unreachable(_) | HubError::Timeout(_) => t("hub.themes.reason_unreachable"),
        HubError::Server(_) => t("hub.themes.reason_server"),
        HubError::Mismatch => t("hub.themes.reason_mismatch"),
        HubError::Unreadable(_) => t("hub.themes.reason_unreadable"),
        HubError::Storage(_) => t("hub.themes.reason_write"),
    }
}

fn labels() -> HubThemesLabels<'static> {
    HubThemesLabels {
        list: HubListLabels {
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
        },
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
    tasty_themes::reapply_theme(appearance);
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

pub(crate) fn wake(ctx: &egui::Context) -> Wake {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

/// 놓일 때 화면을 깨운다. 작업이 패닉해도 놓인다.
struct WakeOnDrop(Option<Wake>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        if let Some(wake) = &self.0 {
            wake();
        }
    }
}

/// 작업 스레드가 설치·제거를 마칠 때 테마 목록을 다시 읽는다. 실패하거나 패닉한 작업도 파일을 이미 바꿨을 수 있다.
struct RescanOnDrop(PathBuf);

impl Drop for RescanOnDrop {
    fn drop(&mut self) {
        if let Err(error) = tasty_themes::rescan_in(&self.0) {
            tracing::warn!("themes rescan failed: {error}");
        }
    }
}

/// `work`를 작업 스레드에서 돌린다. 결과를 보냈거나 결과 없이 끝나면 `wake`를 한 번 부른다.
pub(crate) fn run<T: Send + 'static>(
    name: &str,
    wake: Wake,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<Receiver<T>, HubError> {
    let (tx, rx) = sync_channel(1);
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            // 나중에 만든 송신기가 먼저 사라진다. 패닉해도 깨어난 화면이 끝난 것을 바로 안다.
            let mut wake = WakeOnDrop(Some(wake));
            let tx = tx;
            // 화면이 닫혀 받는 쪽이 없으면 깨울 창도 없다.
            if tx.send(work()).is_err() {
                wake.0 = None;
            }
        })?;
    Ok(rx)
}

/// 아직이면 `None`, 작업 스레드가 결과 없이 끝났으면 `Some(None)`.
pub(crate) fn take<T>(rx: &Receiver<T>) -> Option<Option<T>> {
    match rx.try_recv() {
        Ok(value) => Some(Some(value)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(None),
    }
}

pub(crate) fn stopped() -> HubError {
    HubError::Storage(std::io::Error::other("the hub worker stopped"))
}

#[cfg(test)]
#[path = "tests/hub_themes_tests.rs"]
mod tests;
