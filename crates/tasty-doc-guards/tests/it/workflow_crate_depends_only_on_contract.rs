//! `tasty-workflow`는 task를 잇는 쪽의 순수 엔진이다. task를 돌리는 쪽과 저장소는 이 crate의 port로만
//! 만나고, workspace crate 가운데 함께 쓰는 값의 어휘(`tasty-contract`)만 의존한다
//! (docs/architecture/index.md). 매니페스트의 `[dependencies]`와 타깃별 의존만 읽는다.

use tasty_doc_guards::crate_layers::{crate_dir_names, internal_deps};
use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::repo_root;

#[test]
fn the_workflow_crate_depends_only_on_the_contract_crate() {
    let manifest = repo_root()
        .join_local("crates")
        .join_local("tasty-workflow")
        .join_local("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .unwrap_or_else(|e| panic!("read {}: {e}", manifest.display()));
    let deps = internal_deps(&text, &crate_dir_names(&repo_root()));
    assert_eq!(
        deps,
        ["tasty-contract"],
        "tasty-workflow의 workspace 의존은 tasty-contract 하나여야 한다. task 쪽이나 저장소에서 필요한 \
         것은 이 crate의 port(TaskRuns·RunStore)에 더하고 쓰는 쪽이 구현한다."
    );
}
