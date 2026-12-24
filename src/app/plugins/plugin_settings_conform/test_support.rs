//! 기동 입구 시험이 함께 쓰는 도구: 실제 프로세스로 뜨는 시험 플러그인과, 설정 저장을 격리 홈의 파일에 쓰는
//! 저장소. 시험 플러그인은 호스트에 연결해 hello 를 보내고 요청마다 빈 결과로 답하며, 연결이 끊기면 끝난다.
//! 뜬 프로세스의 PID 를 플러그인 폴더의 `start-conform-pids` 에 적는다.
//!
//! 시험 빌드의 `EngineSession` 은 만들 때 이 스레드에 제 격리 홈을 세운다. 그래서 엔진을 만든 뒤의 `tasty_home()` 은
//! 시험이 처음 세운 홈과 다르다. 매니저가 플러그인을 찾고 띄우는 홈은 그때의 `tasty_home()` 이므로, 시험은 엔진을
//! 만든 뒤 [`current_home`] 으로 홈을 잡는다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use tasty_utils::local_path::LocalPathExt as _;

use tasty_settings::{Settings, SettingsStorage};

#[cfg(unix)]
pub(crate) const ID: &str = "com.example.start-conform";

#[cfg(unix)]
const FAKE: &str = r#"#!/usr/bin/python3
import os,socket,json,pathlib
here=pathlib.Path(__file__).resolve().parent
with (here/'start-conform-pids').open('a') as log: log.write(str(os.getpid())+'\n')
s=socket.create_connection(('127.0.0.1',int(os.environ['TASTY_HOST_IPC_PORT'])))
f=s.makefile('rwb',buffering=0)
def send(value):f.write((json.dumps(value)+'\n').encode())
send({'plugin_id':os.environ['TASTY_PLUGIN_ID'],'token':os.environ['TASTY_PLUGIN_TOKEN']})
assert json.loads(f.readline())['auth_ack']['ok']
send({'event':{'kind':'hello','plugin_id':os.environ['TASTY_PLUGIN_ID'],'version':'1.0.0'}})
for line in f:
 request=json.loads(line)
 if 'id' in request: send({'id':request['id'],'result':{}})
 if request.get('method')=='shutdown':break
"#;

#[cfg(unix)]
/// 정수 선언 number `n`(`default` 3, 0~`max`) 하나를 선언한 매니페스트.
pub(crate) fn manifest(max: i64) -> String {
    format!(
        r#"manifest_version = 1
id = "{ID}"
name = "Start conform"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "fake.py"

[[contributes.settings_pages]]
id = "p"
title_key = "x.p"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 3
min = 0
max = {max}
integer = true
"#
    )
}

#[cfg(unix)]
/// `dir` 에 매니페스트와 실행 파일을 쓰고 그 패키지를 돌려준다.
pub(crate) fn write_plugin(dir: &Path, max: i64) -> tasty_plugin_manifest::PluginPackage {
    std::fs::create_dir_all(dir).expect("plugin dir");
    let manifest = manifest(max);
    std::fs::write(dir.join_local("tasty-plugin.toml"), &manifest).expect("manifest");
    tasty_test_support::write_executable(&dir.join_local("fake.py"), FAKE).expect("entry");
    tasty_plugin_manifest::PluginPackage {
        dir: dir.to_path_buf(),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

#[cfg(unix)]
/// 홈의 설치 폴더에 시험 플러그인을 둔다. `enabled` 가 아니면 `plugins.toml` 에 끈 것으로 적는다.
pub(crate) fn install_in_home(home: &Path, max: i64, enabled: bool) -> PathBuf {
    if !enabled {
        std::fs::write(
            home.join_local("plugins.toml"),
            format!("[disabled]\nids = [\"{ID}\"]\n"),
        )
        .expect("plugins.toml");
    }
    let dir = home.join_local("plugins").join_local(ID);
    write_plugin(&dir, max);
    dir
}

#[cfg(all(feature = "gui", target_os = "linux"))]
/// 홈에 둔 시험 플러그인의 설치를 승인한 것으로 기록한다.
pub(crate) fn approve_in_home(home: &Path, dir: &Path) {
    use tasty_host_plugin::install_approval::{AuthResult, Operation, Origin, record};
    let review =
        record::Review::prepare(Operation::Install, Origin::Host, home, [dir.to_path_buf()])
            .expect("review")
            .0
            .expect("a package to review");
    let reply = review.request().clone().finish(AuthResult::Approved);
    let approved = review.complete(reply).expect("approved");
    record::persist_bundle(home, approved).expect("approval record");
}

#[cfg(unix)]
/// 이 스레드의 지금 `tasty_home()`.
pub(crate) fn current_home() -> PathBuf {
    tasty_utils::path::tasty_home().expect("isolated home")
}

#[cfg(unix)]
/// 플러그인 폴더 `dir` 에서 지금까지 뜬 시험 플러그인 프로세스의 PID.
pub(crate) fn started_pids(dir: &Path) -> Vec<u32> {
    std::fs::read_to_string(dir.join_local("start-conform-pids"))
        .unwrap_or_default()
        .lines()
        .map(|line| line.parse().expect("pid"))
        .collect()
}

#[cfg(unix)]
/// 플러그인 폴더 `dir` 의 시험 플러그인 프로세스가 `count` 개 뜰 때까지 기다린 PID. 프로세스는 뜬 뒤 스스로 PID 를
/// 적는다.
pub(crate) fn wait_started_pids(dir: &Path, count: usize) -> Vec<u32> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let started = tasty_utils::test_wait::holds_by(deadline, || started_pids(dir).len() >= count);
    assert!(
        started,
        "시험 플러그인이 {count} 개 뜨지 않았다. 지금 홈의 플러그인 로그: {}",
        plugin_logs(&current_home())
    );
    started_pids(dir)
}

#[cfg(unix)]
/// 홈의 플러그인 로그(`plugins-logs`) 내용. 시험 플러그인이 뜨지 않은 까닭을 실패 문구에 싣는다.
fn plugin_logs(home: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(home.join_local("plugins-logs")) else {
        return format!("({} 에 plugins-logs 없음)", home.display());
    };
    entries
        .flatten()
        .map(|entry| {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            format!("[{}] {text}", entry.file_name().to_string_lossy())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(unix)]
/// `n` 을 `value` 로 둔 설정.
pub(crate) fn settings_with(value: tasty_settings::PluginSettingValue) -> Settings {
    let mut settings = Settings::default();
    settings
        .plugin_settings
        .entry(ID.into())
        .or_default()
        .insert("n".into(), value);
    settings
}

/// 설정 파일을 `home` 의 `config.toml` 로 읽고 쓴다. 저장은 file writer 의 worker 스레드에서 불리는데, 홈
/// override 는 그 스레드에 이어지지 않으므로 부를 때마다 그 스레드에 세웠다가 내린다. 저장마다 결과를 `saves` 에
/// 적는다.
pub(crate) struct HomeSettingsStorage {
    home: PathBuf,
    saves: SaveLog,
}

/// 설정 저장마다 쓴 경로와 결과. 실패는 저장 정산과 같은 `{error:#}` 문구다.
pub(crate) type SaveLog = Arc<Mutex<Vec<(Option<PathBuf>, Result<(), String>)>>>;

impl HomeSettingsStorage {
    fn in_home<T>(&self, run: impl FnOnce() -> T) -> T {
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                tasty_utils::path::pop_home_override();
            }
        }
        tasty_utils::path::push_home_override(self.home.clone());
        let _pop = Pop;
        run()
    }
}

impl SettingsStorage for HomeSettingsStorage {
    fn load(&self) -> Settings {
        self.in_home(Settings::load)
    }

    fn save(&self, settings: &Settings) -> anyhow::Result<()> {
        let (path, saved) = self.in_home(|| (Settings::config_path(), settings.save()));
        self.saves.lock().expect("save log").push((
            path,
            saved.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")),
        ));
        saved
    }
}

#[cfg(unix)]
/// 설정 저장을 `home` 의 파일로 보내는 시험용 서비스. 제품처럼 file writer 가 설정 저장과 플러그인 파일 작업을
/// 맡는다.
pub(crate) fn services_in(home: &Path) -> crate::app::services::AppServices {
    services_logging_in(home).0
}

/// [`services_in`] 과 같고, 설정 저장마다의 결과를 함께 돌려준다.
pub(crate) fn services_logging_in(home: &Path) -> (crate::app::services::AppServices, SaveLog) {
    let saves = SaveLog::default();
    let storage = Arc::new(HomeSettingsStorage {
        home: home.to_path_buf(),
        saves: saves.clone(),
    });
    let writer = crate::app::files::file_writer::start(
        storage.clone(),
        tasty_utils::batch_writer::Limits::default(),
        Arc::new(tasty_utils::batch_writer::SystemClock),
        Arc::new(|| {}),
    )
    .expect("file writer");
    let services = crate::ipc::handler::cli_entry_tests::test_core_builder()
        .with_file_writer(writer)
        .with_settings_storage(storage)
        .build()
        .expect("test AppServices");
    (services, saves)
}

/// GUI App 시험의 도구. App 을 만드는 데 X11 디스플레이가 필요하다.
#[cfg(all(target_os = "linux", feature = "gui"))]
pub(crate) mod gui {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tasty_settings::PluginSettingValue;

    use super::ID;
    use crate::app::App;

    /// 설정 저장을 `home` 의 파일로 보내는 GUI App. 매니저는 없다.
    pub(crate) fn app(
        event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
        home: &Path,
    ) -> App {
        let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
        app.services = super::services_in(home).into();
        app
    }

    /// 패키지가 없는 매니저. 설정(`plugins.toml`)은 지금 홈에서 읽는다.
    pub(crate) fn manager(app: &App) -> crate::plugin::PluginManager {
        crate::plugin::PluginManager::with_registries(
            Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            app.services.registries.file_format.clone(),
            app.services.registries.file_handler.clone(),
        )
    }

    /// `n` 을 `value` 로 둔 엔진.
    pub(crate) fn engine_with(
        value: PluginSettingValue,
    ) -> crate::runtime::engine::engine_session::EngineSession {
        let mut session =
            crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
                .expect("engine");
        session.runtime.settings = super::settings_with(value);
        session
    }

    pub(crate) fn pending_value(app: &App) -> Option<PluginSettingValue> {
        app.engines
            .pending()
            .and_then(|e| e.runtime.settings.plugin_setting(ID, "n").cloned())
    }

    pub(crate) fn submitted_value(app: &App) -> Option<PluginSettingValue> {
        app.services
            .latest_settings()
            .and_then(|s| s.plugin_setting(ID, "n").cloned())
    }

    /// 일반 루프의 한 바퀴처럼 끝난 파일 작업을 거두고 매니저를 pump 한다(pump 자리의 맞춤 포함).
    pub(crate) fn tick(app: &mut App) {
        app.collect_plugin_file_shutdown();
        let hello = app.pump_plugin_manager(Instant::now());
        app.finalize_plugin_hello(hello);
    }

    /// `done` 이 참이 될 때까지 [`tick`] 을 돈다. 기한 뒤 마지막 확인은 돌리지 않고 읽기만 한다.
    pub(crate) fn tick_until(app: &mut App, what: &str, mut done: impl FnMut(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
                if !last {
                    tick(app);
                }
                done(app)
            }),
            "{what}"
        );
    }

    /// 뜬 플러그인 프로세스를 끝내고 거둔다.
    pub(crate) fn shut_down(app: &mut App) {
        if let Some(manager) = app.plugin_manager.as_mut() {
            manager.shutdown_all();
        }
    }
}
