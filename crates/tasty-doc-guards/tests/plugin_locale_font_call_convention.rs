//! 호스트에서 언어팩 글꼴을 설치하는 곳이 넘겨받은 글꼴 번호를 읽어 넘기는지, 시스템 CJK 글꼴 후보가 한 파일에만
//! 있는지, 앱 글꼴 구성을 공유 함수 한 곳에서 만드는지 확인한다. 동일한 폰트를 사용하도록 하는 규약이며 실제 화면의
//! 글리프 렌더링까지 검사하지는 않는다. 호스트의 환경변수 정의는 src/boot/locale.rs의 font_env_path에 있다. 공식
//! egui 플러그인 소스의 같은 규약은 공식 플러그인 레포가 검사한다.

use std::path::Path;
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::floored_walk::{CountedOn, Descend, Floor, normalized_rel, walk_with_floor};
use tasty_doc_guards::repo_root;

/// 앱 글꼴 구성을 만드는 공유 함수의 파일. 언어팩 글꼴을 받은 번호 그대로 설치한다.
const SHARED_INSTALLER: &str = "crates/tasty-egui-theme/src/app_fonts.rs";
/// 호스트에서 언어팩 글꼴 번호를 읽어 공유 함수에 넘기는 파일.
const HOST_FACE_READER: &str = "src/gfx/gpu/fonts.rs";
/// 공유 함수를 부르는 진입점과, 공백을 뺀 소스에서 찾을 호출.
const ENTRY_POINTS: &[(&str, &str)] = &[
    (
        HOST_FACE_READER,
        "tasty_egui_theme::app_fonts::app_font_definitions(&language,pack)",
    ),
    (
        "src/adapters/ui/font_registry.rs",
        "crate::gfx::gpu::fonts::app_fonts()",
    ),
    (
        "crates/tasty-gallery/src/fonts.rs",
        "tasty_egui_theme::app_fonts::app_font_definitions(",
    ),
];

/// 공백을 뺀 소스에서 찾는다.
const FACE_FROM_THE_HOST: &str = "face:tasty_egui_theme::locale_font_face_from_env(),";
const FACE_PASSED_THROUGH: &str = "install_locale_font_fallback(&mutfonts,pack.path,pack.face)";

fn compact(file: &str) -> String {
    let src = std::fs::read_to_string(repo_root().join_local(file))
        .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
    src.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn every_locale_font_install_passes_the_face_number_from_the_host() {
    assert!(
        compact(SHARED_INSTALLER).contains(FACE_PASSED_THROUGH),
        "{SHARED_INSTALLER} does not install the locale font with the face it was given"
    );
    assert!(
        compact(HOST_FACE_READER).contains(FACE_FROM_THE_HOST),
        "{HOST_FACE_READER} does not pass locale_font_face_from_env to the shared install"
    );
    let mut missing = Vec::new();
    for (file, call) in ENTRY_POINTS {
        let src = compact(file);
        if !src.contains(call) {
            missing.push(format!("{file}: {call}"));
        }
        // 진입점이 언어팩을 따로 설치하면 공유 함수와 다른 번호를 쓸 수 있다.
        if src.contains("install_locale_font_fallback(") {
            missing.push(format!("{file}: installs the locale font itself"));
        }
    }
    assert!(
        missing.is_empty(),
        "these entry points do not build the app fonts through the shared function: {missing:?}"
    );
}

/// 현재 후보의 파일 이름 전부. 이 파일 밖에 다시 적으면 프로세스마다 다른 글꼴을 고른다.
/// 후보에 새 이름을 넣으면 여기에도 넣는다. 넣지 않은 이름의 복사는 찾지 못한다.
const SYSTEM_CJK_FONT_FILES: &[&str] = &[
    "NotoSansCJK",
    "malgun.ttf",
    "msyh.ttc",
    "AppleSDGothicNeo",
    "ヒラギノ",
    "Arial Unicode",
    "Hiragino Sans GB",
    "STHeiti",
];
const SYSTEM_CJK_LIST_OWNER: &str = "crates/tasty-egui-theme/src/lib.rs";

/// 빈 순회가 통과로 보이지 않게 한다. 대규모 누락만 잡고 파일 한두 개의 이동은 잡지 않는다.
const RUST_SOURCES_FLOOR: Floor = Floor {
    min: 2500,
    measured: 3047,
    measured_on: "2026-11-09",
    counted_on: CountedOn::Tree("3d02bf359 — git ls-files의 src·crates 아래 .rs 파일 수"),
    why_this_gap: "크레이트 몇 개가 옮겨 가도 실패하지 않도록 약 18%를 남긴다. 후보 이름의 \
                   복사를 찾는 검사라 일부 누락보다 빈 순회를 막는 것이 목적이다.",
};

#[test]
fn system_cjk_font_candidates_are_listed_in_one_file() {
    let root = repo_root();
    // Windows의 file!()은 역슬래시를 쓰고 순회 결과의 rel은 슬래시로 정규화돼 있다.
    let this_file = normalized_rel(Path::new(file!()), Path::new(""));
    let walked = walk_with_floor(
        &root,
        &root,
        &RUST_SOURCES_FLOOR,
        Descend::SkipBuildCachesAndDotDirs,
        &|found| {
            found.rel.ends_with(".rs")
                // 이 파일은 찾을 이름을 입력으로 적어 둔다.
                && found.rel != this_file
                && (found.rel.starts_with("src/") || found.rel.starts_with("crates/"))
        },
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut owner_lists_them = false;
    let mut copies = Vec::new();
    for file in &walked {
        let src = std::fs::read_to_string(&file.path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", file.rel));
        if !SYSTEM_CJK_FONT_FILES.iter().any(|name| src.contains(name)) {
            continue;
        }
        if file.rel == SYSTEM_CJK_LIST_OWNER {
            owner_lists_them = SYSTEM_CJK_FONT_FILES.iter().all(|name| src.contains(name));
        } else {
            copies.push(file.rel.clone());
        }
    }
    assert!(
        owner_lists_them,
        "{SYSTEM_CJK_LIST_OWNER} should list every name in {SYSTEM_CJK_FONT_FILES:?}"
    );
    assert!(
        copies.is_empty(),
        "system CJK font candidates are repeated outside {SYSTEM_CJK_LIST_OWNER}: {copies:?}"
    );
}

/// 제품 코드(`#[cfg(test)]` 앞)에서 번들 D2Coding 바이트를 `FontData`로 등록하는 파일이 공유 함수 파일 하나인지
/// 본다. 진입점마다 따로 등록하면 체인이 진입점마다 달라진다. 시험 fixture(시험 모듈, `tests/`, 시험 모듈만 담은 `tests.rs`·`*_tests.rs`)는 대상이 아니다.
#[test]
fn the_bundled_d2coding_is_registered_in_one_place() {
    let root = repo_root();
    let this_file = normalized_rel(Path::new(file!()), Path::new(""));
    let walked = walk_with_floor(
        &root,
        &root,
        &RUST_SOURCES_FLOOR,
        Descend::SkipBuildCachesAndDotDirs,
        &|found| {
            found.rel.ends_with(".rs")
                && found.rel != this_file
                && (found.rel.starts_with("src/") || found.rel.starts_with("crates/"))
        },
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut mentions = 0usize;
    let mut registrars = Vec::new();
    for file in &walked {
        if file.rel.contains("/tests/")
            || file.rel.ends_with("/tests.rs")
            || file.rel.ends_with("_tests.rs")
        {
            continue;
        }
        let src = std::fs::read_to_string(&file.path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", file.rel));
        let product = src.split("#[cfg(test)]").next().unwrap_or_default();
        if !product.contains("D2CODING_REGULAR_TTF") && !product.contains("D2CODING_BOLD_TTF") {
            continue;
        }
        mentions += 1;
        if product.contains("FontData") {
            registrars.push(file.rel.clone());
        }
    }
    // 바이트를 정의·재수출·사용하는 제품 파일이 하나도 없으면 순회나 판정이 고장 난 것이다.
    assert!(
        mentions > 1,
        "only {mentions} product files mention the D2Coding bytes"
    );
    assert_eq!(
        registrars,
        [SHARED_INSTALLER],
        "the bundled D2Coding is registered as an egui font outside {SHARED_INSTALLER}"
    );
}
