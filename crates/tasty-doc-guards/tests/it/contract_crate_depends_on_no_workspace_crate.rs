//! `tasty-contract`는 task를 돌리는 쪽과 task를 잇는 쪽이 함께 쓰는 값의 어휘다. 어느 쪽 crate도
//! 의존하지 않아야 두 쪽이 서로를 거치지 않고 같은 타입을 쓴다(docs/architecture/index.md).
//! 매니페스트의 `[dependencies]`와 타깃별 의존만 읽는다. dev 의존과 전이 의존은 보지 않는다.

use tasty_doc_guards::crate_layers::{crate_dir_names, internal_deps};
use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::repo_root;

fn workspace_deps_of(name: &str, known: &[String]) -> Vec<String> {
    let manifest = repo_root()
        .join_local("crates")
        .join_local(name)
        .join_local("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .unwrap_or_else(|e| panic!("read {}: {e}", manifest.display()));
    internal_deps(&text, known)
}

#[test]
fn the_contract_crate_depends_on_no_workspace_crate() {
    let known = crate_dir_names(&repo_root());
    // 같은 판독기가 실제 내부 의존을 읽는지 먼저 본다. 판독이 비면 아래 단언이 뜻 없이 통과한다.
    let agent = workspace_deps_of("tasty-agent", &known);
    assert!(
        agent.iter().any(|dep| dep == "tasty-contract"),
        "tasty-agent의 매니페스트에서 tasty-contract 의존을 읽지 못했다: {agent:?}. 의존을 실제로 \
         없앴다면 이 대조를 tasty-contract를 쓰는 다른 crate로 바꾼다."
    );
    let contract = workspace_deps_of("tasty-contract", &known);
    assert!(
        contract.is_empty(),
        "tasty-contract가 workspace crate에 의존한다: {contract:?}. 이 crate는 순수 값 타입만 두고 \
         task 쪽(tasty-agent)과 workflow 쪽이 함께 쓴다. 필요한 것은 이 crate로 옮기거나 쓰는 쪽에 둔다."
    );
}
