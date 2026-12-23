//! 풀 관리자의 배정·소유 이전·대기·반납·삭제 판정. 스크립트를 쓰는 시험은 셸 명령을 쓰므로 Unix 에서만
//! 실행한다.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_agent::platform::process_start::start_time;
use tasty_agent::pool::{PoolDefError, def_path};

use super::fixture::surface;
use super::*;

const SETTLE: Duration = Duration::from_secs(30);

struct Fixture {
    dir: tempfile::TempDir,
    pools: PoolManager,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("a temp dir");
    let pools = PoolManager::new();
    pools.set_dir(dir.path().to_path_buf());
    Fixture { dir, pools }
}

/// 풀이 쓰는 시각. [`ManualTime::advance`] 로만 움직이므로, 시험이 늦게 돌아도 사용 시간이 저절로 다하지 않는다.
#[derive(Clone)]
struct ManualTime {
    clock: crate::runner_host::HoldingClock,
    now: Arc<std::sync::atomic::AtomicU64>,
}

impl ManualTime {
    fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// 같은 시각을 쓰는 새 관리자. 다시 뜬 호스트다.
    fn manager(&self, dir: &std::path::Path) -> PoolManager {
        let pools = PoolManager::new();
        pools.set_clock(self.clock.clone());
        pools.set_dir(dir.to_path_buf());
        pools
    }
}

/// 시각을 시험이 움직이는 풀.
fn timed_fixture() -> (Fixture, ManualTime) {
    let start = crate::runner_host::now_ms();
    let (clock, now) = crate::runner_host::HoldingClock::manual(start);
    let time = ManualTime { clock, now };
    let dir = tempfile::tempdir().expect("a temp dir");
    let pools = time.manager(dir.path());
    (Fixture { dir, pools }, time)
}

fn stop() -> Arc<ScriptStop> {
    Arc::new(ScriptStop::new())
}

/// 이 시험 프로세스를 주인으로 하는 터미널. `alive` 가 거짓이면 시작 시각을 틀리게 적어 끝난 프로세스로
/// 보이게 한다.
fn process_owner(alive: bool) -> TerminalOwner {
    let pid = std::process::id();
    let started = start_time(pid).expect("this process's start time");
    TerminalOwner {
        pid: Some(pid),
        started_at: Some(if alive { started } else { started + 1 }),
        ..Default::default()
    }
}

impl Fixture {
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "only the tests that run shell scripts use it")
    )]
    fn define(&self, def: Value) {
        let name = def["name"].as_str().expect("a pool name").to_string();
        std::fs::write(def_path(self.dir.path(), &name), def.to_string()).expect("a definition");
    }

    fn slots(&self, name: &str, count: u32) {
        fixture::define_slots(&self.pools, self.dir.path(), name, count);
    }

    fn take(&self, pool: &str, owner: &Owner) -> Result<PoolElement, AcquireError> {
        self.pools.acquire(pool, owner, None, None, None, &stop())
    }

    fn view(&self, pool: &str) -> PoolView {
        self.pools
            .list(Some(pool))
            .expect("a pool list")
            .into_iter()
            .next()
            .expect("the pool in the list")
    }

    fn states(&self, pool: &str) -> Vec<(String, ElementState)> {
        let view = self.view(pool);
        view.elements.into_iter().map(|m| (m.id, m.state)).collect()
    }

    fn wait_queued(&self, pool: &str, count: usize) {
        let deadline = std::time::Instant::now() + SETTLE;
        while self.view(pool).waiting < count {
            assert!(
                std::time::Instant::now() < deadline,
                "{count} requests not queued"
            );
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_listed_pool_hands_out_each_element_once_and_only_its_owner_returns_it() {
    let f = fixture();
    f.slots("slots", 2);
    let (a, b, c) = (surface(1), surface(2), surface(3));
    let first = f.take("slots", &a).expect("the first element");
    let second = f.take("slots", &b).expect("the second element");
    assert_ne!(first.id, second.id);
    assert_eq!(first.value, json!(format!("/slots/{}", first.id)));
    assert_eq!(f.take("slots", &c), Err(AcquireError::Unavailable));

    // 다른 주인은 반납할 수 없다.
    assert_eq!(f.pools.release("slots", &first.id, &b), Err(NotHeld));
    assert_eq!(f.pools.release("slots", &first.id, &a), Ok(()));
    assert_eq!(f.pools.release("slots", &first.id, &a), Err(NotHeld));
    assert_eq!(
        f.take("slots", &c).expect("the returned element").id,
        first.id
    );
}

#[test]
fn a_missing_definition_is_reported_as_such() {
    let f = fixture();
    assert_eq!(
        f.take("nope", &surface(1)),
        Err(AcquireError::Definition(PoolDefError::NotFound(
            "nope".into()
        )))
    );
}

#[test]
fn the_terminal_release_returns_a_terminal_element_but_never_a_task_element() {
    let f = fixture();
    f.slots("slots", 2);
    let by_terminal = f.take("slots", &surface(1)).expect("an element");
    let by_task = f
        .take("slots", &Owner::task(1, "t-1", "wt"))
        .expect("an element");
    assert_eq!(
        f.pools.release_terminal("slots", &by_task.id),
        Err(NotReleased::NotHeld),
        "task 가 쥔 요소는 task 가 끝나야 풀린다"
    );
    assert_eq!(f.pools.release_terminal("slots", &by_terminal.id), Ok(()));
    assert_eq!(
        fixture::holders(&f.pools, "slots"),
        ["t-1"],
        "task 의 배정만 남는다"
    );
}

#[test]
fn a_terminal_element_comes_back_when_its_surface_closes_its_process_ends_or_its_time_runs_out() {
    let f = fixture();
    f.slots("slots", 4);
    let on_surface = f.take("slots", &surface(7)).expect("an element");
    let other_surface = f.take("slots", &surface(8)).expect("an element");
    let dead = f
        .take("slots", &Owner::Terminal(process_owner(false)))
        .expect("an element");
    let expired = Owner::Terminal(TerminalOwner {
        expires_at_ms: Some(crate::runner_host::now_ms().saturating_sub(1)),
        ..process_owner(true)
    });
    let timed = f.take("slots", &expired).expect("an element");

    f.pools.surface_closed(7);
    f.pools.reap();
    assert!(f.pools.wait_settled(SETTLE));
    let states = f.states("slots");
    let state_of = |id: &str| states.iter().find(|(e, _)| e == id).expect("listed").1;
    assert_eq!(state_of(&on_surface.id), ElementState::Free);
    assert_eq!(state_of(&dead.id), ElementState::Free);
    assert_eq!(state_of(&timed.id), ElementState::Free);
    assert_eq!(
        state_of(&other_surface.id),
        ElementState::Assigned,
        "열려 있는 surface 의 배정은 그대로다"
    );
}

#[test]
fn a_live_process_keeps_its_element_through_a_reap() {
    let f = fixture();
    f.slots("slots", 1);
    let owner = Owner::Terminal(TerminalOwner {
        expires_at_ms: Some(crate::runner_host::now_ms() + 3_600_000),
        ..process_owner(true)
    });
    f.take("slots", &owner).expect("the element");
    f.pools.reap();
    assert_eq!(f.states("slots")[0].1, ElementState::Assigned);
}

#[test]
fn an_element_moves_to_another_owner_only_from_the_owner_that_holds_it() {
    let f = fixture();
    f.slots("slots", 1);
    let build = Owner::task(1, "build", "wt");
    let clean = Owner::task(1, "clean", "wt");
    let element = f.take("slots", &build).expect("the element");

    assert!(
        !done(
            &f.pools
                .try_transfer("slots", &element.id, &clean, build.clone())
        ),
        "쥐지 않은 주인에게서는 옮기지 않는다"
    );
    assert!(done(&f.pools.try_transfer(
        "slots",
        &element.id,
        &build,
        clean.clone()
    )));
    // 옮긴 뒤에는 새 주인 하나에만 이어진다.
    assert!(f.pools.held_by_tasks(Some((1, "build"))).is_empty());
    let held = f.pools.held_by_tasks(Some((1, "clean")));
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].slot.as_str(), &held[0].element), ("wt", &element));
    assert_eq!(f.pools.held_by_tasks(None).len(), 1);
    assert_eq!(f.pools.release("slots", &element.id, &build), Err(NotHeld));

    assert_eq!(
        f.pools.release_task(1, "clean"),
        [("slots".to_string(), element.id.clone())]
    );
    assert!(f.pools.held_by_tasks(None).is_empty());
    assert_eq!(f.states("slots")[0].1, ElementState::Free);
}

#[test]
fn a_task_takes_over_an_element_a_terminal_holds_and_the_terminal_no_longer_returns_it() {
    let f = fixture();
    f.slots("slots", 2);
    let held = f.take("slots", &surface(3)).expect("an element");
    assert!(f.pools.terminal_owner_of("slots", &held.id).is_some());
    let to = |task: &str| Owner::task(1, task, "wt");
    assert_eq!(
        f.pools.take_given("slots", &held.id, to("t-1")),
        Moved::Done(held.clone())
    );
    assert!(f.pools.terminal_owner_of("slots", &held.id).is_none());
    // 이미 task 의 것이면 다시 옮기지 않는다.
    assert_eq!(
        f.pools.take_given("slots", &held.id, to("t-2")),
        Moved::NotHeld
    );
    // surface 가 닫혀도 task 로 넘어간 요소는 그대로다.
    f.pools.surface_closed(3);
    assert_eq!(fixture::holders(&f.pools, "slots"), ["t-1"]);
}

#[test]
fn waiting_terminal_requests_are_served_in_the_order_they_arrived() {
    let f = fixture();
    f.slots("slots", 1);
    let holder = surface(1);
    let held = f.take("slots", &holder).expect("the element");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut threads = Vec::new();
    // 번호는 도착한 자리에서 받는다. 스레드가 늦게 떠도 순서는 번호를 따른다.
    let tickets: Vec<(u32, u64)> = [10u32, 11, 12]
        .into_iter()
        .map(|id| (id, f.pools.enqueue("slots")))
        .collect();
    for (id, ticket) in tickets.into_iter().rev() {
        let (pools, tx) = (f.pools.clone(), tx.clone());
        threads.push(std::thread::spawn(move || {
            let owner = surface(id);
            let got = pools.acquire("slots", &owner, None, Some(ticket), None, &stop());
            tx.send((id, got.is_ok())).expect("the test receiver");
            // 다음 대기자가 받도록 바로 돌려준다.
            if let Ok(element) = got {
                pools
                    .release("slots", &element.id, &owner)
                    .expect("its own element");
            }
        }));
    }
    assert_eq!(f.view("slots").waiting, 3);
    f.pools
        .release("slots", &held.id, &holder)
        .expect("the element");
    let order: Vec<u32> = (0..3)
        .map(|_| rx.recv_timeout(SETTLE).expect("a served request").0)
        .collect();
    assert_eq!(order, [10, 11, 12]);
    for thread in threads {
        thread.join().expect("a waiter thread");
    }
    assert_eq!(f.view("slots").waiting, 0);
}

#[test]
fn a_terminal_request_that_does_not_wait_stays_behind_the_waiting_ones_and_a_task_does_not() {
    let f = fixture();
    f.slots("slots", 1);
    let holder = surface(1);
    let held = f.take("slots", &holder).expect("the element");
    let ticket = f.pools.enqueue("slots");
    let (pools, flag) = (f.pools.clone(), stop());
    let waiting = std::thread::spawn(move || {
        pools.acquire("slots", &surface(2), None, Some(ticket), None, &flag)
    });
    f.wait_queued("slots", 1);
    f.pools
        .release("slots", &held.id, &holder)
        .expect("the element");
    let got = waiting
        .join()
        .expect("the waiter thread")
        .expect("the element");

    // 다시 줄을 세운 뒤: 기다리지 않는 터미널 요청은 빈 요소가 있어도 줄 앞에서 가져가지 않는다.
    let ticket = f.pools.enqueue("slots");
    f.pools
        .release("slots", &got.id, &surface(2))
        .expect("the element");
    assert_eq!(f.take("slots", &surface(3)), Err(AcquireError::Unavailable));
    // task 는 그 줄에 서지 않는다.
    let task = Owner::task(1, "t-1", "wt");
    let by_task = f.take("slots", &task).expect("the free element");
    // 줄에 선 요청은 중단되면 끝난다.
    let cancelled = stop();
    cancelled.cancel();
    assert_eq!(
        f.pools
            .acquire("slots", &surface(4), None, Some(ticket), None, &cancelled),
        Err(AcquireError::Cancelled)
    );
    assert_eq!(f.view("slots").waiting, 0);
    f.pools
        .release("slots", &by_task.id, &task)
        .expect("the element");
}

#[test]
fn a_waiting_request_gives_up_at_its_deadline() {
    let f = fixture();
    f.slots("slots", 1);
    f.take("slots", &surface(1)).expect("the element");
    let ticket = f.pools.enqueue("slots");
    let deadline = std::time::Instant::now() + Duration::from_millis(50);
    assert_eq!(
        f.pools.acquire(
            "slots",
            &surface(2),
            None,
            Some(ticket),
            Some(deadline),
            &stop()
        ),
        Err(AcquireError::TimedOut)
    );
    assert_eq!(f.view("slots").waiting, 0);
}

#[test]
fn a_waiting_request_stops_once_the_process_that_asked_is_gone() {
    let f = fixture();
    f.slots("slots", 1);
    f.take("slots", &surface(1)).expect("the element");
    let gone = process_owner(false);
    let asked = stop();
    f.pools
        .cancel_when_gone(&asked, gone.pid.expect("a pid"), gone.started_at);
    let ticket = f.pools.enqueue("slots");
    let (pools, flag) = (f.pools.clone(), asked.clone());
    let waiting = std::thread::spawn(move || {
        pools.acquire("slots", &surface(2), None, Some(ticket), None, &flag)
    });
    f.pools.reap();
    assert_eq!(
        waiting.join().expect("the waiter thread"),
        Err(AcquireError::Cancelled)
    );
}

#[test]
fn assignments_survive_a_restart_for_tasks_and_live_processes_only() {
    let f = fixture();
    f.slots("slots", 5);
    let by_task = f
        .take("slots", &Owner::task(4, "t-1", "wt"))
        .expect("an element");
    let by_live = f
        .take("slots", &Owner::Terminal(process_owner(true)))
        .expect("an element");
    f.take("slots", &Owner::Terminal(process_owner(false)))
        .expect("an element");
    f.take("slots", &surface(9)).expect("an element");

    // 다시 뜬 호스트: 같은 폴더를 읽는 새 관리자다.
    let restarted = PoolManager::new();
    restarted.set_dir(f.dir.path().to_path_buf());
    let held = restarted.held_by_tasks(None);
    assert_eq!(held.len(), 1);
    assert_eq!(
        (
            held[0].workspace_id,
            held[0].task_id.as_str(),
            &held[0].element
        ),
        (4, "t-1", &by_task)
    );
    assert!(restarted.terminal_owner_of("slots", &by_live.id).is_some());
    let assigned = restarted
        .list(Some("slots"))
        .expect("a list")
        .remove(0)
        .elements
        .into_iter()
        .filter(|e| e.state == ElementState::Assigned)
        .count();
    assert_eq!(
        assigned, 2,
        "끝난 프로세스·surface·접수 중이던 배정은 남지 않는다"
    );
}

#[cfg(unix)]
mod scripted {
    use tasty_utils::local_path::LocalPathExt as _;

    use super::*;

    /// `dir` 의 파일 하나가 요소 하나인 풀의 스크립트.
    pub(super) struct Scripts {
        elements: std::path::PathBuf,
        log: std::path::PathBuf,
    }

    impl Scripts {
        pub(super) fn new(f: &Fixture, elements: &[&str]) -> Self {
            let dir = f.dir.path().join_local("elements");
            std::fs::create_dir_all(&dir).expect("an elements dir");
            for id in elements {
                std::fs::write(dir.join_local(id), "").expect("an element file");
            }
            Self {
                elements: dir,
                log: f.dir.path().join_local("script.log"),
            }
        }

        pub(super) fn sh(&self, body: &str) -> Value {
            let script = format!(
                "D='{}'; LOG='{}'; {body}",
                self.elements.display(),
                self.log.display()
            );
            json!({"command": ["sh", "-c", script], "timeout_ms": 20_000})
        }

        pub(super) fn read(&self) -> Value {
            self.sh(concat!(
                "printf '['; sep=''; for f in \"$D\"/*; do [ -e \"$f\" ] || continue; ",
                "printf '%s{\"id\":\"%s\",\"value\":\"%s\"}' \"$sep\" \"$(basename \"$f\")\" \"$f\"; ",
                "sep=','; done; printf ']'"
            ))
        }

        /// 요소가 `max` 개가 되면 더 만들지 않는다. 이름은 만든 순서와 거꾸로 붙여, 지우는 순서가 목록
        /// 순서가 아니라 만든 순서를 따르는지 보이게 한다.
        pub(super) fn create(&self, max: usize) -> Value {
            self.sh(&format!(
                concat!(
                    "n=$(ls \"$D\" | wc -l); [ \"$n\" -ge {max} ] && {{ echo null; exit 0; }}; ",
                    "id=\"made$((9 - n))\"; : > \"$D/$id\"; echo \"create $id\" >> \"$LOG\"; ",
                    "printf '{{\"id\":\"%s\",\"value\":\"%s\"}}' \"$id\" \"$D/$id\""
                ),
                max = max
            ))
        }

        pub(super) fn delete(&self) -> Value {
            self.sh(concat!(
                "id=$(sed 's/.*\"element\":{\"id\":\"\\([^\"]*\\)\".*/\\1/'); ",
                "rm \"$D/$id\"; echo \"delete $id\" >> \"$LOG\""
            ))
        }

        pub(super) fn log(&self) -> String {
            std::fs::read_to_string(&self.log).unwrap_or_default()
        }

        pub(super) fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.elements)
                .expect("the elements dir")
                .map(|e| {
                    e.expect("an entry")
                        .file_name()
                        .into_string()
                        .expect("utf-8")
                })
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn a_read_only_pool_assigns_only_the_elements_its_script_lists() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1", "w2", "w3", "w4", "w5", "w6"]);
        f.define(json!({"name": "wt", "read": scripts.read()}));
        let owners: Vec<Owner> = (1..=7)
            .map(|n| Owner::task(1, &format!("t-{n}"), "wt"))
            .collect();
        let mut got = Vec::new();
        for owner in &owners[..6] {
            got.push(f.take("wt", owner).expect("one of the six elements"));
        }
        let mut ids: Vec<&str> = got.iter().map(|m| m.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["w1", "w2", "w3", "w4", "w5", "w6"]);
        // 받은 값은 읽기 스크립트가 내놓은 값(경로)이다.
        let path = scripts.elements.join_local(&got[0].id);
        assert_eq!(got[0].value, json!(path.display().to_string()));
        assert_eq!(f.take("wt", &owners[6]), Err(AcquireError::Unavailable));

        // 앞의 하나가 끝나면 일곱 번째가 그 요소를 받는다.
        let generation = f.pools.generation("wt");
        assert_eq!(f.pools.release_task(1, "t-3").len(), 1);
        assert!(f.pools.generation("wt") > generation);
        assert_eq!(
            f.take("wt", &owners[6]).expect("the freed one").id,
            got[2].id
        );
    }

    #[test]
    fn create_grows_past_the_baseline_and_delete_removes_the_ones_made_last() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        f.define(json!({
            "name": "grow", "baseline": 2,
            "read": scripts.read(), "create": scripts.create(4), "delete": scripts.delete()
        }));
        let owners: Vec<Owner> = (1..=5).map(surface).collect();
        let got: Vec<PoolElement> = owners[..4]
            .iter()
            .map(|owner| f.take("grow", owner).expect("a created element"))
            .collect();
        let made: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(made, ["made9", "made8", "made7", "made6"]);
        // 생성 스크립트가 null 을 내면 더 만들 수 없다는 뜻이다.
        assert_eq!(f.take("grow", &owners[4]), Err(AcquireError::Unavailable));
        // 먼저 만든 것부터 반납해도 지우는 것은 나중에 만든 둘이다.
        for (owner, element) in owners.iter().zip(&got) {
            f.pools
                .release("grow", &element.id, owner)
                .expect("its own element");
            assert!(f.pools.wait_settled(SETTLE));
        }
        assert_eq!(scripts.files(), ["made8", "made9"]);
        assert_eq!(scripts.log().matches("delete ").count(), 2);
        let states = f.states("grow");
        assert_eq!(states.len(), 2);
        assert!(states.iter().all(|(_, s)| *s == ElementState::Free));
    }

    #[test]
    fn a_refused_create_is_asked_again_on_the_next_request() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        // 입력에 "ok" 가 있을 때만 만든다.
        let create = scripts.sh(concat!(
            "doc=$(cat); echo asked >> \"$LOG\"; ",
            "case \"$doc\" in *ok*) : > \"$D/made\"; ",
            "printf '{\"id\":\"made\",\"value\":1}';; *) echo null;; esac"
        ));
        f.define(json!({
            "name": "c", "baseline": 0,
            "read": scripts.read(), "create": create, "delete": scripts.delete()
        }));
        let owner = surface(1);
        for _ in 0..2 {
            assert_eq!(
                f.pools
                    .acquire("c", &owner, Some(&json!("no")), None, None, &stop()),
                Err(AcquireError::Unavailable)
            );
        }
        let made = f
            .pools
            .acquire("c", &owner, Some(&json!("ok")), None, None, &stop())
            .expect("the element the script agreed to make");
        assert_eq!(made.id, "made");
        assert_eq!(
            scripts.log().matches("asked").count(),
            3,
            "거절을 기억하지 않고 요청마다 묻는다"
        );
    }

    #[test]
    fn update_prepares_the_element_with_the_request_input_and_a_failed_one_is_set_aside() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["a-bad", "b-good"]);
        let update = scripts.sh(concat!(
            "doc=$(cat); echo \"update $doc\" >> \"$LOG\"; ",
            "case \"$doc\" in *'\"id\":\"a-bad\"'*) echo broken >&2; exit 1;; esac"
        ));
        f.define(json!({"name": "wt", "read": scripts.read(), "update": update}));
        let owner = surface(1);
        let input = json!({"branch": "feature/x"});
        let element = f
            .pools
            .acquire("wt", &owner, Some(&input), None, None, &stop())
            .expect("the element that could be prepared");
        assert_eq!(element.id, "b-good");
        let log = scripts.log();
        assert!(
            log.contains("\"input\":{\"branch\":\"feature/x\"}"),
            "{log}"
        );
        assert!(log.contains("\"element\":{\"id\":\"b-good\""), "{log}");
        // 실패한 요소는 문제 표시가 붙어 배정에서 빠진다.
        let states = f.states("wt");
        assert_eq!(states[0], ("a-bad".to_string(), ElementState::Fault));
        assert_eq!(states[1], ("b-good".to_string(), ElementState::Assigned));
        let view = f.view("wt");
        let fault = view.elements[0].fault.as_deref().expect("a fault note");
        assert!(fault.contains("broken"), "{fault}");
        assert_eq!(f.take("wt", &surface(2)), Err(AcquireError::Unavailable));

        // 표시를 지우면 다시 후보가 된다(여전히 실패하므로 다시 표시된다).
        let generation = f.pools.generation("wt");
        assert_eq!(f.pools.clear_fault("wt", Some("a-bad")), 1);
        assert!(f.pools.generation("wt") > generation);
        assert_eq!(f.states("wt")[0].1, ElementState::Free);
        // 빈 요소가 하나뿐이고 그것이 준비에 실패했다. 빈 요소가 없다고 하지 않고 원인을 담아 실패한다.
        match f.take("wt", &surface(3)) {
            Err(AcquireError::Script {
                action: "update",
                message,
            }) => assert!(message.contains("broken"), "{message}"),
            other => panic!("expected the update failure, got {other:?}"),
        }
        assert_eq!(f.states("wt")[0].1, ElementState::Fault);
    }

    #[test]
    fn a_waiting_request_fails_with_the_cause_when_every_free_element_fails_to_prepare() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1", "w2"]);
        let update = scripts.sh("cat > /dev/null; echo no disk >&2; exit 1");
        f.define(json!({"name": "wt", "read": scripts.read(), "update": update}));
        let ticket = f.pools.enqueue("wt");
        let started = std::time::Instant::now();
        let got = f
            .pools
            .acquire("wt", &surface(1), None, Some(ticket), None, &stop());
        match got {
            Err(AcquireError::Script {
                action: "update",
                message,
            }) => {
                assert!(message.contains("no disk"), "{message}");
                assert!(message.contains("(2)"), "both were tried: {message}");
            }
            other => panic!("expected the update failure, got {other:?}"),
        }
        assert!(started.elapsed() < SETTLE, "it does not wait for a release");
        assert_eq!(f.view("wt").waiting, 0);
        let states = f.states("wt");
        assert_eq!(states[0].1, ElementState::Fault);
        assert_eq!(states[1].1, ElementState::Fault);
        // 문제 표시만 남은 풀은 실제로 빈 요소가 없는 것이다.
        assert_eq!(f.take("wt", &surface(2)), Err(AcquireError::Unavailable));
    }

    /// 읽기가 `secs` 초 걸리는 풀. 읽을 때마다 로그에 `read` 를 적는다.
    fn slow_read(f: &Fixture, scripts: &Scripts, secs: u32) {
        let read = scripts.sh(&format!(
            "echo read >> \"$LOG\"; sleep {secs}; printf '[{{\"id\":\"w1\",\"value\":\"/w1\"}}]'"
        ));
        f.define(json!({"name": "wt", "read": read}));
    }

    fn wait_for_log(scripts: &Scripts, text: &str) {
        let started = std::time::Instant::now();
        while !scripts.log().contains(text) {
            assert!(started.elapsed() < SETTLE, "'{text}' not logged");
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_request_past_its_deadline_starts_no_script_after_waiting_for_the_pool_turn() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        slow_read(&f, &scripts, 1);
        let (pools, flag) = (f.pools.clone(), stop());
        let first = std::thread::spawn(move || {
            pools.acquire("wt", &Owner::task(1, "t-1", "wt"), None, None, None, &flag)
        });
        wait_for_log(&scripts, "read");
        // 줄의 맨 앞이지만 다른 요청이 풀을 읽는 중이다. 그동안 기한이 지난다.
        let ticket = f.pools.enqueue("wt");
        let deadline = std::time::Instant::now() + Duration::from_millis(100);
        assert_eq!(
            f.pools.acquire(
                "wt",
                &surface(2),
                None,
                Some(ticket),
                Some(deadline),
                &stop()
            ),
            Err(AcquireError::TimedOut)
        );
        first
            .join()
            .expect("the first request")
            .expect("the element");
        assert_eq!(
            scripts.log().matches("read").count(),
            1,
            "the late request ran no read script"
        );
    }

    #[test]
    fn a_request_that_does_not_wait_for_the_turn_is_told_the_pool_is_being_read() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        slow_read(&f, &scripts, 1);
        assert!(!f.pools.turn_taken("wt"));
        let (pools, flag) = (f.pools.clone(), stop());
        let first = std::thread::spawn(move || {
            pools.acquire("wt", &Owner::task(1, "t-1", "wt"), None, None, None, &flag)
        });
        wait_for_log(&scripts, "read");
        assert!(f.pools.turn_taken("wt"));
        assert_eq!(
            f.pools
                .acquire_now("wt", &Owner::task(1, "t-2", "wt"), None, true, &stop()),
            Err(AcquireError::Busy)
        );
        first
            .join()
            .expect("the first request")
            .expect("the element");
        assert!(!f.pools.turn_taken("wt"));
    }

    #[test]
    fn closing_the_surface_while_its_element_is_prepared_stops_the_request() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1"]);
        let update = scripts.sh("echo started >> \"$LOG\"; sleep 60");
        f.define(json!({"name": "wt", "read": scripts.read(), "update": update}));
        let asked = stop();
        f.pools.cancel_when_closed(&asked, 5);
        let (pools, flag) = (f.pools.clone(), asked.clone());
        let started = std::time::Instant::now();
        let asking =
            std::thread::spawn(move || pools.acquire("wt", &surface(5), None, None, None, &flag));
        wait_for_log(&scripts, "started");
        f.pools.surface_closed(5);
        assert_eq!(
            asking.join().expect("the asking thread"),
            Err(AcquireError::Cancelled)
        );
        assert!(started.elapsed() < Duration::from_secs(50));
        assert_eq!(f.states("wt")[0].1, ElementState::Free);
    }

    #[test]
    fn a_failed_delete_is_recorded_on_the_element_and_keeps_it_out_of_assignment() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1"]);
        f.define(json!({
            "name": "d", "baseline": 0, "read": scripts.read(),
            "delete": scripts.sh("echo cannot remove >&2; exit 3")
        }));
        let owner = surface(1);
        let element = f.take("d", &owner).expect("the element");
        f.pools.release("d", &element.id, &owner).expect("its own");
        assert!(f.pools.wait_settled(SETTLE));
        let view = f.view("d");
        assert_eq!(view.elements[0].state, ElementState::Fault);
        let fault = view.elements[0].fault.as_deref().expect("a fault note");
        assert!(fault.starts_with("delete:"), "{fault}");
        assert!(fault.contains("cannot remove"), "{fault}");
        assert_eq!(f.take("d", &surface(2)), Err(AcquireError::Unavailable));
    }

    #[test]
    fn a_failing_read_or_create_script_fails_the_request() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        f.define(json!({"name": "r", "read": scripts.sh("exit 2")}));
        f.define(json!({
            "name": "c", "baseline": 0, "read": scripts.read(),
            "create": scripts.sh("echo nope >&2; exit 5"), "delete": scripts.delete()
        }));
        let owner = surface(1);
        assert!(matches!(
            f.take("r", &owner),
            Err(AcquireError::Script { action: "read", .. })
        ));
        match f.take("c", &owner) {
            Err(AcquireError::Script {
                action: "create",
                message,
            }) => assert!(message.contains("nope"), "{message}"),
            other => panic!("expected a create failure, got {other:?}"),
        }
    }

    #[test]
    fn stopping_the_request_during_update_stops_the_script_and_frees_the_element() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1"]);
        let update = scripts.sh("echo started >> \"$LOG\"; sleep 60");
        f.define(json!({"name": "wt", "read": scripts.read(), "update": update}));
        let asked = stop();
        let (pools, flag) = (f.pools.clone(), asked.clone());
        let started = std::time::Instant::now();
        let asking =
            std::thread::spawn(move || pools.acquire("wt", &surface(1), None, None, None, &flag));
        while !scripts.log().contains("started") {
            assert!(started.elapsed() < SETTLE, "update did not start");
            tasty_utils::time::sleep(Duration::from_millis(5));
        }
        assert_eq!(f.states("wt")[0].1, ElementState::Preparing);
        asked.cancel();
        assert_eq!(
            asking.join().expect("the asking thread"),
            Err(AcquireError::Cancelled)
        );
        assert!(started.elapsed() < Duration::from_secs(50));
        // 중단은 요소의 문제가 아니므로 표시하지 않는다.
        assert_eq!(f.states("wt")[0].1, ElementState::Free);
    }
}

#[test]
fn leaving_the_line_lets_the_request_behind_go_first() {
    let f = fixture();
    f.slots("slots", 1);
    // 앞 요청은 줄에 선 뒤 시작하지 못했다.
    let abandoned = f.pools.enqueue("slots");
    let ticket = f.pools.enqueue("slots");
    f.pools.leave("slots", abandoned);
    let deadline = std::time::Instant::now() + SETTLE;
    f.pools
        .acquire(
            "slots",
            &surface(2),
            None,
            Some(ticket),
            Some(deadline),
            &stop(),
        )
        .expect("the element, once the abandoned request left the line");
    assert_eq!(f.view("slots").waiting, 0);
}

#[test]
fn closing_the_surface_stops_its_waiting_request_before_it_gets_an_element() {
    let f = fixture();
    f.slots("slots", 1);
    let holder = surface(1);
    let held = f.take("slots", &holder).expect("the element");
    let asked = stop();
    f.pools.cancel_when_closed(&asked, 6);
    // 다른 surface 가 닫혀도 이 요청은 그대로다.
    f.pools.surface_closed(7);
    assert!(!asked.is_cancelled());
    let ticket = f.pools.enqueue("slots");
    let (pools, flag) = (f.pools.clone(), asked.clone());
    let waiting = std::thread::spawn(move || {
        pools.acquire("slots", &surface(6), None, Some(ticket), None, &flag)
    });
    f.wait_queued("slots", 1);
    f.pools.surface_closed(6);
    assert_eq!(
        waiting.join().expect("the waiter thread"),
        Err(AcquireError::Cancelled)
    );
    f.pools
        .release("slots", &held.id, &holder)
        .expect("the element");
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(f.states("slots")[0].1, ElementState::Free);
}

#[test]
fn an_element_taken_as_the_surface_closes_does_not_stay_with_the_closed_surface() {
    let f = fixture();
    f.slots("slots", 1);
    let asked = stop();
    f.pools.cancel_when_closed(&asked, 6);
    // 요청이 요소를 받기 직전에 surface 가 닫혔다.
    f.pools.surface_closed(6);
    assert_eq!(
        f.pools
            .acquire("slots", &surface(6), None, None, None, &asked),
        Err(AcquireError::Cancelled)
    );
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(f.states("slots")[0].1, ElementState::Free);
}

#[test]
fn the_use_time_starts_when_the_element_is_assigned_not_when_it_was_asked_for() {
    let f = fixture();
    f.slots("slots", 1);
    let holder = surface(1);
    let held = f.take("slots", &holder).expect("the element");
    let owner = Owner::Terminal(TerminalOwner {
        surface_id: Some(2),
        for_ms: Some(60_000),
        ..Default::default()
    });
    let ticket = f.pools.enqueue("slots");
    let (pools, asking) = (f.pools.clone(), owner.clone());
    let waiting = std::thread::spawn(move || {
        pools.acquire("slots", &asking, None, Some(ticket), None, &stop())
    });
    f.wait_queued("slots", 1);
    tasty_utils::time::sleep(Duration::from_millis(50));
    let released_at = crate::runner_host::now_ms();
    f.pools
        .release("slots", &held.id, &holder)
        .expect("the element");
    let got = waiting
        .join()
        .expect("the waiter thread")
        .expect("the element");
    let Some(Owner::Terminal(now)) = f.pools.terminal_owner_of("slots", &got.id) else {
        panic!("the element is held by the terminal");
    };
    assert_eq!(now.for_ms, None);
    let expires = now.expires_at_ms.expect("an end of the use time");
    assert!(
        expires >= released_at + 60_000,
        "the wait in line is not counted: {expires} < {released_at} + 60000"
    );
}

fn assignments_file(f: &Fixture) -> std::path::PathBuf {
    use tasty_utils::local_path::LocalPathExt as _;
    f.dir.path().join_local(".assignments.json")
}

#[test]
fn nothing_is_assigned_while_the_saved_assignments_cannot_be_read() {
    let f = fixture();
    f.slots("slots", 2);
    std::fs::write(assignments_file(&f), "{ not json").expect("a broken file");
    let fault = f.pools.store_fault().expect("the reason");
    assert!(fault.contains(".assignments.json"), "{fault}");
    match f.take("slots", &surface(1)) {
        Err(AcquireError::Store(message)) => assert_eq!(message, fault),
        other => panic!("expected no assignment, got {other:?}"),
    }
    // 줄에 선 요청도 받지 못하고 줄에 남지 않는다.
    let ticket = f.pools.enqueue("slots");
    assert!(matches!(
        f.pools
            .acquire("slots", &surface(2), None, Some(ticket), None, &stop()),
        Err(AcquireError::Store(_))
    ));
    assert_eq!(f.view("slots").waiting, 0);
    // 읽지 못한 파일은 덮어쓰지 않는다.
    assert_eq!(
        std::fs::read_to_string(assignments_file(&f)).expect("the file"),
        "{ not json"
    );
    // 파일을 고치면(여기서는 지운다) 다시 배정한다.
    std::fs::remove_file(assignments_file(&f)).expect("the file removed");
    assert_eq!(f.pools.store_fault(), None);
    f.take("slots", &surface(1)).expect("an element");
}

#[test]
fn an_assignment_that_cannot_be_saved_is_not_made() {
    let f = fixture();
    f.slots("slots", 2);
    let owner = Owner::task(1, "t-1", "wt");
    let first = f.take("slots", &owner).expect("an element");
    // 파일 자리에 폴더가 있으면 새 표를 그 자리로 옮기지 못한다.
    std::fs::remove_file(assignments_file(&f)).expect("the file removed");
    std::fs::create_dir(assignments_file(&f)).expect("a folder in its place");
    assert!(matches!(
        f.take("slots", &Owner::task(1, "t-2", "wt")),
        Err(AcquireError::Store(_))
    ));
    assert_eq!(
        fixture::holders(&f.pools, "slots"),
        ["t-1"],
        "the unsaved one is free again"
    );
    // 적지 못한 이전도 하지 않는다. 주인은 그대로다.
    let to = Owner::task(1, "t-3", "wt");
    assert!(!done(&f.pools.try_transfer("slots", &first.id, &owner, to)));
    assert_eq!(fixture::holders(&f.pools, "slots"), ["t-1"]);
    // 다시 쓸 수 있게 되면 배정하고, 그때 표 전체가 적힌다.
    std::fs::remove_dir(assignments_file(&f)).expect("the folder removed");
    f.take("slots", &Owner::task(1, "t-2", "wt"))
        .expect("an element");
    let restarted = PoolManager::new();
    restarted.set_dir(f.dir.path().to_path_buf());
    assert_eq!(restarted.held_by_tasks(None).len(), 2);
}

#[test]
fn a_restored_terminal_assignment_is_returned_when_its_use_time_ends() {
    let (f, time) = timed_fixture();
    f.slots("slots", 1);
    let owner = Owner::Terminal(TerminalOwner {
        for_ms: Some(300),
        ..process_owner(true)
    });
    let held = f.take("slots", &owner).expect("an element");

    // 다시 뜬 호스트: 터미널 요청이 새로 오지 않아도 되살린 배정의 수명을 살핀다.
    let restarted = time.manager(f.dir.path());
    assert!(restarted.terminal_owner_of("slots", &held.id).is_some());
    time.advance(300);
    let deadline = std::time::Instant::now() + SETTLE;
    while restarted.terminal_owner_of("slots", &held.id).is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the restored assignment was not returned"
        );
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
}

/// 요소의 주인을 바꿨는가.
fn done(moved: &Moved) -> bool {
    matches!(moved, Moved::Done(_))
}

#[path = "pool_return_tests.rs"]
mod return_tests;

#[path = "pool_owner_tests.rs"]
mod owner;
