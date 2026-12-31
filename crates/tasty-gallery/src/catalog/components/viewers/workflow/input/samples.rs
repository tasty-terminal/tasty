use super::*;
fn wait(source: Source, since: &'static str, prompt: &'static str, cmd: &'static str) -> Wait {
    Wait {
        source,
        since,
        prompt,
        choices: Vec::new(),
        deadline: None,
        deadline_passed: false,
        answer_command: cmd,
        owner: Owner::User,
        handoff: None,
        remote: false,
        answered: false,
        answer: Answer::default(),
    }
}

fn running(id: &str, name: &str, kind: Kind, dur: &str, cmd: &str) -> Node {
    let mut n = sample(Status::Running, name, Some(dur));
    n.id = id.into();
    n.kind = kind;
    n.cmd = cmd.into();
    n
}

/// human_input task 의 대기. 실행 표본의 review job 이 이 task 를 가진다.
pub fn node_wait() -> Node {
    let mut n = running(
        "r_check",
        "approve:release",
        Kind::HumanInput,
        "3m 10s",
        "human_input",
    );
    n.wait = Some(Wait {
        choices: vec![("ship", "Ship to stable"), ("hold", "Hold for another day")],
        deadline: Some(("11:44:00", "59m")),
        ..wait(
            Source::Node,
            "3m 10s",
            "Release 1.8.0 is built and signed. Ship it to the stable channel?\nThe changelog and \
             the artifact list are in the build job's result.",
            "tasty agent task-answer --task r_check --wait w_7f3a --choice <key>",
        )
    });
    n
}

pub(super) fn agent_wait() -> Node {
    let mut n = running(
        "a_migrate",
        "agent:migrate-store",
        Kind::Agent,
        "1m 12s",
        "codex: migrate the store schema",
    );
    n.phase = Some(Phase::AwaitingInput {
        provider: "Codex".into(),
        since: "1m 12s".into(),
    });
    n.wait = Some(Wait {
        choices: vec![("one", "One transaction"), ("separate", "Apply separately")],
        ..wait(
            Source::Declared,
            "1m 12s",
            "Two migrations touch the sessions table. Run them in one transaction, or apply them \
             separately so the first can ship today?",
            "tasty agent task-answer --task a_migrate --wait w_19c2 --choice <key>",
        )
    });
    n
}

pub(super) fn answered_agent() -> Node {
    let mut node = agent_wait();
    node.id = "a_answered".into();
    node.phase = None;
    node.wait.as_mut().unwrap().answered = true;
    node
}

pub(super) fn run_wait() -> Node {
    let mut n = running(
        "deploy_prod",
        "deploy:prod",
        Kind::Run,
        "45s",
        "./deploy.sh prod",
    );
    n.wait = Some(Wait {
        deadline: Some(("10:58:00", "14m")),
        ..wait(
            Source::Declared,
            "45s",
            "Deploy to production now? The canary has been healthy for 30 minutes.",
            "tasty agent task-answer --task deploy_prod --wait w_2b81 --answer <text>",
        )
    });
    n
}

pub(super) fn provider_wait() -> Node {
    let mut n = running(
        "p_review",
        "agent:review",
        Kind::Agent,
        "2m 4s",
        "claude: review the diff",
    );
    n.phase = Some(Phase::AwaitingInput {
        provider: "Claude".into(),
        since: "2m 4s".into(),
    });
    n
}

pub(super) fn passed_wait() -> Node {
    let mut n = running(
        "h_passed",
        "approve:hotfix",
        Kind::HumanInput,
        "1h 2m",
        "human_input",
    );
    n.wait = Some(Wait {
        choices: vec![
            ("apply", t("explorer.props.perm.apply")),
            ("skip", t("explorer.conflict.skip")),
        ],
        deadline: Some(("10:30:00", "")),
        deadline_passed: true,
        ..wait(
            Source::Node,
            "1h 2m",
            "Apply the hotfix to the 1.7 branch?",
            "tasty agent task-answer --task h_passed --wait w_0d44 --choice <key>",
        )
    });
    n
}

fn closed(id: &str, name: &str, kind: Kind, status: Status, why: Closed, cmd: &str) -> Node {
    let mut n = sample(status, name, Some("1h"));
    n.id = id.into();
    n.kind = kind;
    n.cmd = cmd.into();
    n.wait_closed = Some(why);
    n
}

pub(super) fn closed_waits() -> [Node; 3] {
    let mut timeout = closed(
        "h_timeout",
        "approve:hotfix",
        Kind::HumanInput,
        Status::Failed,
        Closed::InputTimeout,
        "human_input",
    );
    timeout.err = Some("code: input_timeout".into());
    let cancelled = closed(
        "h_cancel",
        "approve:rollout",
        Kind::HumanInput,
        Status::Cancelled,
        Closed::Cancelled,
        "human_input",
    );
    let mut restart = closed(
        "a_restart",
        "agent:triage",
        Kind::Agent,
        Status::Failed,
        Closed::HostRestart,
        "claude: triage the crash reports",
    );
    restart.err = Some("code: agent_unavailable".into());
    [timeout, cancelled, restart]
}

pub(super) fn case(name: &str) -> Node {
    let mut n = match name {
        "write" | "text-idle" | "text-ready" | "invalid-text" | "wait-closed" => run_wait(),
        "sent-agent" => agent_wait(),
        "expired_role" => passed_wait(),
        _ => node_wait(),
    };
    if name == "expired_role" {
        n.id = name.into();
    }
    let w = n.wait.as_mut().unwrap();
    let a = &mut w.answer;
    match name {
        "choice-ready" | "sending" | "sent-node" | "invalid-choice" => {
            a.draft.choice = Some("hold".into());
            a.draft.text = "Wait for the smoke tests.".into();
        }
        "text-ready" | "invalid-text" => a.draft.text = "Deploy after the backup finishes.".into(),
        "sent-agent" => a.draft.choice = Some("one".into()),
        "already-answered" => {
            a.draft.choice = Some("ship".into());
            a.draft.text = "All tests passed.".into();
        }
        "choice-hover" => a.preview = WaitPreview::Hover(0),
        "choice-focus" => a.preview = WaitPreview::Focus(0),
        "remote" => w.remote = true,
        "agent" | "expired_role" => w.owner = REVIEW,
        "timeout" => w.handoff = Some(("timeout", "review", "")),
        "no_session" => w.handoff = Some(("no_session", "review", "")),
        "handed_over" => {
            w.handoff = Some((
                "handed_over",
                "review",
                "I need your approval for a stable release.",
            ))
        }
        _ => {}
    }
    a.state = match name {
        "sent-agent" | "sent-node" => WaitAnswer::Sent,
        "sending" => WaitAnswer::Sending(Duration::from_secs(1)),
        "already-answered" => WaitAnswer::AlreadyAnswered("claude_s7"),
        "invalid-choice" | "invalid-text" => WaitAnswer::Invalid,
        "wait-closed" => WaitAnswer::Closed(Some(Closed::AttemptEnded.text())),
        _ => WaitAnswer::Editing,
    };
    n
}

pub(super) fn checks() -> Vec<Node> {
    let mut hotfix = passed_wait();
    hotfix.id = "hotfix".into();
    let mut canary = running(
        "canary",
        "deploy:canary",
        Kind::Run,
        "12m",
        "./deploy.sh canary",
    );
    canary.wait = Some(Wait {
        deadline: Some(("10:58:00", "14m")),
        handoff: Some((
            "handed_over",
            "review",
            "Only the release manager can approve this change.",
        )),
        ..wait(
            Source::Declared,
            "11m",
            "Which region should receive the canary first?",
            "tasty agent task-answer --id tr-canary --wait-id 1.1 --text <answer>",
        )
    });
    let mut schema = running(
        "schema",
        "check:schema",
        Kind::HumanInput,
        "6m",
        "human_input",
    );
    schema.wait = Some(Wait {
        owner: REVIEW,
        deadline: Some(("11:04:00", "20m")),
        choices: vec![("one", "One transaction"), ("separate", "Apply separately")],
        ..wait(
            Source::Node,
            "6m",
            "Run both migrations in a single transaction?",
            "",
        )
    });
    let mut review = provider_wait();
    review.id = "review".into();
    review.cmd = "codex: review release notes".into();
    review.phase = Some(Phase::AwaitingInput {
        provider: "Codex".into(),
        since: "2m 4s".into(),
    });
    vec![hotfix, canary, schema, review]
}
