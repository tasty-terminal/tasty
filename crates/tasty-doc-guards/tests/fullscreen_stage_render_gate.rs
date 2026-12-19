//! 전체화면 무대의 렌더 분기 순서와 캡처·화면 제출·격자 유지 경로를 소스에서 확인한다.
//! 서피스 캡처는 무대 분기 전에 처리하고, 원본 레이아웃 갱신은 무대 중 생략해야 한다.
//! 무대 화면의 window 캡처와 present는 유지한다. 무대 화면도 prepare_surface_frame이 부르는
//! GpuState::prepare_frame이 그리므로 prepare_surface_frame은 무대 상태를 보지 않는다.
//! attach 구독자 중계(redraw_main_window의 relay_subscribed_mesh)와 그 프레임을 만들게 하는 컨텍스트 전송
//! (prepare_render_inputs)은 무대 중에도 계속한다. 두 검사는 호출 앞의 코드가 무대 상태를 읽는지만 본다. 호출한 함수의
//! 본문, 두 함수를 부르는 쪽, 실제 전송은 검사하지 않는다.
//! 무대 상태는 레이아웃에 저장하지 않는다. 이 검사는 core/layout_persistence만 확인하고
//! app/persistence와 명시적인 프리셋 캡처는 검사하지 않는다.
//! 같은 redraw 함수의 순서에 의존하는 모달 열기 요청 처리도 함께 확인한다.
//! GPU 동작 자체가 아닌 호출·조건 문자열과 위치를 검사한다.

// 이유: 테스트의 반환값 무시는 제품 코드의 lint 예외 명부에 포함하지 않는다.
#![allow(clippy::let_underscore_must_use)]

use std::path::{Path, PathBuf};
use tasty_doc_guards::floored_walk::{Descend, Floor, Walked, walk_with_floor};
use tasty_doc_guards::local_path::LocalPathExt as _;

fn repo_root() -> PathBuf {
    tasty_doc_guards::repo_root()
}

fn read(rel: &str) -> String {
    let p: PathBuf = repo_root().join_local(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn only_at(hay: &str, needle: &str, what: &str) -> usize {
    let n = hay.matches(needle).count();
    assert_eq!(
        n, 1,
        "{what}: `{needle}` 이 {n} 번 나온다 — 이 가드는 유일 출현을 전제한다. \
         구조가 바뀌었으면 가드도 함께 갱신하라."
    );
    hay.find(needle).expect("checked above")
}

/// 주석·리터럴을 마스킹한 괄호 경계로 지정 함수만 읽는다.
fn fn_body<'a>(src: &'a str, header: &str) -> &'a str {
    let code = tasty_doc_guards::source_text::mask_non_code_aligned(src);
    let start = only_at(&code, header, "함수 시그니처");
    let open = start + code[start..].find('{').expect("function opening brace");
    let close =
        tasty_doc_guards::match_arms::matching_close(&code, open).expect("function closing brace");
    &src[open + 1..close]
}

#[test]
fn stage_branch_sits_between_offscreen_capture_and_layout() {
    let src = read("src/gfx/gpu.rs");
    let frame = read("src/app/view_frame.rs");
    let body = fn_body(&frame, "fn redraw_main_window(");
    let capture = only_at(
        body,
        "main.base.gpu.capture_surface(capture)",
        "offscreen 캡처",
    );
    let prepare = only_at(
        body,
        "view.prepare_surface_frame(",
        "무대 및 일반 프레임 준비",
    );
    assert!(capture < prepare);
    // 무대 분기는 지금 무대 상태로 고른다(`MainViewState::pass_draws_stage`). 몫 노드가 그 화면에 없는 패스의 입력은 패스 입력을 꺼낸 자리에서 뺀다
    // (`MainViewState::drop_input_without_its_node`).
    let branch = only_at(&src, "if state.pass_draws_stage() {", "무대 분기");
    let resize = only_at(&src, "self.prepare_layout(", "배경 레이아웃 계산");
    assert!(
        branch < resize,
        "무대 분기가 배경 레이아웃 계산 뒤로 밀렸다."
    );
}

#[test]
fn stage_frame_keeps_window_capture_and_present() {
    let src = read("src/gfx/gpu.rs");
    assert!(fn_body(&src, "fn render_fullscreen_stage(").contains("surfaces: None"));
    assert!(fn_body(&src, "fn submit_frame(").contains("MainView::paint("));
    let composition = read("crates/tasty-view/src/composition.rs");
    let stage = fn_body(&composition, "fn paint<")
        .split("return None;")
        .next()
        .unwrap();
    assert!(stage.contains("layers.capture_and_present(output, true);"));
    let adapter = read("src/gfx/gpu/window_layers.rs");
    let present = fn_body(&adapter, "fn capture_and_present(");
    assert!(
        present.contains("pending_screenshot.take()")
            && present.contains("self.gpu.present_surface(output)")
    );
}

#[test]
fn prepare_surface_frame_has_no_stage_early_return() {
    let src = read("src/view/main/redraw.rs");
    let body = fn_body(&src, "fn prepare_surface_frame(");
    assert!(
        !body.contains("fullscreen_stage"),
        "prepare_surface_frame이 무대를 참조한다. 무대 화면은 이 함수가 부르는 GpuState::prepare_frame의 무대 분기가 그린다. \
         여기서 빠져나가면 무대 프레임이 나오지 않고 finish_surface_frame의 마무리도 불리지 않는다."
    );
}

/// 주석·리터럴을 가린 코드가 무대 상태를 읽는지. `FocusNode::Stage`도 잡도록 대소문자를 가리지 않는다.
fn reads_stage(code: &str) -> bool {
    code.to_ascii_lowercase().contains("stage")
}

/// 로컬 무대 중에도 attach 구독자는 mesh를 받아야 한다. 중계를 부르기 전의 코드가 무대 상태를 읽지 않는지 본다.
#[test]
fn subscriber_mesh_relay_is_not_gated_by_the_stage() {
    let src = read("src/app/view_frame.rs");
    let code = tasty_doc_guards::source_text::mask_non_code_aligned(&src);
    let body = fn_body(&code, "fn redraw_main_window(");
    let relay = only_at(body, "relay_subscribed_mesh(", "attach 구독자 mesh 중계");
    assert!(
        !reads_stage(&body[..relay]),
        "redraw_main_window가 relay_subscribed_mesh 앞에서 무대 상태를 읽는다. 무대로 빠져나가거나 중계를 건너뛰면 \
         로컬 전체화면이 원격 구독자의 화면 갱신을 멈춘다. 무대 분기는 GpuState::prepare_frame에 두고, \
         무대 상태를 읽어야 하면 중계 뒤에서 읽는다."
    );
}

/// 구독자 중계는 로컬 플러그인이 그린 프레임을 전달한다. 그 프레임을 만들게 하는 컨텍스트와, 이쪽 mirror surface의
/// 크기·테마·포커스·입력을 원격 호스트로 보내는 컨텍스트는 무대 중에도 보내야 하므로, 두 전송 앞의 코드가 무대 상태를 읽지 않는지 본다.
#[test]
fn mesh_context_forwarding_is_not_gated_by_the_stage() {
    let src = read("src/view/main/redraw.rs");
    let code = tasty_doc_guards::source_text::mask_non_code_aligned(&src);
    let body = fn_body(&code, "fn prepare_render_inputs(");
    let local = only_at(
        body,
        "forward_egui_mesh_context(",
        "로컬 플러그인 컨텍스트 전송",
    );
    let mirror = only_at(
        body,
        "forward_attach_mesh_context(",
        "mirror surface의 원격 호스트로 컨텍스트 전송",
    );
    assert!(
        !reads_stage(&body[..local.max(mirror)]),
        "prepare_render_inputs가 mesh 컨텍스트 전송 앞에서 무대 상태를 읽는다. 무대로 빠져나가면 로컬 플러그인이 새 mesh를 \
         만들지 않아 attach 구독자에게 중계할 프레임이 없고, mirror surface의 원격 호스트는 크기·테마·포커스·입력을 받지 못한다. \
         무대 분기는 GpuState::prepare_frame에 두고, 무대 상태를 읽어야 하면 두 전송 뒤에서 읽는다."
    );
}

#[test]
fn terminal_resize_request_is_gated_in_prepare_redraw() {
    let src = read("src/view/main/redraw.rs");
    let body = fn_body(&src, "fn prepare_redraw(");
    assert!(
        body.contains("if !self.state.fullscreen_stage_active() {")
            && body
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
                .contains("self.state.resize_all("),
        "`prepare_redraw` 의 `state.resize_all` 가 무대 게이트를 잃었다 — 무대 중 \
         창 크기가 바뀌면 원본 grid 가 따라가 리플로우된다."
    );
}

/// 모달 열기 요청은 prepare_surface_frame 안의 egui 처리에서 설정된다.
/// 요청 처리가 render 뒤에 있으면 같은 프레임에서 설정·해제가 끝나 다른 입력 이벤트가 요청 상태를 볼 수 없다.
/// 여기서는 처리 순서만 확인하며 실제 지속 시간과 설정 함수의 호출 경로는 검증하지 않는다.
#[test]
fn the_modal_open_latch_is_cleared_before_the_pass_that_sets_it() {
    let src = read("src/view/main/redraw.rs");
    let body = fn_body(&src, "fn prepare_redraw(");

    body.find("self.dispatch_pending_modal_opens();").expect(
        "prepare_redraw에서 모달 열기 요청 처리를 찾지 못했다. 요청 상태가 남아 입력을 계속 차단하지 않는지 확인한다.",
    );
    let frame = read("src/app/view_frame.rs");
    let prepare = only_at(&frame, "view.prepare_redraw(", "입력/레이아웃 준비");
    let render = only_at(&frame, "view.prepare_surface_frame(", "렌더 호출");
    assert!(
        prepare < render,
        "모달 열기 요청 처리가 prepare_surface_frame 뒤에 있다. 같은 redraw에서 요청 설정과 해제가 끝나면 다른 입력 이벤트가 요청 상태를 볼 수 없다. 순서를 복원하거나 요청 상태를 읽는 경로와 계약을 함께 재검토한다."
    );
}

#[test]
fn window_resize_does_not_touch_the_grid_during_a_stage() {
    let src = read("src/view/main.rs");
    let classification = read("crates/tasty-view/src/main_input.rs");
    assert!(fn_body(&classification, "fn run_receiver(").contains("ViewAction::ResizeSurface"));
    assert!(fn_body(&src, "fn handle_engine_event(").contains("MainView::handle_event("));
    let app = read("src/app/view_frame.rs");
    let resize = fn_body(&app, "fn resize_main_surface(");
    assert!(
        only_at(resize, "resize_native_surface", "VM GPU resize")
            < only_at(resize, "apply_window_geometry", "terminal geometry")
    );
    assert!(fn_body(&src, "fn resize_native_surface(").contains("self.base.gpu.resize(new_size);"));
    let arm = fn_body(&src, "fn apply_window_geometry(");
    let gate = only_at(
        arm,
        "if self.state.fullscreen_stage_active() {",
        "stage grid hold",
    );
    for after_gate in ["GeometryEffect::DefaultGrid {", ".resize_all("] {
        let at = arm
            .find(after_gate)
            .unwrap_or_else(|| panic!("resize 이벤트 arm 에 `{after_gate}` 가 없다"));
        assert!(
            at > gate,
            "`{after_gate}` 가 무대 게이트 밖에 있다 — 무대 중에도 grid 가 재계산된다."
        );
    }
}

/// 무대는 저장 대상이 아니다. 레이아웃 영속화의 모듈 파일과 하위 디렉터리를 모두 검사한다.
const PERSISTENCE_FLOOR: Floor = Floor {
    min: 4,
    measured: 6,
    measured_on: "2026-09-08",
    counted_on: tasty_doc_guards::floored_walk::CountedOn::LaneTip("ee7a32349"),
    why_this_gap: "레이아웃 영속화 모듈의 Rust 파일은 2026-09-08의 ee7a32349에서 6개였다. 당시 형제 모듈 3272커밋의 한 변경에서 파일 수가 움직인 최대 단위 1을 기준으로 여유 2를 뒀다. 모듈을 하나의 파일로 합치는 변경은 이 범위를 넘으므로 실제 재구성과 수집 실패를 구별해 다시 측정해야 한다.",
};

/// 모듈 파일과 같은 이름의 디렉터리를 함께 수집하도록 상위 core에서 시작해 접두어로 좁힌다.
fn persistence_sources(root: &Path, floor: &Floor) -> Result<Vec<Walked>, String> {
    walk_with_floor(
        &root.join_local("src/core"),
        root,
        floor,
        Descend::SkipBuildCaches,
        &|found| found.rel.starts_with("src/core/layout_persistence") && found.rel.ends_with(".rs"),
    )
}

/// 무대 식별자 문자열의 참조를 찾는다. 실제 직렬화 여부를 분석하지는 않는다.
fn mentions_stage(text: &str) -> bool {
    text.contains("fullscreen_stage")
}

fn stage_referencing(files: &[Walked]) -> Vec<String> {
    let mut hits = Vec::new();
    for found in files {
        let text = std::fs::read_to_string(&found.path)
            .unwrap_or_else(|e| panic!("read {}: {e}", found.path.display()));
        if mentions_stage(&text) {
            hits.push(found.rel.clone());
        }
    }
    hits
}

#[test]
fn stage_state_is_not_persisted() {
    let root = repo_root();
    let files =
        persistence_sources(&root, &PERSISTENCE_FLOOR).unwrap_or_else(|why| panic!("{why}"));
    let hits = stage_referencing(&files);
    assert!(
        hits.is_empty(),
        "레이아웃 영속화에서 무대 참조를 찾았다: {hits:?}. 무대는 저장 대상이 아니다."
    );
}

#[test]
fn the_persistence_scan_reacts_to_a_planted_reference() {
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("persistence-scan");
    let base = scratch.path().to_path_buf();
    let module_dir = base.join_local("src/core/layout_persistence");
    std::fs::create_dir_all(&module_dir).expect("픽스처 디렉토리");

    let plain = [
        (
            base.join_local("src/core/layout_persistence.rs"),
            "pub mod schema;\n",
        ),
        (module_dir.join_local("capture.rs"), "fn capture() {}\n"),
        (module_dir.join_local("restore.rs"), "fn restore() {}\n"),
        (module_dir.join_local("schema.rs"), "struct Snapshot;\n"),
    ];
    for (path, text) in &plain {
        std::fs::write(path, text).expect("픽스처 파일");
    }
    std::fs::write(
        base.join_local("src/core/state.rs"),
        "let x = fullscreen_stage_active();\n",
    )
    .expect("접두사 밖 파일");

    let probe = Floor {
        min: 2,
        measured: 4,
        measured_on: "2026-09-06",
        counted_on: tasty_doc_guards::floored_walk::CountedOn::SyntheticTree,
        why_this_gap: "픽스처는 이 시험이 방금 만든 것이라 모수가 코드와 함께만 움직인다 — \
                       그래도 하한을 실측보다 낮게 두는 것은 이 자리의 물음이 파일 수가 \
                       아니라 순회가 살아 있는가이기 때문이다.",
    };

    let clean = persistence_sources(&base, &probe).expect("픽스처 순회가 하한에 걸렸다");
    assert_eq!(
        clean.len(),
        4,
        "픽스처에서 모은 수가 다르다 — 접두사가 모듈 밖까지 집었거나 못 미쳤다: {:?}",
        clean.iter().map(|f| f.rel.clone()).collect::<Vec<_>>()
    );
    assert!(
        stage_referencing(&clean).is_empty(),
        "무대를 안 쓰는 픽스처에서 위반이 나왔다 — 판정이 아무거나 집는다"
    );

    std::fs::write(
        module_dir.join_local("restore.rs"),
        "fn restore(s: &Snapshot) { s.fullscreen_stage; }\n",
    )
    .expect("참조 심기");
    let planted = persistence_sources(&base, &probe).expect("픽스처 순회가 하한에 걸렸다");
    assert_eq!(
        stage_referencing(&planted),
        vec!["src/core/layout_persistence/restore.rs".to_string()],
        "합성 입력에 추가한 무대 참조를 검출하지 못했다"
    );
}

/// 프레임 안 배치 확정(R9): 일반 프레임은 배치·기본 격자 단계(`settle_frame_grid`, 배치를 먼저 정한다)를 PTY 격자
/// 스윕(`resize_all`)보다 앞에 둔다. halt 화면은 `prepare_redraw` 없이 배치만 정하고 그 뒤에 렌더를 준비하며, PTY
/// 격자·기본 격자는 건드리지 않는다. 배치·격자 계산 자체는 `src/state/frame_layout_tests.rs`가 본다.
#[test]
fn the_frame_settles_the_bay_layout_before_the_grids_and_the_halted_frame_only_the_layout() {
    let redraw = read("src/view/main/redraw.rs");
    let prepare = tasty_doc_guards::source_text::mask_non_code_aligned(fn_body(
        &redraw,
        "fn prepare_redraw(",
    ));
    let grid = only_at(
        &prepare,
        "self.resync_default_grid(engine, rescaled);",
        "배치·기본 격자",
    );
    let sweep = only_at(&prepare, ".resize_all(", "PTY 격자 스윕");
    assert!(
        grid < sweep,
        "배치·기본 격자 단계가 PTY 격자 스윕 뒤로 밀렸다."
    );
    assert!(!prepare.contains("settle_bay_layout("));
    let resync = fn_body(&redraw, "fn resync_default_grid(");
    only_at(resync, ".settle_frame_grid(", "배치·기본 격자 단계");

    let halt = read("src/app/halt_frame.rs");
    let halted = tasty_doc_guards::source_text::mask_non_code_aligned(fn_body(
        &halt,
        "fn handle_halted_window_event(",
    ));
    let settle = only_at(
        &halted,
        "main.state.settle_bay_layout(engine.settings);",
        "halt 화면 배치 확정",
    );
    let render = only_at(
        &halted,
        "main.prepare_surface_frame(",
        "halt 화면 렌더 준비",
    );
    assert!(settle < render, "halt 화면이 배치를 렌더 준비 뒤에 정한다.");
    for grid in [
        "prepare_redraw(",
        "settle_frame_grid(",
        "resize_all(",
        "DefaultGrid",
    ] {
        assert!(
            !halted.contains(grid),
            "halt 화면이 격자를 건드린다: {grid}"
        );
    }
}

#[test]
fn body_reader_does_not_borrow_calls_from_the_next_method() {
    let source =
        "impl X { pub(crate) fn prepare() { let _ = \"}\"; } pub(crate) fn finish() { poll(); } }";
    assert!(!fn_body(source, "fn prepare(").contains("poll()"));
    assert!(fn_body(source, "fn finish(").contains("poll()"));
}
