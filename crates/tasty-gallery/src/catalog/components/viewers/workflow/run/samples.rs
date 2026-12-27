//! 실행 표본 — job 이 여럿인 workflow 세 개(`WORKFLOW_RUN` 과 그 변형)와, job 하나에 모든 task 를 담는 일.

use super::super::{Graph, Kind, Node, Rel, Runner, Skip, Status};
use super::{Job, JobState, Run};

impl Graph {
    /// task 전부를 `main` job 하나에 담는다. job 의 상태는 task 에서 정한다.
    pub fn in_one_job(mut self) -> Self {
        let unfinished: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| !n.status.is_final())
            .map(|n| n.id.clone())
            .collect();
        let state = if !unfinished.is_empty() {
            JobState::Active
        } else if self.nodes.iter().any(|n| n.status == Status::Failed) {
            JobState::Failed
        } else if self.nodes.iter().any(|n| n.status == Status::Cancelled) {
            JobState::Cancelled
        } else {
            JobState::Succeeded
        };
        let mut job = Job::new("main", state, &[]);
        job.waiting_on = unfinished;
        for node in &mut self.nodes {
            node.job = Some(job.id.clone());
        }
        self.run = Run {
            open: !state.is_final(),
            jobs: vec![job],
        };
        self
    }
}

fn task(id: &str, job: &str, name: &str, kind: Kind, status: Status, cmd: &str) -> Node {
    let mut n = Node::new(id, name, kind, status, cmd);
    n.job = Some(job.into());
    n
}

/// 디자인 `WORKFLOW_RUN` — job 일곱. build 가 먼저 열리고 test·review·docs 가 그것을 필요로 한다.
/// publish 는 test 와 review(모두 성공), site 는 docs(모두 성공)인데 docs 가 실패해 열리지 않았고,
/// notify 는 docs(모두 종결)라 docs 가 끝나자 열렸다. test 는 e2e task 가 unknown 이라 끝나지 못한다.
pub fn run_workflow() -> Graph {
    let mut test = Job::new("test", JobState::Active, &["build"]);
    test.waiting_on = vec!["t_e2e".into()];
    let mut site = Job::new("site", JobState::NotStarted, &["docs"]);
    site.blocking = vec![("docs".into(), JobState::Failed)];
    let mut notify = Job::new("notify", JobState::Active, &["docs"]);
    notify.all_finished = true;
    let jobs = vec![
        Job::new("build", JobState::Succeeded, &[]),
        test,
        Job::new("review", JobState::Active, &["build"]),
        Job::new("docs", JobState::Failed, &["build"]),
        Job::new("publish", JobState::Pending, &["test", "review"]),
        site,
        notify,
    ];

    let mut e2e = task(
        "t_e2e",
        "test",
        "test:e2e",
        Kind::Run,
        Status::Unknown,
        "cargo test --test e2e",
    );
    e2e.started = Some("10:40:57".into());
    e2e.reason = Some(
        "run result lost: pid 5120 ended after a host restart and its exit status could not be collected"
            .into(),
    );
    let mut check = super::super::input::node_wait();
    check.job = Some("review".into());
    check.started = Some("10:40:57".into());
    check.from_jobs = vec!["build".into()];
    let mut upload = task(
        "p_upload",
        "publish",
        "upload:artifacts",
        Kind::Run,
        Status::Waiting,
        "rsync -a dist/ release:/srv",
    );
    upload.job_pending = true;
    upload.from_jobs = vec!["test".into()];
    let mut tag_release = task(
        "p_tag",
        "publish",
        "tag:release",
        Kind::Custom,
        Status::Waiting,
        "ipc: git.tag(v1.8.0)",
    )
    .dep("p_upload", Rel::DependsOn);
    tag_release.job_pending = true;
    let mut deploy = task(
        "s_deploy",
        "site",
        "deploy:site",
        Kind::Run,
        Status::Skipped,
        "rsync -a book/ web:/srv/docs",
    );
    deploy.skip = Some(Skip::JobNotStarted);
    let mut report = task(
        "n_report",
        "notify",
        "report:docs",
        Kind::Run,
        Status::Ready,
        "post-status docs",
    );
    report.from_jobs = vec!["docs".into()];

    Graph {
        id: "release-run".into(),
        name: "release #42".into(),
        workspace: "tasty".into(),
        updated: "6s ago".into(),
        nodes: vec![
            task(
                "b_compile",
                "build",
                "compile",
                Kind::Run,
                Status::Succeeded,
                "cargo build --release",
            )
            .ran("48s", "10:40:02", 0),
            task(
                "b_pack",
                "build",
                "package",
                Kind::Run,
                Status::Succeeded,
                "tar czf dist.tgz target/release",
            )
            .ran("6s", "10:40:50", 0)
            .dep("b_compile", Rel::DependsOn),
            task(
                "t_unit",
                "test",
                "test:unit",
                Kind::Run,
                Status::Succeeded,
                "cargo test --lib",
            )
            .ran("31s", "10:40:57", 0),
            e2e,
            check,
            task(
                "d_build",
                "docs",
                "build:docs",
                Kind::Run,
                Status::Failed,
                "mdbook build",
            )
            .ran("9s", "10:40:57", 1),
            upload,
            tag_release,
            deploy,
            report,
        ],
        runner: Runner {
            running: true,
            crashed: false,
            ready: 1,
            active: 1,
        },
        run: Run { jobs, open: true },
    }
}

/// 디자인 `WORKFLOW_RUN_CLOSED` — 같은 실행이 닫힌 뒤. job 과 task 가 모두 종결이다.
pub fn closed_run_workflow() -> Graph {
    let mut g = run_workflow();
    g.id = "release-41".into();
    g.name = "release #41".into();
    g.updated = "3h ago".into();
    g.runner = Runner {
        running: false,
        crashed: false,
        ready: 0,
        active: 0,
    };
    for n in &mut g.nodes {
        n.wait = None;
        n.reason = None;
        n.job_pending = false;
        if !matches!(n.status, Status::Failed | Status::Skipped) {
            n.status = Status::Succeeded;
            n.exit = Some(0);
            n.dur.get_or_insert_with(|| "4s".into());
            n.started.get_or_insert_with(|| "10:44:10".into());
        }
    }
    g.run.open = false;
    for job in &mut g.run.jobs {
        job.waiting_on.clear();
        if !job.state.is_final() {
            job.state = JobState::Succeeded;
        }
    }
    g
}

/// runner 가 멈춘 동안 test job 의 task 가 모두 종결한 실행: 결과 확정이 미뤄졌다.
pub fn deferred_run_workflow() -> Graph {
    let mut g = run_workflow();
    g.runner.running = false;
    if let Some(e2e) = g.nodes.iter_mut().find(|n| n.id == "t_e2e") {
        e2e.status = Status::Succeeded;
        e2e.reason = None;
        e2e.dur = Some("1m 40s".into());
        e2e.exit = Some(0);
    }
    if let Some(test) = g.run.jobs.iter_mut().find(|j| j.id == "test") {
        test.waiting_on.clear();
        test.judgment_pending = true;
    }
    g
}
