//! Panic reporting and host logs are shared by GUI, headless and CLI startup.
//! Only winit stall reports and the GUI error-loop detector require the GUI feature.

use std::backtrace::Backtrace;
use std::fmt::Display;
use std::fs;
use std::io::{self, Write};
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Instant, SystemTime};
use tasty_utils::local_path::LocalPathExt as _;

use tracing::subscriber::Interest;
use tracing::{Metadata, span};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Filter};

use tasty_utils::path::tasty_home;

/// 보고서에 쓸 본체 버전. 이 크레이트의 CARGO_PKG_VERSION과 달라 init 호출자가 전달한다.
static APP_VERSION: OnceLock<&'static str> = OnceLock::new();

/// init 전에는 unknown을 반환한다.
fn app_version() -> &'static str {
    APP_VERSION.get().copied().unwrap_or("unknown")
}

/// crash · hang 보고서가 공유하는 머리(제목 · 시각 · 버전 · OS)를 쓴다.
fn write_report_header(out: &mut impl Write, title: &str, time: &ReportTime) {
    writeln!(out, "=== {title} ===").ok();
    writeln!(out, "Timestamp: {}", time.body_text()).ok();
    writeln!(out, "Version: {}", app_version()).ok();
    writeln!(
        out,
        "OS: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
    .ok();
    writeln!(out).ok();
}

/// Return the crash report directory: `~/.tasty/crash-reports/`
fn crash_report_dir() -> Option<PathBuf> {
    tasty_home().map(|dir| dir.join_local("crash-reports"))
}

/// 보고서 하나의 시각. UTC이고 초 단위다. 파일 이름과 본문이 같은 순간을 서로 다른 글자로 쓰고 둘 다 `Z` 로 끝난다.
#[derive(Clone, Copy)]
struct ReportTime {
    year: i64,
    month: u32,
    day: u32,
    hour: u64,
    minute: u64,
    second: u64,
}

impl ReportTime {
    /// 외부 크레이트 없이 계산한다. epoch 이전 시각은 epoch로 본다.
    fn from_system_time(time: SystemTime) -> Self {
        let secs = tasty_utils::time::unix_seconds(time).unwrap_or_default();

        let time_of_day = secs % 86400;
        let (year, month, day) = tasty_utils::time::civil_from_days((secs / 86400) as i64);
        Self {
            year,
            month,
            day,
            hour: time_of_day / 3600,
            minute: (time_of_day % 3600) / 60,
            second: time_of_day % 60,
        }
    }

    /// 파일 이름에 쓰는 `YYYY-MM-DDTHH-MM-SSZ`. 파일 이름에 쓸 수 없는 `:` 대신 `-` 를 쓴다.
    fn file_name_text(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}-{:02}-{:02}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// 보고서 본문에 쓰는 rfc3339 `YYYY-MM-DDTHH:MM:SSZ`.
    fn body_text(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// 프로세스 하나가 초마다 새로 만드는 패닉 보고서 수의 상한.
/// 치명 연쇄는 Linux와 macOS에서 3건(원인 · 소멸자 · 런타임 abort), x86_64-pc-windows-msvc에서 2건(원인 · 소멸자)으로 관측됐다.
/// 상한은 OS와 무관하게, 3건 연쇄와 직전에 회복된 패닉 1건이 같은 초에 들어가는 값이다.
/// 회복되는 패닉이 폭주할 때 파일이 늘어나는 속도를 제한할 뿐 디스크 사용량의 상한은 아니다.
/// 넘친 패닉은 stderr에만 남는다.
/// 프로세스 총량 상한은 두지 않는다. 앞선 파일이 뒤의 치명 패닉 자리를 빼앗으면 안 된다.
const REPORT_FILES_PER_SECOND: u32 = 4;

/// 이미 있는 이름을 피해 다음 이름을 시도하는 횟수. 이름에 PID와 순번이 있어 충돌은
/// PID 재사용이나 시계 역행 때만 생기므로 작아도 된다.
const REPORT_NAME_ATTEMPTS: u32 = 100;

static PANIC_LOG: PanicLog = PanicLog::new();

/// 보고서마다 옮겨 적는 패닉의 위치와 메시지.
#[derive(Clone)]
struct PanicSummary {
    location: Option<String>,
    message: String,
}

impl PanicSummary {
    fn from_info(info: &panic::PanicHookInfo<'_>) -> Self {
        let payload = info.payload();
        let message = if let Some(msg) = payload.downcast_ref::<&str>() {
            (*msg).to_string()
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            msg.clone()
        } else {
            "<unknown>".to_string()
        };
        Self {
            location: info
                .location()
                .map(|location| format!("{}:{}", location.file(), location.line())),
            message,
        }
    }
}

struct FirstPanic {
    summary: PanicSummary,
    at: Instant,
}

/// 프로세스의 패닉 순서와 파일 생성률. 패닉 훅에서 쓰므로 파일 I/O 동안 잠금을 잡지 않는다.
struct PanicLog {
    first: OnceLock<FirstPanic>,
    /// 지금까지 나눠 준 마지막 순번. 1번은 `first`를 채운 호출의 몫이다.
    last_sequence: AtomicU32,
    /// 상위 32비트는 첫 패닉 뒤 지난 초, 하위 32비트는 그 초에 허가한 파일 수.
    rate: AtomicU64,
}

impl PanicLog {
    const fn new() -> Self {
        Self {
            first: OnceLock::new(),
            last_sequence: AtomicU32::new(1),
            rate: AtomicU64::new(0),
        }
    }

    /// 순번을 받고 첫 패닉을 확정한다. backtrace 수집과 파일 열기보다 먼저 불러, 그 작업이
    /// 오래 걸려도 나중에 진입한 패닉이 첫 패닉으로 기록되지 않게 한다.
    fn register(&self, summary: &PanicSummary) -> (u32, &FirstPanic) {
        let mut won = false;
        let first = self.first.get_or_init(|| {
            won = true;
            FirstPanic {
                summary: summary.clone(),
                at: Instant::now(),
            }
        });
        let sequence = if won {
            1
        } else {
            self.last_sequence
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_add(1)
        };
        (sequence, first)
    }

    /// 시각이 앞선 호출이 늦게 도착하면 현재 초의 몫을 쓴다. 시계 대신 첫 패닉 뒤의 경과
    /// 시간을 받으므로 시계 역행의 영향을 받지 않는다.
    fn admit_file(&self, second: u64) -> bool {
        let second = second.min(u64::from(u32::MAX));
        self.rate
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |state| {
                if second > state >> 32 {
                    Some((second << 32) | 1)
                } else if (state & u64::from(u32::MAX)) < u64::from(REPORT_FILES_PER_SECOND) {
                    Some(state + 1)
                } else {
                    None
                }
            })
            .is_ok()
    }
}

/// 보고서 하나의 내용. 시각과 PID를 값으로 받아 시험에서 이름 충돌을 강제할 수 있다.
struct PanicReport<'a> {
    time: ReportTime,
    pid: u32,
    sequence: u32,
    /// 이 패닉이 프로세스의 첫 패닉이면 None이다.
    first: Option<&'a PanicSummary>,
    panic: &'a PanicSummary,
    display: &'a dyn Display,
    backtrace: &'a dyn Display,
}

/// 같은 시각 · PID 안에서 이름순이 순번순이 되도록 순번을 u32 최대 자릿수로 맞춘다.
fn report_file_name(time: &ReportTime, pid: u32, sequence: u32, attempt: u32) -> String {
    let timestamp = time.file_name_text();
    if attempt == 0 {
        format!("crash-{timestamp}-p{pid}-{sequence:010}.log")
    } else {
        format!("crash-{timestamp}-p{pid}-{sequence:010}-{attempt}.log")
    }
}

/// 이미 있는 보고서를 비우지 않도록 언제나 새 파일로 연다.
fn create_report_file(dir: &Path, report: &PanicReport<'_>) -> Option<(fs::File, PathBuf)> {
    for attempt in 0..REPORT_NAME_ATTEMPTS {
        let name = report_file_name(&report.time, report.pid, report.sequence, attempt);
        let path = dir.join_local(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Some((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

/// 보고서 파일을 쓰고 경로를 돌려준다. 버퍼 없이 바로 써서 심볼 해석이 오래 걸리거나 그 사이
/// 프로세스가 abort해도 앞의 위치와 메시지는 디스크에 남는다.
fn write_panic_report(dir: &Path, report: &PanicReport<'_>) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let (mut file, path) = create_report_file(dir, report)?;

    write_report_header(&mut file, "Tasty Crash Report", &report.time);

    writeln!(file, "=== Process ===").ok();
    writeln!(file, "PID: {}", report.pid).ok();
    writeln!(file, "Panic sequence: {}", report.sequence).ok();
    if let Some(first) = report.first {
        if let Some(location) = &first.location {
            writeln!(file, "First panic location: {location}").ok();
        }
        writeln!(file, "First panic message: {}", first.message).ok();
    }
    writeln!(file).ok();

    writeln!(file, "=== Panic ===").ok();
    if let Some(location) = &report.panic.location {
        writeln!(file, "Location: {location}").ok();
    }
    writeln!(file, "Message: {}", report.panic.message).ok();
    writeln!(file, "Display: {}", report.display).ok();
    writeln!(file).ok();

    writeln!(file, "=== Backtrace ===").ok();
    writeln!(file, "{}", report.backtrace).ok();

    Some(path)
}

/// 패닉 하나를 파일에 기록하고 경로를 돌려준다. 생성률 제한에 걸렸거나 쓸 수 없으면 None이고,
/// 그 패닉은 호출자의 stderr 출력에만 남는다.
fn record_panic(
    info: &panic::PanicHookInfo<'_>,
    backtrace: &Backtrace,
    summary: &PanicSummary,
    sequence: u32,
    first: &FirstPanic,
) -> Option<PathBuf> {
    let admitted = PANIC_LOG.admit_file(first.at.elapsed().as_secs());
    if sequence != 1 && !admitted {
        return None;
    }
    let dir = crash_report_dir()?;
    let report = PanicReport {
        time: ReportTime::from_system_time(tasty_utils::time::now_system()),
        pid: std::process::id(),
        sequence,
        first: (sequence != 1).then_some(&first.summary),
        panic: summary,
        display: info,
        backtrace,
    };
    write_panic_report(&dir, &report)
}

/// 새 hang 보고서의 자리. 경로를 먼저 정해 두면 같은 이름을 쓰는 부속 파일(스택 표본)을
/// 보고서를 쓰기 전에 시작할 수 있다.
#[cfg(feature = "gui")]
pub struct HangReportTarget {
    pub path: PathBuf,
    time: ReportTime,
}

/// 보고서 폴더를 만들고 이번 hang 보고서의 경로를 정한다.
#[cfg(feature = "gui")]
pub fn hang_report_target() -> Option<HangReportTarget> {
    let dir = crash_report_dir()?;
    fs::create_dir_all(&dir).ok()?;
    Some(hang_report_target_at(&dir, tasty_utils::time::now_system()))
}

/// `dir` 아래에서 `time` 에 난 hang 보고서의 자리. 폴더는 만들지 않는다.
#[cfg(feature = "gui")]
fn hang_report_target_at(dir: &Path, time: SystemTime) -> HangReportTarget {
    let time = ReportTime::from_system_time(time);
    HangReportTarget {
        path: dir.join_local(format!("hang-{}.log", time.file_name_text())),
        time,
    }
}

/// 이벤트 루프 무응답 보고서를 별도 hang 파일로 남긴다.
/// 호스트 재시작이 공유 로그를 덮어써도 보고서는 유지된다. `details`는 stall 절 뒤에 그대로 붙인다.
#[cfg(feature = "gui")]
pub fn write_hang_report(
    target: &HangReportTarget,
    site: &str,
    phase: &str,
    stuck_ms: u64,
    details: &str,
) -> Option<PathBuf> {
    let mut file = fs::File::create(&target.path).ok()?;

    write_report_header(&mut file, "Tasty Hang Report", &target.time);

    writeln!(file, "=== Stall ===").ok();
    writeln!(file, "Callback: {site}").ok();
    writeln!(file, "Render phase: {phase}").ok();
    writeln!(file, "Stuck for: {stuck_ms} ms").ok();
    write!(file, "{details}").ok();
    writeln!(file).ok();
    writeln!(
        file,
        "The event loop made no observed progress within the watchdog threshold.\n\
         Main-loop input and IPC dispatch may be delayed while it is blocked.\n\
         The render phase identifies the last recorded region; it does not establish the cause.\n\
         This watchdog records the stall and does not cancel the blocked operation."
    )
    .ok();

    Some(target.path.clone())
}

/// panic hook과 stderr·파일 로그 레이어를 설치한다. app_version은 본체 버전이다.
/// 파일은 여기서 열지 않으며 GUI/headless 호스트가 enable_host_file_log를 호출한 뒤에만 기록한다.
/// 그전 로그는 파일에 남지 않으므로 필요한 초기 진단은 stderr 또는 별도 보고서로 확인한다.
pub fn init(app_version: &'static str) {
    set_app_version(app_version);

    panic::set_hook(Box::new(|info| {
        let summary = PanicSummary::from_info(info);
        let (sequence, first) = PANIC_LOG.register(&summary);
        let backtrace = Backtrace::force_capture();

        // 파일을 먼저 쓴다. 아래 출력이 실패해 패닉하면 프로세스가 바로 abort한다.
        if let Some(path) = record_panic(info, &backtrace, &summary, sequence, first) {
            eprintln!("Tasty crashed! Report saved to: {}", path.display());
        }

        eprintln!("panic: {info}");
        eprintln!("{backtrace}");
    }));

    init_tracing();
}

/// 본체 버전을 한 번 저장한다. 이후 호출은 처음 값을 유지한다.
fn set_app_version(version: &'static str) {
    if APP_VERSION.set(version).is_err() {
        tracing::debug!(
            ignored = version,
            kept = app_version(),
            "crash report version already set; keeping the first value"
        );
    }
}

fn make_env_filter() -> EnvFilter {
    EnvFilter::try_from_env("TASTY_LOG").unwrap_or_else(|_| {
        EnvFilter::new("warn,wgpu_hal=error,wgpu_core=error,naga=error,egui_winit::clipboard=off")
    })
}

/// 파일 로그 싱크. host 프로세스가 [`enable_host_file_log`] 로 열어 넣기 전까지 비어
/// 있고, 그동안 파일 레이어가 만든 출력은 버려진다.
static LOG_FILE: OnceLock<Mutex<fs::File>> = OnceLock::new();

/// 파일 레이어의 writer 팩토리. `LOG_FILE` 이 채워진 프로세스에서만 실제로 쓴다.
struct HostLogWriter;

/// 이벤트 한 건을 쓰는 동안 파일 락을 잡는다 — `Mutex<File>` 의 기본 `MakeWriter` 구현과
/// 같은 원자성(한 줄이 다른 줄 사이에 끼어들지 않는다). 파일이 없으면 조용히 버린다.
enum HostLogSink {
    File(MutexGuard<'static, fs::File>),
    Discard,
}

impl io::Write for HostLogSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.write(buf),
            Self::Discard => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::File(file) => file.flush(),
            Self::Discard => Ok(()),
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for HostLogWriter {
    type Writer = HostLogSink;

    fn make_writer(&'a self) -> Self::Writer {
        match LOG_FILE.get().map(Mutex::lock) {
            Some(Ok(guard)) => HostLogSink::File(guard),
            // 아직 안 열렸거나(= CLI 프로세스), 쓰는 도중 다른 스레드가 panic 해 poison
            // 된 경우. 로그 한 줄 때문에 여기서 다시 panic 하지 않는다.
            Some(Err(_)) | None => HostLogSink::Discard,
        }
    }
}

/// 파일 로그 파일명. dev 와 release 는 필터가 달라 파일도 나눈다.
fn log_file_name() -> &'static str {
    if cfg!(debug_assertions) {
        "debug-dev.log"
    } else {
        "debug.log"
    }
}

/// stderr의 TASTY_LOG와 독립된 파일 필터. debug 빌드는 debug, release는 warn 이상이다.
fn file_env_filter() -> EnvFilter {
    if cfg!(debug_assertions) {
        EnvFilter::new("debug,wgpu_hal=warn,wgpu_core=warn,naga=warn")
    } else {
        EnvFilter::new("warn,wgpu_hal=warn,wgpu_core=warn,naga=warn")
    }
}

/// stderr와 파일 레이어를 설치한다. 파일 출력은 enable_host_file_log 이후에만 시작한다.
fn init_tracing() {
    use tracing_subscriber::util::SubscriberInitExt;

    // stdout은 CLI 결과용이므로 진단을 stderr에 보낸다.
    log_subscriber(
        std::io::stderr,
        make_env_filter(),
        HostLogWriter,
        file_env_filter(),
    )
    .init();
}

/// 수준만 묻는 `tracing::enabled!`에는 항상 켜졌다고 답하는 EnvFilter. 레이어별 필터는 끈 결과를 스레드에
/// 남겼다가 이어지는 이벤트가 지우는데, 수준 확인에는 이어지는 이벤트가 없다. 다음 이벤트가 모든 필터를
/// 조건 없이 통과하면 필터를 다시 묻지 않으므로, 남은 결과 때문에 그 한 줄이 이 레이어에서 빠진다.
/// 어느 레이어도 받지 않는 수준은 `callsite_enabled`에서 먼저 걸러지므로 `enabled!`의 답은 그대로다. 다만
/// span 조건을 쓴 TASTY_LOG에서는 받는 레이어가 없는 수준에도 참일 수 있다.
struct LevelCheckFilter(EnvFilter);

impl<S> Filter<S> for LevelCheckFilter {
    fn enabled(&self, meta: &Metadata<'_>, ctx: &Context<'_, S>) -> bool {
        let level_check = !meta.is_event() && !meta.is_span();
        level_check || Filter::<S>::enabled(&self.0, meta, ctx)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        Filter::<S>::callsite_enabled(&self.0, meta)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Filter::<S>::max_level_hint(&self.0)
    }

    fn event_enabled(&self, event: &tracing::Event<'_>, ctx: &Context<'_, S>) -> bool {
        Filter::<S>::event_enabled(&self.0, event, ctx)
    }

    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        Filter::<S>::on_new_span(&self.0, attrs, id, ctx);
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
        Filter::<S>::on_record(&self.0, id, values, ctx);
    }

    fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
        Filter::<S>::on_enter(&self.0, id, ctx);
    }

    fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
        Filter::<S>::on_exit(&self.0, id, ctx);
    }

    fn on_close(&self, id: span::Id, ctx: Context<'_, S>) {
        Filter::<S>::on_close(&self.0, id, ctx);
    }
}

/// 필터가 서로 다른 stderr·파일 레이어를 쌓는다.
fn log_subscriber<E, F>(
    stderr: E,
    stderr_filter: EnvFilter,
    file: F,
    file_filter: EnvFilter,
) -> impl tracing::Subscriber + Send + Sync
where
    E: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
    F: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt;

    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(stderr)
        .with_filter(LevelCheckFilter(stderr_filter));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(file)
        .with_ansi(false)
        .with_filter(LevelCheckFilter(file_filter));

    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
}

/// GUI/headless 호스트의 파일 로그를 연다. CLI는 호출하지 않아야 호스트 로그를 덮어쓰지 않는다.
/// 순차 재호출은 파일을 열기 전에 거절한다. 열기에 실패하면 stderr만 사용한다.
/// 동시 호출을 직렬화하는 API는 아니므로 호스트 시작 경로에서 한 번 호출한다.
pub fn enable_host_file_log() {
    if let Some(reason) = install_host_log_file() {
        tracing::warn!("{reason}");
    }
}

/// 파일을 열어 [`LOG_FILE`] 에 넣는다. 로그로 남길 사유가 있으면 문자열로 돌려준다 —
/// `open_host_log_file` 과 같은 방식으로, warn 호출을 호출자 한 곳에 모은다.
fn install_host_log_file() -> Option<String> {
    // 파일을 열기 전에 판정한다 — 순서를 뒤집으면 재호출이 파일을 잘라먹는다(위 참조).
    if LOG_FILE.get().is_some() {
        return Some("file logging already enabled; ignoring repeat call".to_string());
    }
    let file = match open_host_log_file() {
        Ok(file) => file,
        Err(reason) => return Some(format!("file logging disabled: {reason}")),
    };
    if LOG_FILE.set(Mutex::new(file)).is_err() {
        // 위 검사와 이 사이에 다른 스레드가 먼저 넣은 경우(정상 부팅 경로에는 없지만
        // `pub` 이라 배제할 수 없다). 우리가 연 핸들은 그대로 버려진다.
        return Some("file logging enabled concurrently; dropping this handle".to_string());
    }
    None
}

/// 로그 파일을 연다(truncate). 실패 사유는 문자열로 올려보내 로그를 호출자 한 곳에서만
/// 남긴다 — 실패해도 stderr-only 로 도는 것이 정상 폴백이라 에러 타입까진 필요 없다.
fn open_host_log_file() -> Result<fs::File, String> {
    let dir = tasty_home().ok_or_else(|| "could not resolve tasty home".to_string())?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create log dir {}: {e}", dir.display()))?;
    let path = dir.join_local(log_file_name());
    fs::File::create(&path).map_err(|e| format!("cannot open log file {}: {e}", path.display()))
}

// =============================================================================
// Debug-only: error loop detection
// =============================================================================

#[cfg(all(feature = "gui", debug_assertions))]
pub mod error_loop {
    use std::sync::atomic::AtomicBool;
    use std::sync::{LazyLock, Mutex};
    use std::time::Instant;

    const WINDOW_SECS: u64 = 1;
    const THRESHOLD: usize = 100;

    /// 카운터·시각·문자열만 담는 락의 poison을 복구하고 한 번 보고한다.
    /// 복구를 포기하면 오류 반복 감지가 꺼진다. 임계 패닉은 락을 놓은 뒤 발생한다.
    static DETECTOR_POISONED: AtomicBool = AtomicBool::new(false);
    const DETECTOR_WHAT: &str = "error-loop detector";

    struct Inner {
        count: usize,
        window_start: Instant,
        last_msg: String,
    }

    pub struct ErrorLoopDetector {
        inner: Mutex<Inner>,
    }

    impl Default for ErrorLoopDetector {
        fn default() -> Self {
            Self::new()
        }
    }

    impl ErrorLoopDetector {
        pub fn new() -> Self {
            Self {
                inner: Mutex::new(Inner {
                    count: 0,
                    window_start: Instant::now(),
                    last_msg: String::new(),
                }),
            }
        }

        /// 같은 메시지가 WINDOW_SECS 안에 THRESHOLD회에 도달하면 패닉으로 보고서를 남긴다.
        pub fn record(&self, msg: &str) {
            let mut inner = tasty_utils::poison::recover_mutex(
                self.inner.lock(),
                DETECTOR_WHAT,
                &DETECTOR_POISONED,
            );

            let now = Instant::now();
            let elapsed = now.duration_since(inner.window_start).as_secs();

            if elapsed >= WINDOW_SECS || inner.last_msg != msg {
                inner.count = 1;
                inner.window_start = now;
                inner.last_msg = msg.to_string();
                return;
            }

            inner.count += 1;

            if inner.count >= THRESHOLD {
                let count = inner.count;
                let last_msg = inner.last_msg.clone();
                drop(inner);
                panic!(
                    "Error loop detected! The following error repeated {count} times in {WINDOW_SECS}s:\n{last_msg}"
                );
            }
        }
    }

    /// Global error loop detector instance.
    static DETECTOR: LazyLock<ErrorLoopDetector> = LazyLock::new(ErrorLoopDetector::new);

    /// 반복 오류를 기록한다. 같은 메시지가 감지 창 안에서 임계 횟수에 도달하면 패닉한다.
    pub fn record_error(msg: &str) {
        DETECTOR.record(msg);
    }
}

#[cfg(all(feature = "gui", debug_assertions))]
pub use error_loop::record_error;

/// Record an error for loop detection (debug builds only, no-op in release).
#[cfg(all(feature = "gui", not(debug_assertions)))]
#[inline(always)]
pub fn record_error(_msg: &str) {}

#[cfg(test)]
#[path = "crash_report/tests/panic_chain_tests.rs"]
mod panic_chain_tests;

#[cfg(test)]
#[path = "crash_report/tests/level_check_tests.rs"]
mod level_check_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// 시험이 넣는 버전. `APP_VERSION` 은 프로세스 전역 `OnceLock` 이라 한 번만 들어가므로,
    /// 이 모듈의 모든 시험이 **같은 값**을 넣는다 — 어느 시험이 먼저 돌든 결과가 같다.
    /// 이 크레이트의 버전(`CARGO_PKG_VERSION`)과 일부러 다른 값이다.
    const TEST_VERSION: &str = "9.8.7-crash-report-test";

    fn with_test_version() {
        set_app_version(TEST_VERSION);
        assert_eq!(
            app_version(),
            TEST_VERSION,
            "이 모듈 밖에서 다른 값이 먼저 들어갔다 — 전역 OnceLock 을 쓰는 시험이 늘었다"
        );
    }

    /// 머리의 `Version:` 은 [`init`] 이 받은 본체 버전이다 — 이 크레이트 자신의 버전이
    /// 아니다. crash · hang 두 보고서가 이 함수를 공유하므로 headless 조합에서도 잰다.
    #[test]
    fn the_report_header_carries_the_version_given_to_init() {
        with_test_version();
        let mut out = Vec::new();
        write_report_header(&mut out, "Tasty Crash Report", &FIXED_TIME);
        let text = String::from_utf8(out).expect("utf-8");
        assert!(
            text.lines()
                .any(|l| l == format!("Version: {TEST_VERSION}")),
            "머리에 넘긴 버전이 없다:\n{text}"
        );
        assert_ne!(TEST_VERSION, env!("CARGO_PKG_VERSION"));
    }

    fn summary(location: &str, message: &str) -> PanicSummary {
        PanicSummary {
            location: Some(location.to_string()),
            message: message.to_string(),
        }
    }

    /// 2026-11-09T01:02:03Z
    const FIXED_TIME: ReportTime = ReportTime {
        year: 2026,
        month: 11,
        day: 9,
        hour: 1,
        minute: 2,
        second: 3,
    };
    const FIXED_PID: u32 = 4242;

    fn write_fixed(dir: &Path, sequence: u32, panic: &PanicSummary) -> Option<PathBuf> {
        write_panic_report(
            dir,
            &PanicReport {
                time: FIXED_TIME,
                pid: FIXED_PID,
                sequence,
                first: None,
                panic,
                display: &"display text",
                backtrace: &"   0: frame",
            },
        )
    }

    /// 같은 시각 · PID · 순번이 다시 나오는 경우다(PID 재사용, 시계 역행). 초 경계에 기대지 않는다.
    #[test]
    fn a_name_collision_leaves_the_existing_report_byte_for_byte() {
        let dir = tempfile::tempdir().expect("temp dir");
        let earlier_panic = summary("a.rs:1", "earlier");
        let earlier = write_fixed(dir.path(), 1, &earlier_panic).expect("first report");
        let earlier_bytes = fs::read(&earlier).expect("read first report");

        let later_panic = summary("b.rs:2", "later");
        let later = write_fixed(dir.path(), 1, &later_panic).expect("second report");

        assert_ne!(earlier, later);
        assert_eq!(fs::read(&earlier).expect("reread"), earlier_bytes);
        let later_text = fs::read_to_string(&later).expect("read second report");
        assert!(later_text.contains("Message: later"), "{later_text}");
    }

    #[test]
    fn running_out_of_names_writes_nothing_and_keeps_every_report() {
        let dir = tempfile::tempdir().expect("temp dir");
        for attempt in 0..REPORT_NAME_ATTEMPTS {
            let name = report_file_name(&FIXED_TIME, FIXED_PID, 1, attempt);
            fs::write(dir.path().join_local(name), "kept").expect("seed report");
        }
        let panic = summary("a.rs:1", "no room");
        assert_eq!(write_fixed(dir.path(), 1, &panic), None);
        for entry in fs::read_dir(dir.path()).expect("read dir") {
            let path = entry.expect("entry").path();
            assert_eq!(fs::read_to_string(path).expect("read"), "kept");
        }
    }

    #[test]
    fn report_names_keep_the_pattern_and_sort_by_sequence() {
        let sequences = [1, 2, 9, 10, 99, 100, 1000, 65_536, u32::MAX];
        let names: Vec<String> = sequences
            .iter()
            .map(|sequence| report_file_name(&FIXED_TIME, FIXED_PID, *sequence, 0))
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);

        // 같은 초에 패닉한 프로세스들의 파일을 PID로 구별한다.
        assert!(
            names[0].contains(&format!("-p{FIXED_PID}-")),
            "{}",
            names[0]
        );
        assert_ne!(names[0], report_file_name(&FIXED_TIME, FIXED_PID + 1, 1, 0));

        let collided = report_file_name(&FIXED_TIME, FIXED_PID, 1, 3);
        for name in names.iter().chain([&collided]) {
            assert!(name.starts_with("crash-"), "{name}");
            assert!(name.ends_with(".log"), "{name}");
            assert!(
                !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']),
                "{name}"
            );
        }
    }

    /// 패닉이 1번인 프로세스의 보고서는 원래 절을 유지하고 뒤 패닉 안내가 없다.
    #[test]
    fn a_single_panic_report_has_every_section_and_no_first_panic_lines() {
        with_test_version();
        let dir = tempfile::tempdir().expect("temp dir");
        let panic = summary("src/a.rs:7", "only panic");
        let path = write_fixed(dir.path(), 1, &panic).expect("report");
        let text = fs::read_to_string(path).expect("read report");
        for line in [
            "=== Tasty Crash Report ===",
            "Timestamp: 2026-11-09T01:02:03Z",
            "PID: 4242",
            "Panic sequence: 1",
            "=== Panic ===",
            "Location: src/a.rs:7",
            "Message: only panic",
            "Display: display text",
            "=== Backtrace ===",
            "   0: frame",
        ] {
            assert!(
                text.lines().any(|l| l == line),
                "{line} is missing:\n{text}"
            );
        }
        assert!(text.lines().any(|l| l.starts_with("Version: ")), "{text}");
        assert!(text.lines().any(|l| l.starts_with("OS: ")), "{text}");
        assert!(!text.contains("First panic"), "{text}");
    }

    /// [`FIXED_TIME`] 과 같은 순간(2026-11-09T01:02:03Z)의 unix 초.
    const FIXED_UNIX_SECONDS: u64 = 1_794_186_123;

    fn at_unix(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds)
    }

    /// 파일 이름에 들어가는 시각 글자.
    fn file_name_stamp(time: SystemTime) -> String {
        ReportTime::from_system_time(time).file_name_text()
    }

    fn file_name_of(path: &Path) -> &str {
        path.file_name()
            .and_then(|name| name.to_str())
            .expect("utf-8 file name")
    }

    #[test]
    fn the_file_name_stamp_of_a_given_instant_is_utc_seconds_with_dashes_and_z() {
        assert_eq!(
            file_name_stamp(at_unix(FIXED_UNIX_SECONDS)),
            "2026-11-09T01-02-03Z"
        );
        // 윤년의 2월 29일 마지막 초와 그다음 초.
        assert_eq!(
            file_name_stamp(at_unix(1_709_251_199)),
            "2024-02-29T23-59-59Z"
        );
        assert_eq!(
            file_name_stamp(at_unix(1_709_251_200)),
            "2024-03-01T00-00-00Z"
        );
        assert_eq!(
            file_name_stamp(SystemTime::UNIX_EPOCH),
            "1970-01-01T00-00-00Z"
        );
    }

    /// 한 순간에서 나온 파일 이름용 글자와 본문용 글자는 시 · 분 · 초 구분자만 다르다.
    #[test]
    fn one_instant_gives_the_file_name_text_and_the_body_text() {
        for (seconds, file_name, body) in [
            (
                FIXED_UNIX_SECONDS,
                "2026-11-09T01-02-03Z",
                "2026-11-09T01:02:03Z",
            ),
            (
                1_709_251_199,
                "2024-02-29T23-59-59Z",
                "2024-02-29T23:59:59Z",
            ),
            (
                1_709_251_200,
                "2024-03-01T00-00-00Z",
                "2024-03-01T00:00:00Z",
            ),
            (0, "1970-01-01T00-00-00Z", "1970-01-01T00:00:00Z"),
        ] {
            let time = ReportTime::from_system_time(at_unix(seconds));
            assert_eq!(time.file_name_text(), file_name, "{seconds}");
            assert_eq!(time.body_text(), body, "{seconds}");
        }
        let fixed = ReportTime::from_system_time(at_unix(FIXED_UNIX_SECONDS));
        assert_eq!(fixed.file_name_text(), FIXED_TIME.file_name_text());
        assert_eq!(fixed.body_text(), FIXED_TIME.body_text());
    }

    /// 실제로 만든 파일의 이름 전체다. 같은 시각 · PID · 순번이 다시 나오면 끝에 시도 번호가 붙는다.
    #[test]
    fn written_crash_reports_get_these_exact_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        let panic = summary("a.rs:1", "named");
        let first = write_fixed(dir.path(), 1, &panic).expect("first report");
        assert_eq!(
            file_name_of(&first),
            "crash-2026-11-09T01-02-03Z-p4242-0000000001.log"
        );
        let second = write_fixed(dir.path(), 1, &panic).expect("second report");
        assert_eq!(
            file_name_of(&second),
            "crash-2026-11-09T01-02-03Z-p4242-0000000001-1.log"
        );
        let third = write_fixed(dir.path(), 1, &panic).expect("third report");
        assert_eq!(
            file_name_of(&third),
            "crash-2026-11-09T01-02-03Z-p4242-0000000001-2.log"
        );
    }

    /// hang 보고서와 그 경로에서 파생하는 스택 표본의 이름이다. 제품 함수가 돌려준 경로를 본다.
    #[cfg(feature = "gui")]
    #[test]
    fn the_hang_report_path_is_named_by_the_time_of_the_call() {
        let home = tasty_test_support::TastyHomeGuard::new();
        let before = tasty_utils::time::now_system();
        let target = hang_report_target().expect("hang report 자리");
        let after = tasty_utils::time::now_system();

        assert_eq!(
            target.path.parent(),
            Some(home.path().join_local("crash-reports").as_path())
        );
        let name = file_name_of(&target.path).to_string();
        let stamp = name
            .strip_prefix("hang-")
            .and_then(|rest| rest.strip_suffix(".log"))
            .unwrap_or_else(|| panic!("{name}"));
        // 호출이 초 경계를 넘을 수 있으므로 앞뒤에 읽은 두 시각의 글자 사이에 있는지 본다.
        let (low, high) = (file_name_stamp(before), file_name_stamp(after));
        assert_eq!(stamp.len(), low.len(), "{name}");
        assert!(
            low.as_str() <= stamp && stamp <= high.as_str(),
            "{low} <= {stamp} <= {high}"
        );

        let sample = target.path.with_extension("sample.txt");
        assert_eq!(file_name_of(&sample), format!("hang-{stamp}.sample.txt"));
    }

    /// 정한 시각으로 만든 hang 보고서의 이름 · 표본 이름과 실제로 쓴 본문의 시각 줄이다.
    #[cfg(feature = "gui")]
    #[test]
    fn a_hang_report_of_a_given_instant_has_this_name_and_timestamp_line() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = hang_report_target_at(dir.path(), at_unix(FIXED_UNIX_SECONDS));
        assert_eq!(
            target.path,
            dir.path().join_local("hang-2026-11-09T01-02-03Z.log")
        );
        assert_eq!(
            file_name_of(&target.path.with_extension("sample.txt")),
            "hang-2026-11-09T01-02-03Z.sample.txt"
        );

        let path = write_hang_report(&target, "redraw", "present", 5000, "").expect("hang report");
        assert_eq!(path, target.path);
        let text = fs::read_to_string(&path).expect("read hang report");
        assert!(
            text.lines().any(|l| l == "Timestamp: 2026-11-09T01:02:03Z"),
            "{text}"
        );
    }

    #[test]
    fn the_file_rate_admits_a_fatal_chain_and_resets_each_second() {
        let log = PanicLog::new();
        for _ in 0..3 {
            assert!(log.admit_file(0), "a fatal chain has to fit in one second");
        }
        let limit = REPORT_FILES_PER_SECOND - 3;
        for _ in 0..limit {
            assert!(log.admit_file(0));
        }
        assert!(!log.admit_file(0));
        assert!(log.admit_file(1), "the next second starts a new count");
        // 앞선 초를 들고 늦게 도착한 호출은 현재 초의 몫을 쓴다.
        for _ in 1..REPORT_FILES_PER_SECOND {
            assert!(log.admit_file(0));
        }
        assert!(!log.admit_file(1));
        assert!(
            log.admit_file(u64::MAX),
            "a huge elapsed time must not wrap"
        );
    }

    #[test]
    fn registering_from_many_threads_gives_one_first_panic_and_unique_sequences() {
        let log = PanicLog::new();
        let start = std::sync::Barrier::new(16);
        let results: Vec<(u32, String)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..16)
                .map(|i| {
                    let (log, start) = (&log, &start);
                    scope.spawn(move || {
                        start.wait();
                        let own = summary("a.rs:1", &format!("panic-{i}"));
                        let (sequence, first) = log.register(&own);
                        (sequence, first.summary.message.clone())
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("thread"))
                .collect()
        });

        let mut sequences: Vec<u32> = results.iter().map(|(sequence, _)| *sequence).collect();
        sequences.sort_unstable();
        assert_eq!(sequences, (1..=16).collect::<Vec<u32>>());
        assert!(results.iter().all(|(_, first)| *first == results[0].1));
    }

    /// hang 보고서 파일을 격리 홈에 실제로 쓰고 머리를 읽는다.
    #[cfg(feature = "gui")]
    #[test]
    fn a_hang_report_written_under_tasty_home_carries_the_version_given_to_init() {
        with_test_version();
        let home = tasty_test_support::TastyHomeGuard::new();
        let target = hang_report_target().expect("hang report 자리");
        let path = write_hang_report(&target, "redraw", "present", 5000, "Extra: 1\n")
            .expect("hang report 가 써져야 한다");
        assert!(path.starts_with(home.path().join_local("crash-reports")));
        let text = fs::read_to_string(&path).expect("read hang report");
        assert!(text.starts_with("=== Tasty Hang Report ==="));
        // 본문의 시각 줄은 파일 이름의 시각과 같은 순간이고 날짜의 `-` 와 끝의 `Z` 가 남는다.
        let name = file_name_of(&path);
        let (date, time) = name
            .strip_prefix("hang-")
            .and_then(|rest| rest.strip_suffix("Z.log"))
            .and_then(|stamp| stamp.split_once('T'))
            .unwrap_or_else(|| panic!("{name}"));
        let timestamp_line = format!("Timestamp: {date}T{}Z", time.replace('-', ":"));
        assert!(text.lines().any(|l| l == timestamp_line), "{text}");
        assert_eq!(date.matches('-').count(), 2, "{name}");
        assert!(
            text.lines()
                .any(|l| l == format!("Version: {TEST_VERSION}")),
            "hang 보고서 머리에 넘긴 버전이 없다:\n{text}"
        );
        assert!(
            text.contains("Stuck for: 5000 ms\nExtra: 1\n\nThe event loop"),
            "stall 절 뒤에 details 가 그대로 붙어야 한다:\n{text}"
        );
    }
}
