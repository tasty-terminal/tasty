use super::*;

const NONCE: &str = "0123456789abcdef0123456789abcdef";

fn root() -> &'static str {
    if cfg!(windows) {
        "C:\\runs\\"
    } else {
        "/runs/"
    }
}

fn parse(nonce: &str, dir: &str, rest: &[OsString]) -> io::Result<Launch> {
    let mut args: Vec<OsString> = ["--dir", dir, "--nonce", nonce].map(Into::into).into();
    args.extend_from_slice(rest);
    parse_args(args.into_iter())
}

#[test]
fn the_arguments_keep_the_command_and_refuse_another_folder() {
    let dir = format!("{}{NONCE}", root());
    let mut rest: Vec<OsString> = ["--", "prog", "", "--dir", "--", "a b\"c"]
        .map(Into::into)
        .into();
    #[cfg(unix)]
    rest.push(std::os::unix::ffi::OsStringExt::from_vec(vec![b'x', 0xff]));
    #[cfg(windows)]
    rest.push(std::os::windows::ffi::OsStringExt::from_wide(&[
        0x78, 0xd800,
    ]));
    let launch = parse(NONCE, &dir, &rest).expect("valid arguments");
    assert_eq!(launch.dir, PathBuf::from(&dir));
    assert_eq!(launch.program, "prog");
    assert_eq!(launch.args, rest[2..]);
    assert_eq!(launch.id.job_name(), format!("Local\\tasty-run-{NONCE}"));

    let command = &rest[..2];
    let upper = NONCE.to_uppercase();
    for (why, nonce, dir, rest) in [
        ("uppercase nonce", upper.as_str(), dir.as_str(), command),
        ("short nonce", &NONCE[1..], &dir, command),
        ("other folder", NONCE, root(), command),
        ("relative folder", NONCE, NONCE, command),
        ("no separator", NONCE, &dir, &rest[1..2]),
        ("no program", NONCE, &dir, &rest[..1]),
    ] {
        assert!(parse(nonce, dir, rest).is_err(), "{why}");
    }
}

pub(crate) fn exited() -> Status {
    Status {
        version: VERSION,
        nonce: RunId::parse(NONCE).expect("nonce"),
        attempt_id: "task#1".into(),
        supervisor_pid: 10,
        supervisor_started_at: 20,
        kind: Finish::Exited,
        command_pid: Some(11),
        exit_code: Some(0xFFFF_FFFF),
        signal: None,
        error: None,
        started_ms: 1,
        ended_ms: 2,
        stdout: StreamTail::from(&DrainedStream {
            data: vec![0xff, 0, b'a'],
            truncated: true,
            dropped_bytes: 9,
        }),
        stderr: StreamTail::default(),
        marker_last_seq: 3,
        marker_omitted: 1,
    }
}

#[test]
fn a_status_round_trips_and_refuses_fields_that_contradict_each_other() {
    let status = exited();
    let id = status.nonce.clone();
    let text = serde_json::to_string(&status).expect("json");
    let back: Status = serde_json::from_str(&text).expect("status");
    assert_eq!(back, status);
    back.validate(&id).expect("valid");
    assert_eq!(back.stdout.decode().expect("tail").data, [0xff, 0, b'a']);

    type Change = fn(&mut Status);
    let broken: [(&str, Change); 10] = [
        ("version", |s| s.version = 2),
        ("nonce", |s| s.nonce = RunId("f".repeat(32))),
        ("attempt", |s| s.attempt_id = "x".repeat(ID_CAP + 1)),
        ("code and signal", |s| s.signal = Some(9)),
        ("no code", |s| s.exit_code = None),
        ("spawn_failed with a pid", |s| s.kind = Finish::SpawnFailed),
        ("not base64", |s| s.stdout.data_b64 = "*".into()),
        ("truncated flag", |s| s.stdout.truncated = false),
        ("tail limit", |s| {
            s.stderr.data_b64 = STANDARD.encode(vec![0; CAPTURE_TAIL_CAP + 1]);
        }),
        ("omitted", |s| s.marker_omitted = 4),
    ];
    for (why, change) in broken {
        let mut status = exited();
        change(&mut status);
        assert!(status.validate(&id).is_err(), "{why}");
    }
    assert_eq!(capped_error("가".repeat(ERROR_CAP)).len(), ERROR_CAP - 2);
}
