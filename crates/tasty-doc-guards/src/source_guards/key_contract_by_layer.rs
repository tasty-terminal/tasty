//! debug 처리 전에 보존소를 호출하는지, namespace 전달이 키 보존 함수의 인자 안에 있는지 텍스트로 확인한다.
//! release 묶음은 보존소 없이 창 필요 단계로 가므로 그 단계가 아무것도 처리하지 않는지 따로 확인한다.
//! relay 클로저는 전달받은 명령을 쓰고 바깥 명령 이름은 쓰지 않아야 한다. 그렇지 않으면
//! 키를 제거한 명령과 결과 기록용 응답 경로를 우회할 수 있다.
//!
//! handled 클로저에서는 인자 이름과 IpcStep::Handled의 존재만 확인한다. 실제 비교식이나 분기 결과를
//! 해석하지 않으며, 실행 결과는 idempotency의 별도 시험에서 검증한다(docs/dev-guide/api-conventions.md).

use super::{fn_body, fn_definitions_of, mask_non_code, strip_comments, word_positions};
use crate::ipc_source::{read, shipped};

const GUI_DISPATCH: &str = "src/app/ipc.rs";
const GUI_ROUTING: &str = "src/app/ipc/routing.rs";
const HEADLESS_DISPATCH: &str = "src/boot/headless_dispatch.rs";
const GUI_WINDOW_STEP: &str = "src/app/ipc/window_required.rs";

/// debug 빌드에서 컴파일되는 정의 하나의 본문. `ipc_step_debug_layers` 는 debug·release 로 갈린
/// 두 정의이고, 이 파일의 명제(보존소 뒤의 debug 단계 · relay · handled 판정)는 보존소를 부르는
/// debug 정의에 관한 것이다. 그래서 `not(debug_assertions)` 를 함의하는 정의를 빼고 남은 것이
/// 정확히 하나여야 한다. release 정의는 보존소 없이 창 필요 단계만 부르며, 그래도 되는 근거는
/// [`the_release_layers_hand_every_request_to_routing`] 이 따로 대조한다.
/// 재는 변이: `#[cfg(any())]` 셋째 정의를 더하면 정의가 둘 남아 실패한다.
fn debug_build_body(src: &str, signature: &str) -> Option<String> {
    let mut defs: Vec<_> = fn_definitions_of(src, signature)
        .into_iter()
        .filter(|d| !attrs_imply(&d.attrs, "not(debug_assertions)"))
        .collect();
    assert!(
        defs.len() <= 1,
        "`{signature}` 의 debug 빌드 정의가 {}개다 — 어느 정의를 대조할지 정하라",
        defs.len()
    );
    defs.pop().map(|d| d.body)
}

/// release 빌드 정의 하나의 본문. `not(debug_assertions)` 를 함의하는 정의가 정확히 하나여야 한다.
fn release_build_body(src: &str, signature: &str) -> String {
    let mut defs: Vec<_> = fn_definitions_of(src, signature)
        .into_iter()
        .filter(|d| attrs_imply(&d.attrs, "not(debug_assertions)"))
        .collect();
    assert_eq!(
        defs.len(),
        1,
        "`{signature}` 의 release 빌드 정의가 하나가 아니다 — 어느 정의를 대조할지 정하라"
    );
    defs.pop().map(|d| d.body).unwrap_or_default()
}

fn attrs_imply(attrs: &str, needle: &str) -> bool {
    attrs.lines().any(|a| {
        a.strip_prefix("#[cfg(")
            .and_then(|r| r.strip_suffix(")]"))
            .is_some_and(|pred| crate::cfg_predicate::implies(pred, needle))
    })
}

fn call_args<'a>(src: &'a str, call: &str) -> Option<&'a str> {
    let at = src.find(call)? + call.len();
    let mut depth = 1usize;
    for (i, c) in src[at..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&src[at..at + i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// 직접 debug step을 부르는 우회를 금지하고 묶음 함수 안의 보존소 호출 위치를 비교한다.
#[test]
fn the_gui_debug_steps_run_behind_the_store() {
    let src = strip_comments(shipped(&read(GUI_DISPATCH)));
    let dispatch = fn_body(&src, "fn ipc_dispatch_command")
        .unwrap_or_else(|| panic!("{GUI_DISPATCH} 에서 `ipc_dispatch_command` 를 못 잘랐다"));
    assert!(dispatch.contains("self.dispatch_admitted(admitted, progress)"));
    let admitted = fn_body(&src, "fn dispatch_admitted(").expect("authorized routing");
    assert!(
        admitted.contains("ipc_step_debug_layers("),
        "dispatch 가 debug 묶음을 안 부른다"
    );
    for step in ["ipc_step_debug(", "ipc_step_window_required("] {
        assert!(
            !dispatch.contains(step) && !admitted.contains(step),
            "dispatch가 `{step}`을 debug 묶음 밖에서 부른다. 해당 호출이 키 보존소를 우회하지 않도록 묶음 함수로 전달한다."
        );
    }
    let layers = debug_build_body(&src, "fn ipc_step_debug_layers")
        .unwrap_or_else(|| panic!("{GUI_DISPATCH} 에서 `ipc_step_debug_layers` 를 못 잘랐다"));
    let store = layers
        .find("run_app_layer(")
        .expect("debug 묶음이 보존소(`run_app_layer`)를 안 부른다");
    for step in ["ipc_step_debug(", "ipc_step_window_required("] {
        let at = layers
            .find(step)
            .unwrap_or_else(|| panic!("debug 묶음이 `{step}` 를 안 부른다"));
        assert!(
            store < at,
            "debug 묶음이 보존소보다 `{step}` 를 먼저 부른다"
        );
    }
}

/// release 묶음은 보존소를 부르지 않는다. release 의 창 필요 단계는 아무것도 처리하지 않으므로
/// 요청은 모두 routing 으로 가고, 키는 거기서 보존된다: namespace 전달은 `forward_keeping_the_key`
/// (`src/app/ipc/routing.rs`), 호스트 라우팅은 `route_checked_request` 의 `idempotency::begin`·`finish`
/// (`src/adapters/ipc/handler.rs`). release 에서 창 필요 단계가 무언가를 처리하게 되면 이 근거가
/// 사라지므로 실패하고, 그때는 release 묶음도 debug 정의처럼 보존소 뒤로 옮긴다.
/// 재는 변이: release `ipc_step_window_required` 가 `IpcStep::Handled` 를 돌려주거나 release 묶음이
/// `ipc_step_debug(` 를 부르면 실패한다.
#[test]
fn the_release_layers_hand_every_request_to_routing() {
    let src = strip_comments(shipped(&read(GUI_DISPATCH)));
    let layers = release_build_body(&src, "fn ipc_step_debug_layers");
    if layers.contains("run_app_layer(") {
        return;
    }
    assert!(
        !layers.contains("ipc_step_debug("),
        "release 묶음이 보존소 없이 debug 단계를 부른다"
    );
    let window = strip_comments(shipped(&read(GUI_WINDOW_STEP)));
    let body = release_build_body(&window, "fn ipc_step_window_required");
    let code: String = body.split_whitespace().collect();
    assert_eq!(
        code, "{IpcStep::NotHandled}",
        "release `ipc_step_window_required` 가 요청을 처리한다. 보존소 없는 release 묶음을 \
         보존소 뒤로 옮긴다"
    );
}

/// namespace 전달이 보존소 밖에서 실행되면 멱등 키를 보존하지 못할 수 있어 인자 안에 있는지 확인한다.
#[test]
fn both_namespace_forwards_go_through_the_store() {
    for rel in [GUI_ROUTING, HEADLESS_DISPATCH] {
        let src = strip_comments(shipped(&read(rel)));
        assert_eq!(
            src.matches("forward_namespace_call(").count(),
            1,
            "{rel}: forward 자리가 하나가 아니다"
        );
        let args = call_args(&src, "forward_keeping_the_key(")
            .unwrap_or_else(|| panic!("{rel}: `forward_keeping_the_key` 를 안 부른다"));
        assert!(
            args.contains("forward_namespace_call("),
            "{rel}: `forward_namespace_call` 이 보존소 함수 밖에 있다"
        );
    }
}

fn top_level_args(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut from = 0usize;
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&args[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    if !args[from..].trim().is_empty() {
        out.push(&args[from..]);
    }
    out
}

fn closure_parts(arg: &str) -> Option<(&str, &str)> {
    let s = arg.trim();
    let s = s.strip_prefix("move").map_or(s, str::trim_start);
    let s = s.strip_prefix('|')?;
    let end = s.find('|')?;
    let param = s[..end].split(':').next()?.trim();
    Some((param, &s[end + 1..]))
}

struct StoreCall {
    rel: &'static str,
    scope_fn: Option<&'static str>,
    call: &'static str,
}

const STORE_CALLS: &[StoreCall] = &[
    StoreCall {
        rel: GUI_ROUTING,
        scope_fn: None,
        call: "forward_keeping_the_key(",
    },
    StoreCall {
        rel: HEADLESS_DISPATCH,
        scope_fn: None,
        call: "forward_keeping_the_key(",
    },
    StoreCall {
        rel: GUI_DISPATCH,
        scope_fn: Some("fn ipc_step_debug_layers"),
        call: "run_app_layer(",
    },
];

fn store_call_args(site: &StoreCall) -> Vec<String> {
    let masked = mask_non_code(shipped(&read(site.rel)));
    let scope = match site.scope_fn {
        Some(sig) => debug_build_body(&masked, sig)
            .unwrap_or_else(|| panic!("{}: `{sig}` 본문을 못 잘랐다", site.rel)),
        None => masked,
    };
    let args = call_args(&scope, site.call)
        .unwrap_or_else(|| panic!("{}: `{}` 를 안 부른다", site.rel, site.call));
    top_level_args(args)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// 키를 제거하고 응답을 기록하는 명령 대신 바깥 명령을 쓰지 않는지 이름으로 검사한다. shadowing과 값의 흐름까지 해석하지 않는다.
#[test]
fn the_relay_closure_uses_only_its_own_argument() {
    for site in STORE_CALLS {
        let args = store_call_args(site);
        assert!(
            args.len() >= 3,
            "{}의 `{}` 호출 인자를 {}개만 읽었다. 추출을 확인한다: {args:?}",
            site.rel,
            site.call,
            args.len()
        );
        let outer = args[1].trim();
        assert!(
            !outer.is_empty() && outer.chars().all(|c| c.is_alphanumeric() || c == '_'),
            "{}: 보존소에 넘기는 명령이 바인딩 하나가 아니다(`{outer}`) — 이 가드의 전제가 깨졌다",
            site.rel
        );
        let last = args.last().expect("길이를 위에서 쟀다");
        let (param, body) = closure_parts(last).unwrap_or_else(|| {
            panic!(
                "{}: 마지막 인자가 `|인자| 본문` closure 가 아니다: `{}`",
                site.rel,
                last.trim()
            )
        });
        assert!(
            !param.starts_with('_') && !word_positions(body, param).is_empty(),
            "{}의 relay 클로저가 인자 `{param}`을 사용하지 않는다. 키를 제거한 명령과 응답 기록 경로를 사용해야 한다.",
            site.rel
        );
        assert!(
            word_positions(body, outer).is_empty(),
            "{}의 relay 클로저가 바깥 명령 `{outer}`를 쓴다. 원래 응답 경로로 결과를 보내지 않도록 전달받은 `{param}`을 사용한다.",
            site.rel
        );
    }
}

/// 처리 결과를 무조건 handled로 판단하지 않도록 인자와 Handled 이름의 존재를 확인한다. 두 값의 실제 비교까지 증명하지는 않는다.
#[test]
fn the_debug_layers_judge_handled_by_the_step() {
    let site = STORE_CALLS
        .iter()
        .find(|s| s.rel == GUI_DISPATCH)
        .expect("위 표에 debug 묶음이 있다");
    let args = store_call_args(site);
    // run_app_layer의 넷째 인자가 handled 판정이다.
    assert_eq!(
        args.len(),
        5,
        "{}: `run_app_layer` 인자가 다섯이 아니다 — 시그니처가 바뀌었으면 이 가드를 같이 고친다: {args:?}",
        site.rel
    );
    let (param, body) = closure_parts(&args[3]).unwrap_or_else(|| {
        panic!(
            "{}: 판정 인자가 closure 가 아니다: `{}`",
            site.rel,
            args[3].trim()
        )
    });
    assert!(
        !param.starts_with('_') && !word_positions(body, param).is_empty(),
        "{}의 handled 판정 클로저가 결과 인자 `{param}`을 사용하지 않는다",
        site.rel
    );
    // 경로 내부 공백은 무시하되 HandledDirty와 같은 다른 식별자는 제외한다.
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let handled = !word_positions(&compact, "IpcStep::Handled").is_empty();
    assert!(
        handled,
        "{}: 판정 closure 가 `IpcStep::Handled` 를 안 본다: `{}`",
        site.rel,
        body.trim()
    );
}
