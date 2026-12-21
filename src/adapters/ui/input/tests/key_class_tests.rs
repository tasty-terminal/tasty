use super::*;
use tasty_utils::local_path::LocalPathExt as _;

/// 잠금 파일이 고른 egui-winit 포크 커밋.
fn locked_egui_winit_commit() -> &'static str {
    const LOCK: &str = include_str!("../../../../../Cargo.lock");
    let (_, package) = LOCK
        .split_once("name = \"egui-winit\"\n")
        .expect("Cargo.lock 에 egui-winit 이 있다");
    let source = package
        .lines()
        .find(|line| line.starts_with("source = "))
        .expect("출처");
    let (_, commit) = source.split_once('#').expect("git 출처");
    commit.trim_end_matches('"')
}

/// cargo 가 풀어 둔 잠금 커밋의 egui-winit `src/lib.rs`.
fn egui_winit_source() -> String {
    let home = std::env::var_os("CARGO_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join_local(".cargo"))
        })
        .expect("CARGO_HOME 이나 HOME");
    let commit = locked_egui_winit_commit();
    let checkouts = home.join_local("git").join_local("checkouts");
    let found = std::fs::read_dir(&checkouts)
        .unwrap_or_else(|e| panic!("{}: {e}", checkouts.display()))
        .filter_map(Result::ok)
        .filter(|repo| repo.file_name().to_string_lossy().starts_with("egui-fix-"))
        .filter_map(|repo| std::fs::read_dir(repo.path()).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter(|rev| commit.starts_with(&*rev.file_name().to_string_lossy()))
        .map(|rev| {
            rev.path()
                .join_local("crates")
                .join_local("egui-winit")
                .join_local("src")
                .join_local("lib.rs")
        })
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{} 아래 {commit} 이 없다", checkouts.display()));
    std::fs::read_to_string(found).expect("읽기")
}

/// `fn name(` 본문의 `=>` 갈래(주석·`_` 갈래 제외)를 공백 없이 늘어놓는다.
fn arms(source: &str, name: &str) -> Vec<String> {
    let at = source
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("{name} 없음"));
    let body = &source[at..];
    let body = &body[..body.find("\n}\n").expect("함수 끝")];
    let mut out: Vec<String> = body
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("=>") && !l.starts_with("//") && !l.starts_with("_ =>"))
        .map(|l| l.split_whitespace().collect::<String>())
        .collect();
    out.sort();
    out
}

/// 함수 본문(서명 다음 줄부터 끝까지)을 공백 없이.
fn body(source: &str, name: &str) -> String {
    let at = source
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("{name} 없음"));
    let body = &source[at..];
    let body = &body[body.find('{').expect("본문 시작")..body.find("\n}\n").expect("함수 끝")];
    body.split_whitespace().collect()
}

/// T-12b-2: egui 키 판정의 Named 표와 KeyCode 표가 잠금 버전 egui-winit 의 표와 갈래 하나하나 같다. 다른 것은 본체가
/// egui 입력에서 빼는 키(`tasty_key_match::egui_events::is_unused_key`)의 갈래뿐이다.
#[test]
fn the_egui_key_tables_match_the_locked_egui_winit() {
    let theirs = egui_winit_source();
    let ours = include_str!("../key_class.rs");
    let unused: Vec<String> = egui::Key::ALL
        .iter()
        .filter(|key| crate::gpu::is_unused_key(**key))
        .map(|key| format!("=>Key::{key:?},"))
        .collect();
    assert!(unused.len() > 30, "{}키만 읽었다", unused.len());
    for name in ["key_from_named_key", "key_from_key_code"] {
        let (a, b) = (arms(ours, name), arms(&theirs, name));
        assert!(a.len() > 50, "{name}: {}갈래만 읽었다", a.len());
        let (dropped, kept): (Vec<_>, Vec<_>) = b
            .into_iter()
            .partition(|arm| unused.iter().any(|key| arm.ends_with(key.as_str())));
        assert!(dropped.len() > 20, "{name}: {dropped:?}");
        assert_eq!(a, kept, "{name}");
    }
}

/// T-12b-2: 클립보드 조합 판정 셋은 egui-winit 의 `is_cut_command`·`is_copy_command`·`is_paste_command` 와
/// Shift·Alt 를 함께 눌러도 된다는 것만 다르다.
#[test]
fn the_clipboard_combos_match_the_locked_egui_winit() {
    let theirs = egui_winit_source();
    let ours = include_str!("../../../../../crates/tasty-key-match/src/egui_events.rs");
    for name in ["is_cut_command", "is_copy_command", "is_paste_command"] {
        // 상류는 키 인자 이름이 `keycode` 이고 경로를 모두 적는다.
        let theirs = body(&theirs, name)
            .replace("keycode", "key")
            .replace("egui::Key::", "Key::");
        assert!(theirs.contains("modifiers.command_only()"), "{theirs}");
        let theirs = theirs.replace("modifiers.command_only()", "modifiers.command");
        assert_eq!(body(ours, name), theirs, "{name}");
    }
}

fn value(logical: &Key, code: KeyCode, mods: ModifiersState) -> KeyEventValue<'_> {
    KeyEventValue {
        logical,
        physical: PhysicalKey::Code(code),
        pressed: true,
        mods,
    }
}

fn class(logical: Key, code: KeyCode, mods: ModifiersState) -> KeyClass {
    classify_key(&value(&logical, code, mods))
}

/// 경로 키와 지금 경로로 남는 사건의 경계.
#[test]
fn only_pressed_egui_keys_outside_the_current_path_are_path_keys() {
    let down = Key::Named(NamedKey::ArrowDown);
    assert!(matches!(
        class(down.clone(), KeyCode::ArrowDown, ModifiersState::empty()),
        KeyClass::Path(RouteKey {
            key: Some(egui::Key::ArrowDown),
            ..
        })
    ));
    let mut released = value(&down, KeyCode::ArrowDown, ModifiersState::empty());
    released.pressed = false;
    assert_eq!(
        classify_key(&released),
        KeyClass::Current(CurrentReason::Release)
    );
    assert_eq!(
        class(
            Key::Named(NamedKey::Escape),
            KeyCode::Escape,
            ModifiersState::empty()
        ),
        KeyClass::Path(RouteKey {
            key: Some(egui::Key::Escape),
            modifiers: egui::Modifiers::NONE,
            super_held: false,
        })
    );
    // 수식키 Esc 는 경로 키다.
    assert!(matches!(
        class(
            Key::Named(NamedKey::Escape),
            KeyCode::Escape,
            ModifiersState::SHIFT
        ),
        KeyClass::Path(_)
    ));
    // 수식키 단독 누름은 지금 경로다.
    assert_eq!(
        class(
            Key::Named(NamedKey::AltGraph),
            KeyCode::AltRight,
            ModifiersState::empty()
        ),
        KeyClass::Current(CurrentReason::ModifierOnly)
    );
    assert_eq!(
        class(
            Key::Named(NamedKey::Shift),
            KeyCode::ShiftLeft,
            ModifiersState::SHIFT
        ),
        KeyClass::Current(CurrentReason::ModifierOnly)
    );
}

/// egui 키 없이 글자만 내는 키는 egui 키 없는 경로 키다(포커스 노드에서 시작한다).
#[test]
fn a_text_only_key_is_a_path_key_without_an_egui_key() {
    assert_eq!(
        class(
            Key::Character("§".into()),
            KeyCode::IntlBackslash,
            ModifiersState::empty()
        ),
        KeyClass::Path(RouteKey {
            key: None,
            modifiers: egui::Modifiers::NONE,
            super_held: false,
        })
    );
}

/// 클립보드 조합(egui `command`+C·X·V, Shift 포함)도 경로 키다. 편집 대상은 경로의 수신자가 정한다.
#[test]
fn command_c_x_v_are_path_keys() {
    let command = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    for (text, code) in [
        ("c", KeyCode::KeyC),
        ("x", KeyCode::KeyX),
        ("v", KeyCode::KeyV),
    ] {
        for mods in [command, command | ModifiersState::SHIFT] {
            assert!(
                matches!(
                    class(Key::Character(text.into()), code, mods),
                    KeyClass::Path(_)
                ),
                "{text} {mods:?}"
            );
        }
    }
    // 논리 키가 egui 키가 아니면 물리 키로 판정한다(라틴 문자가 없는 배열).
    assert!(matches!(
        class(Key::Character("ㅊ".into()), KeyCode::KeyC, command),
        KeyClass::Path(RouteKey {
            key: Some(egui::Key::C),
            ..
        })
    ));
}

/// 수식키 없는 Esc 가 사용자 편집 바인딩과 겹쳐도 편집 바인딩 판정보다 앞에서 Esc 경로 키다. 물리 키로만
/// Escape 인 누름(논리 키를 모르는 배열)도 같은 판정이다.
#[test]
fn a_bare_escape_bound_as_an_edit_key_takes_the_escape_route() {
    let bare = KeyClass::Path(RouteKey {
        key: Some(egui::Key::Escape),
        modifiers: egui::Modifiers::NONE,
        super_held: false,
    });
    let escape = Key::Named(NamedKey::Escape);
    assert_eq!(
        classify_key(&value(&escape, KeyCode::Escape, ModifiersState::empty())),
        bare
    );
    let unknown = Key::Unidentified(winit::keyboard::NativeKey::Unidentified);
    assert_eq!(
        classify_key(&value(&unknown, KeyCode::Escape, ModifiersState::empty())),
        bare
    );
}
