//! 멱등 키의 지원 버전 선언을 GUI·헤드리스 라우터의 메서드 목록과 대조한다.
//! 잘못된 버전을 선언하면 클라이언트가 키를 보존하지 않는 서버에 재시도를 보낼 수 있다.
//! GUI app의 Mutate는 버전 2, GUI debug와 namespace 전달 경로는 버전 3을 요구한다.
//! 헤드리스 app 가로채기도 버전 1로 선언돼서는 안 된다.
//!
use std::collections::BTreeSet;

use tasty_ipc::method_meta::{
    DEBUG_METHODS, KEY_KEPT_BY_APP_LAYER, KEY_KEPT_ON_EVERY_HOST_PATH, KeyContract, METHOD_TABLE,
    MethodEffect, MethodMeta,
};

use tasty_doc_guards::ipc_source::{headless_dispatch_code, method_literals, read, shipped};
use tasty_doc_guards::match_arms::fn_body;
use tasty_doc_guards::source_text::strip_comment_lines as strip_comments;

const GUI_DISPATCH: &str = "src/app/requests_in/ipc.rs";
const HEADLESS_DISPATCH: &str = "src/boot/headless_dispatch.rs";
const GUI_APP_STEP: &str = "src/app/requests_in/ipc/app_methods.rs";
const GUI_APP_FN: &str = "fn ipc_step_app_methods";
const GUI_GLOBAL_STEP: &str = "src/app/dispatch/list_global.rs";
/// App 단계가 이름을 직접 견주지 않고 넘기는 설정 문서 메서드.
const SETTINGS_DOCUMENT_STEP: &str = "src/adapters/ipc/handler/settings_document.rs";
/// GUI debug 메서드 이름을 수집할 파일들.
const GUI_DEBUG_STEPS: &[&str] = &["src/app/requests_in/ipc/debug_methods.rs", GUI_WINDOW_STEP];
const GUI_WINDOW_STEP: &str = "src/app/requests_in/ipc/window_required.rs";

fn table() -> impl Iterator<Item = &'static (&'static str, MethodMeta)> {
    METHOD_TABLE.iter().chain(DEBUG_METHODS)
}

fn mutating(literals: &BTreeSet<String>) -> BTreeSet<&'static str> {
    table()
        .filter(|(_, m)| m.effect == MethodEffect::Mutate)
        .map(|(name, _)| *name)
        .filter(|name| {
            literals.iter().any(|lit| {
                if lit.ends_with('.') {
                    name.starts_with(lit.as_str())
                } else {
                    lit == name
                }
            })
        })
        .collect()
}

fn declared(pred: impl Fn(KeyContract) -> bool) -> BTreeSet<&'static str> {
    table()
        .filter(|(_, m)| pred(m.key_contract))
        .map(|(name, _)| *name)
        .collect()
}

fn kept_by_app_layer(c: KeyContract) -> bool {
    c == KeyContract::Kept {
        since: KEY_KEPT_BY_APP_LAYER,
    }
}

fn kept_on_every_host_path(c: KeyContract) -> bool {
    c == KeyContract::Kept {
        since: KEY_KEPT_ON_EVERY_HOST_PATH,
    }
}

fn gui_app_step_mutations() -> BTreeSet<&'static str> {
    let src = read(GUI_APP_STEP);
    let body = fn_body(&src, GUI_APP_FN)
        .unwrap_or_else(|| panic!("{GUI_APP_STEP} 에서 `{GUI_APP_FN}` 본문을 못 잘랐다"));
    let mut mutations = mutating(&method_literals(&strip_comments(&body)));
    let global = read(GUI_GLOBAL_STEP);
    let body = fn_body(&global, "fn dispatch_list_global")
        .expect("global engine dispatcher must remain visible to the contract guard");
    mutations.extend(mutating(&method_literals(&strip_comments(&body))));
    let document = read(SETTINGS_DOCUMENT_STEP);
    let body = fn_body(&document, "fn dispatch")
        .expect("the settings document dispatcher must remain visible to the contract guard");
    mutations.extend(mutating(&method_literals(&strip_comments(&body))));
    mutations
}

fn gui_debug_step_mutations() -> BTreeSet<&'static str> {
    let mut lits = BTreeSet::new();
    for rel in GUI_DEBUG_STEPS {
        let src = read(rel);
        lits.extend(method_literals(&strip_comments(shipped(&src))));
    }
    mutating(&lits)
}

#[test]
fn the_app_layer_mutations_are_exactly_the_names_kept_from_version_two() {
    let answered = gui_app_step_mutations();
    assert!(
        answered.len() >= 6,
        "app_methods에서 Mutate를 {}개만 읽었다. 추출 범위를 확인한다: {answered:?}",
        answered.len()
    );
    let declared = declared(kept_by_app_layer);
    assert_eq!(
        answered, declared,
        "App 층이 끝내는 Mutate(왼쪽)와 판 {KEY_KEPT_BY_APP_LAYER} 선언(오른쪽)이 다르다. \
         App 층에 Mutate 를 더했으면 표에서 `.kept_by_app_layer()` 를 붙이고, engine \
         라우터로 옮겼으면 뗀다"
    );
}

/// release 빌드에서는 debug 표가 비어 양쪽 집합이 비는 것을 허용한다.
#[test]
fn the_debug_step_mutations_are_exactly_the_debug_names_kept_from_version_three() {
    let answered = gui_debug_step_mutations();
    if cfg!(debug_assertions) {
        assert!(
            !answered.is_empty(),
            "debug step의 Mutate를 찾지 못했다. 추출 범위를 확인한다."
        );
    }
    let declared: BTreeSet<&'static str> = DEBUG_METHODS
        .iter()
        .filter(|(_, m)| kept_on_every_host_path(m.key_contract))
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        answered, declared,
        "GUI debug step 이 끝내는 Mutate(왼쪽)와 debug 표의 판 {KEY_KEPT_ON_EVERY_HOST_PATH} \
         선언(오른쪽)이 다르다. debug step 에 Mutate 를 더했으면 표에서 \
         `.kept_on_every_host_path()` 를 붙인다"
    );
}

#[test]
fn a_headless_app_layer_mutation_is_never_declared_kept_from_version_one() {
    let answered = mutating(&method_literals(&headless_dispatch_code()));
    assert!(
        answered.contains("plugin.request_permission"),
        "헤드리스 app에서 plugin.request_permission을 찾지 못했다. 추출 범위를 확인한다: {answered:?}"
    );
    for name in answered {
        let contract = table()
            .find(|(n, _)| *n == name)
            .map(|(_, m)| m.key_contract)
            .expect("mutating() 은 표의 이름만 낸다");
        assert!(
            kept_by_app_layer(contract) || kept_on_every_host_path(contract),
            "{name}: 헤드리스 App 층이 끝내는데 {contract:?} 로 선언됐다"
        );
    }
}

#[test]
fn journal_key_declarations_match_the_connected_structural_resolver() {
    use tasty_ipc::method_meta::KEY_KEPT_IN_STRUCTURE_JOURNAL;
    // Named resolver/dispatch bodies only: this checks literal coverage and connection tokens,
    // not whether every branch reaches durable completion at runtime.
    let mut implemented = BTreeSet::new();
    for (path, function) in [
        ("src/app/journal/commands/category.rs", "fn resolve("),
        ("src/app/journal/commands/workspace.rs", "fn resolve("),
        ("src/app/journal/commands.rs", "fn resolve_ipc_for_engine("),
        ("src/app/journal/commands/close.rs", "fn is_close_method("),
        ("src/app/journal/commands/local.rs", "fn resolve_local("),
        (
            "src/app/journal/commands/headless.rs",
            "fn resolve_headless_requests(",
        ),
    ] {
        let source = strip_comments(shipped(&read(path)));
        let body = fn_body(&source, function).expect("structural resolver body");
        implemented.extend(method_literals(&body));
        // split is the one public structural name without a dot.
        if body.contains("\"split\"") {
            implemented.insert("split".to_owned());
        }
    }
    implemented.retain(|method| METHOD_TABLE.iter().any(|(name, _)| name == method));
    // A terminal respawn enters the journal only when the caller sets cwd.
    assert!(implemented.remove("terminal.respawn"));
    for (path, function, calls) in [
        (
            "src/app/journal/commands/headless.rs",
            "fn resolve_headless_requests(",
            &["resolve_local("][..],
        ),
        (
            "src/app/journal/commands/view_completion.rs",
            "fn resolve_one_journal_request(",
            &["advance_on_sessions(", "continue_journal_request("][..],
        ),
        (
            "src/app/journal/commands/view_completion.rs",
            "fn continue_journal_request(",
            &["resolve_with_defaults("][..],
        ),
        (
            "src/app/journal/commands/session_route.rs",
            "fn resolve_with_defaults(",
            &["resolve_local("][..],
        ),
        (
            "src/app/journal/commands/session_route.rs",
            "fn advance_on_sessions(",
            &["session_route(", "resolve_local("][..],
        ),
        (
            "src/app/journal/commands/local.rs",
            "fn resolve_local(",
            &[
                "resolve_public_creation(",
                "resolve_preset(",
                "resolve_workspace_creation(",
                "resolve_ipc_for_engine(",
            ][..],
        ),
        (
            "src/app/journal/commands.rs",
            "fn resolve_ipc_for_engine(",
            &[
                "close::is_close_method(",
                "resolve_close(",
                "resolve_wake(",
                "tab::move_public(",
                "workspace::resolve(",
                "category::resolve(",
            ][..],
        ),
    ] {
        let source = strip_comments(shipped(&read(path)));
        let body = fn_body(&source, function).expect("connected resolver body");
        for call in calls {
            assert!(body.contains(call), "{function} no longer connects {call}");
        }
    }
    let advertised = declared(|contract| {
        contract
            == KeyContract::Kept {
                since: KEY_KEPT_IN_STRUCTURE_JOURNAL,
            }
    });
    assert_eq!(
        advertised.len(),
        23,
        "this resolver must cover every advertised journal method"
    );
    assert_eq!(
        advertised
            .iter()
            .map(|method| method.to_string())
            .collect::<BTreeSet<_>>(),
        implemented
    );
    let gateway = strip_comments(shipped(&read("src/app/requests_in/request_gate.rs")));
    let owner = fn_body(&gateway, "fn admit_on_session(").expect("engine admission");
    assert!(
        owner
            .find("prepare_ipc(")
            .zip(owner.find("admit_prepared("))
            .is_some_and(|(prepare, check)| prepare < check)
    );
    let prepared = fn_body(&gateway, "fn admit_prepared(").expect("prepared authorization");
    assert!(prepared.contains("gate::decide_scoped("));
    for (path, function, gate, routing) in [
        (
            GUI_DISPATCH,
            "fn ipc_dispatch_command",
            "request_gate::admit_prepared(",
            "ipc_step_routing(",
        ),
        (
            HEADLESS_DISPATCH,
            "fn dispatch_command",
            "request_gate::admit_on_session(",
            "request_resource_id(",
        ),
    ] {
        let source = strip_comments(shipped(&read(path)));
        let mut body = fn_body(&source, function).expect("IPC dispatch body");
        if path == GUI_DISPATCH {
            assert!(body.contains("self.dispatch_admitted(admitted, progress)"));
            body.push_str(
                &fn_body(&source, "fn dispatch_admitted(").expect("authorized GUI routing"),
            );
        }
        assert!(
            journal_before_targets(&body, gate, routing),
            "{path}: current gate -> journal admission -> target routing"
        );
        assert!(!journal_before_targets(
            &body.replace("admit_ipc(", "bypassed("),
            gate,
            routing
        ));
        let reordered = format!("request_resource_id(); {body}");
        if routing == "request_resource_id(" {
            assert!(!journal_before_targets(&reordered, gate, routing));
        }
    }
}

fn journal_before_targets(body: &str, gate: &str, routing: &str) -> bool {
    match (body.find(gate), body.find("admit_ipc("), body.find(routing)) {
        (Some(gate), Some(admit), Some(route)) => gate < admit && admit < route,
        _ => false,
    }
}
