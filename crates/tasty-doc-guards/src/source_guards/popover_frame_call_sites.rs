//! 버튼에 붙는 egui 팝오버는 `tasty_egui_theme::with_popover_frame`(또는 안쪽 둘레를 받는
//! `with_popover_frame_ring`) 클로저 안에서 열어야 메뉴 틀
//! (menu-bg · menu-border · menu-radius)로 그려진다. 전역 스타일은 tooltip 토큰을 담으므로 감싸지 않은
//! 팝오버는 tooltip 틀로 그려진다(docs/design/systems/theme.md).
//!
//! 주석과 문자열·문자 리터럴을 가린 본체·크레이트 소스에서 네 진입 호출을 찾고, 바로 앞 코드가 래퍼 호출의
//! `|ui| {` 클로저 시작인지 텍스트로 확인한다. 리터럴 안의 언급은 세지 않는다. 래퍼를 다른 함수로 한 번 더 감싼 호출,
//! `Frame::popup`을 직접 그리는 경로, egui 진입 호출을 `use`로 줄여 부른 형태, egui 진입의 `as` 별칭은 보지 않는다.
//! tasty 도우미 `popup_below_widget_unfocused`는 이름이 따로 선 자리(앞뒤가 식별자 글자가 아니다)를 모두 본다. 그
//! 자리는 정의(`fn` 뒤), 가져오기, 호출 셋 중 하나여야 한다. 가져오기는 실제 `use` 선언(문장 머리의 `use`, 앞에
//! 속성·`pub`·`pub(..)` 허용) 안에서 경로 문자만 거쳐 도달한 끝(`;`·`,`·`}` 앞)이다. 정밀 캡처 `use<>` 의 `use` 는 선언이 아니다. 호출은
//! 이름 바로 뒤가 `(` 이거나, 이름 바로 뒤 turbofish `::<..>` 의 짝 맞는 `>` 다음(공백·주석은 건너뛴다)이 `(` 인
//! 꼴이다. 배열 타입의 길이를 구분하는 세미콜론은 타입 인수 안에 허용한다. 호출은 경로 유무와 관계없이 세고, 맨 앞 `::` 까지 붙은 경로(`::` 앞뒤 공백·주석은 건너뛴다)를 포함해
//! 래퍼 클로저의 첫 식인지 본다. 그 밖의 꼴(`as` 별칭 가져오기, 값으로 쓰기, turbofish 를 붙인 값, 인자로 넘기기,
//! 이름과 `(`·`::` 사이에 공백·주석이 낀 꼴 등)은 세지 못하므로 실패로 막는다.
//!
//! 열린 ComboBox 목록의 행은 공용 옵션 행(`menu_option` · `menu_option_value`)으로 그린다. egui 기본
//! 선택 행(`selectable_value` · `selectable_label`)은 현재 값을 accent 채움으로 칠하므로 디자인의 선택
//! 표현(글자 + 오른쪽 체크, 채움 없음)과 다르다. `show_ui` 클로저 본문을 중괄호 짝으로 잘라 확인한다.
//! remote_tool 폼은 ComboBox 를 도우미 `combo(..)` 로 그리고 목록 행은 호출자가 마지막 클로저 인자로 넘긴다. 그
//! 파일을 문자열·문자 리터럴과 주석을 바이트 정렬로 가린 뒤, `combo(` 호출마다 괄호 짝으로 인자 범위를 자르고
//! 깊이 0 의 쉼표로 나눈 마지막 최상위 인자가 `|이름| { .. }` 클로저인지 본다. 그 본문에 egui 기본 선택 행이 없고,
//! 공용 옵션 행 함수를 정확한 이름으로 부르며 첫 인자로 그 클로저의 매개변수를 넘기는지 본다. 다른 파일의 도우미나
//! 클로저를 변수로 넘긴 호출은 보지 않는다. 이름을 해석하지 않으므로, 본문 안 중첩 클로저가 목록 클로저의 매개변수
//! 이름을 다시 바인딩해 그 이름으로 공용 행을 불러도 목록 행으로 센다.

use super::rust_sources;

const ENTRIES: &[&str] = &[
    "tasty_egui_theme::popup_below_widget(",
    "egui::popup::popup_above_or_below_widget(",
    "egui::ComboBox::from_id_salt(",
];
/// 이름이 따로 선 자리를 모두 보는 진입 이름([`Mention`]). `use` 로 가져와 짧은 이름으로 부른 호출이 래퍼 밖에
/// 있으면 걸린다.
const NAMED_ENTRIES: &[&str] = &["popup_below_widget_unfocused"];
/// 기본 둘레 래퍼와 둘레를 받는 래퍼. 어느 쪽이든 메뉴 틀을 정한다.
const WRAPPERS: &[&str] = &["with_popover_frame(", "with_popover_frame_ring("];
/// 현재 감싼 호출부는 13곳이다. 순회가 비거나 진입 문자열이 낡아 0건으로 통과하는 것을 막는 하한이다.
const MIN_SITES: usize = 13;

/// `at`의 진입 호출이 래퍼 호출의 클로저 본문 첫 식인지 본다.
fn opened_inside_the_wrapper(code: &str, at: usize) -> bool {
    let Some(head) = code[..at].trim_end().strip_suffix('{') else {
        return false;
    };
    let Some(head) = head.trim_end().strip_suffix("|ui|") else {
        return false;
    };
    WRAPPERS.iter().any(|wrapper| {
        head.rfind(wrapper)
            .is_some_and(|w| !head[w..].contains([';', '{', '}']))
    })
}

/// `at` 의 이름 앞에 붙은 경로(`a::b::`, 맨 앞 `::` 포함)의 시작. `::` 앞뒤의 공백(가린 주석 포함)은 건너뛴다.
fn path_start(code: &str, at: usize) -> usize {
    let mut start = at;
    loop {
        let head = code[..start].trim_end();
        let Some(head) = head.strip_suffix("::") else {
            return start;
        };
        let rest = head.trim_end();
        let ident: usize = rest
            .chars()
            .rev()
            .take_while(|c| is_ident(*c))
            .map(char::len_utf8)
            .sum();
        if ident == 0 {
            return head.len();
        }
        start = rest.len() - ident;
    }
}

/// 가린 소스에서 진입 이름이 놓인 꼴.
enum Mention {
    /// `fn` 정의.
    Definition,
    /// 실제 `use` 선언([`in_use_declaration`]) 경로의 끝(`;`·`,`·`}` 앞).
    Import,
    /// 호출(이름 바로 뒤가 `(`, 또는 turbofish `::<..>` 뒤가 `(`). 값은 앞에 붙은 경로의 시작.
    Call(usize),
    /// `use … as 다른이름`. 그 이름의 호출은 세지 못한다.
    Aliased,
    /// 그 밖의 꼴(값으로 쓰기, 인자로 넘기기, 이름과 `(`·`::` 사이 공백·주석 등). 세지 못한다.
    Unknown,
}

/// `code[at..]` 이 `word` 로 시작하고 앞뒤가 식별자 글자가 아닌가.
fn word_at(code: &str, at: usize, word: &str) -> bool {
    code[at..].starts_with(word)
        && !code[..at].chars().next_back().is_some_and(is_ident)
        && !code[at + word.len()..].chars().next().is_some_and(is_ident)
}

/// `at` 이 실제 `use` 선언의 경로 안인가(주석·리터럴은 가렸다). `use` 선언은 `;` 로 끝나고 안에 `;` 가 없으므로
/// 마지막 `;` 뒤의 마지막 `use` 낱말을 본다. 그 낱말이 문장 머리([`starts_statement`])이고, 거기서 `at` 까지가
/// 경로 글자(식별자·`::`·`{`·`}`·`,`·`*`·공백)뿐이어야 한다. 정밀 캡처 `impl Sized + use<>` 의 `use` 는 머리가 아니다.
fn in_use_declaration(code: &str, at: usize) -> bool {
    let from = code[..at].rfind(';').map_or(0, |i| i + 1);
    let Some(word) = code[from..at]
        .match_indices("use")
        .map(|(i, _)| from + i)
        .filter(|&i| word_at(code, i, "use"))
        .last()
    else {
        return false;
    };
    let path = code[word + "use".len()..at]
        .chars()
        .all(|c| is_ident(c) || c.is_whitespace() || matches!(c, ':' | '{' | '}' | ',' | '*'));
    path && starts_statement(code, word)
}

/// `at` 의 낱말이 문장 머리인가. 앞에는 속성(`#[..]`)과 가시성(`pub`·`pub(..)`)만 올 수 있고, 그 앞은 파일 처음이나
/// `;`·`{`·`}` 다.
fn starts_statement(code: &str, at: usize) -> bool {
    let mut head = code[..at].trim_end();
    loop {
        if let Some(inner) = head.strip_suffix(']') {
            let Some(open) = matching_open(inner, '[', ']') else {
                return false;
            };
            let before = inner[..open].trim_end();
            let Some(before) = before.strip_suffix('#').or(before.strip_suffix("#!")) else {
                return false;
            };
            head = before.trim_end();
            continue;
        }
        if let Some(inner) = head.strip_suffix(')') {
            let Some(open) = matching_open(inner, '(', ')') else {
                return false;
            };
            let before = inner[..open].trim_end();
            if !(before.ends_with("pub") && word_at(code, before.len() - 3, "pub")) {
                return false;
            }
            head = before[..before.len() - 3].trim_end();
            continue;
        }
        if head.ends_with("pub") && word_at(code, head.len() - 3, "pub") {
            head = head[..head.len() - 3].trim_end();
            continue;
        }
        return head.is_empty() || head.ends_with([';', '{', '}']);
    }
}

/// `inner` 끝에서 닫힌 괄호(`close`, 이미 떼었다)와 짝 맞는 `open` 의 위치.
fn matching_open(inner: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 1usize;
    for (i, c) in inner.char_indices().rev() {
        if c == close {
            depth += 1;
        } else if c == open {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn classify(code: &str, at: usize, name: &str) -> Mention {
    let tail = &code[at + name.len()..];
    let head = code[..at].trim_end();
    if head.ends_with("fn") && word_at(code, head.len() - 2, "fn") {
        return Mention::Definition;
    }
    if in_use_declaration(code, at) {
        let next = tail.trim_start();
        if next.starts_with([';', ',', '}']) {
            return Mention::Import;
        }
        if next
            .strip_prefix("as")
            .is_some_and(|r| r.starts_with(char::is_whitespace))
        {
            return Mention::Aliased;
        }
        return Mention::Unknown;
    }
    let called = match tail.strip_prefix("::<") {
        Some(args) => after_type_args(args).is_some_and(|rest| rest.trim_start().starts_with('(')),
        None => tail.starts_with('('),
    };
    if called {
        return Mention::Call(path_start(code, at));
    }
    Mention::Unknown
}

/// turbofish `::<` 뒤 `args` 에서 짝 맞는 `>` 다음 글자부터. `->` 의 `>` 는 짝으로 세지 않는다. 짝이 없으면 없다.
fn after_type_args(args: &str) -> Option<&str> {
    let mut depth = 1usize;
    let mut brackets = 0usize;
    let mut prev = ' ';
    for (i, c) in args.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if prev != '-' => {
                depth -= 1;
                if depth == 0 {
                    return (brackets == 0).then_some(&args[i + 1..]);
                }
            }
            '[' => brackets += 1,
            ']' => brackets = brackets.checked_sub(1)?,
            ';' if brackets > 0 => {}
            ';' | '{' | '}' => return None,
            _ => {}
        }
        prev = c;
    }
    None
}

/// 진입 이름이 따로 선(앞뒤가 식별자 글자가 아닌) 자리와 그 꼴. 주석과 리터럴을 함께 가린 소스에서 찾는다.
fn mentions(code: &str) -> Vec<(usize, Mention)> {
    NAMED_ENTRIES
        .iter()
        .flat_map(|name| {
            code.match_indices(name)
                .filter(|(at, _)| word_at(code, *at, name))
                .map(|(at, _)| (at, classify(code, at, name)))
        })
        .collect()
}

fn line_of(code: &str, at: usize) -> usize {
    code[..at].matches('\n').count() + 1
}

/// 정의·`use` 경로·호출이 아닌 진입 이름 자리의 줄 번호와 꼴. 세지 못하는 꼴이므로 막는다.
fn uncounted_mentions(src: &str) -> Vec<(usize, &'static str)> {
    let code = crate::source_text::mask_non_code_aligned(src);
    mentions(&code)
        .into_iter()
        .filter_map(|(at, m)| match m {
            Mention::Aliased => Some((line_of(&code, at), "as 별칭 가져오기")),
            Mention::Unknown => Some((line_of(&code, at), "정의·use 경로·호출이 아닌 꼴")),
            Mention::Definition | Mention::Import | Mention::Call(_) => None,
        })
        .collect()
}

/// 감싸지 않은 진입 호출의 줄 번호와 검사한 진입 호출 수.
fn judge(src: &str) -> (Vec<usize>, usize) {
    let code = crate::source_text::mask_non_code_aligned(src);
    let mut sites: Vec<usize> = ENTRIES
        .iter()
        .flat_map(|entry| code.match_indices(entry).map(|(at, _)| at))
        .collect();
    sites.extend(mentions(&code).into_iter().filter_map(|(_, m)| match m {
        Mention::Call(start) => Some(start),
        _ => None,
    }));
    let bare = sites
        .iter()
        .filter(|at| !opened_inside_the_wrapper(&code, **at))
        .map(|at| line_of(&code, *at))
        .collect();
    (bare, sites.len())
}

#[test]
fn every_button_popover_opens_inside_the_menu_frame_wrapper() {
    let mut bare = Vec::new();
    let mut uncounted = Vec::new();
    let mut seen = 0;
    for (rel, src) in rust_sources() {
        let rel = rel.to_string_lossy().replace('\\', "/");
        if super::is_guard_source(&rel) {
            continue;
        }
        let (lines, n) = judge(&src);
        seen += n;
        bare.extend(lines.into_iter().map(|l| format!("{rel}:{l}")));
        uncounted.extend(
            uncounted_mentions(&src)
                .into_iter()
                .map(|(l, kind)| format!("{rel}:{l} ({kind})")),
        );
    }
    assert!(
        uncounted.is_empty(),
        "`popup_below_widget_unfocused` 를 정의·use 경로·호출이 아닌 꼴로 썼다. 이 검사는 그 꼴의 호출을 세지 \
         못하므로 원래 이름으로 바로 부른다:\n{}",
        uncounted.join("\n")
    );
    assert!(
        seen >= MIN_SITES,
        "팝오버 진입 호출을 {seen}곳만 찾았다(하한 {MIN_SITES}). 순회 범위와 진입 문자열을 확인한다."
    );
    assert!(
        bare.is_empty(),
        "`with_popover_frame` 밖에서 연 팝오버가 있다. 감싸지 않으면 메뉴 틀 대신 tooltip 틀로 그려진다:\n{}",
        bare.join("\n")
    );
}

#[test]
fn the_judge_tells_a_wrapped_popover_from_a_bare_one() {
    let wrapped = "tasty_egui_theme::with_popover_frame(ui, &th, |ui| {\n    egui::ComboBox::from_id_salt(\"a\").show_ui(ui, |ui| {});\n});";
    assert_eq!(judge(wrapped), (vec![], 1));
    let bare = "let x = 1;\negui::ComboBox::from_id_salt(\"a\").show_ui(ui, |ui| {});";
    assert_eq!(judge(bare), (vec![2], 1));
    // 래퍼 클로저 안이라도 앞에 다른 문장이 있으면 진입 호출이 래퍼의 첫 식이 아니다.
    let later = "with_popover_frame(ui, th, |ui| {\n    let y = 2;\n    tasty_egui_theme::popup_below_widget(ui, id, &r, c, |ui| {});\n});";
    assert_eq!(judge(later), (vec![3], 1));
    // 다른 함수의 `|ui| {` 클로저는 래퍼로 치지 않는다.
    let other = "with_popover_frame(ui, th, |ui| {});\nui.horizontal(|ui| {\n    egui::popup::popup_above_or_below_widget(ui, id, &r, a, b, |ui| {});\n});";
    assert_eq!(judge(other), (vec![3], 1));
    // 둘레를 받는 래퍼도 래퍼다. 이름만 비슷한 다른 함수는 래퍼가 아니다.
    let ring = "tasty_egui_theme::with_popover_frame_ring(ui, th, egui::Margin::ZERO, |ui| {\n    tasty_egui_theme::popup_below_widget(ui, id, &r, c, |ui| {});\n});";
    assert_eq!(judge(ring), (vec![], 1));
    let lookalike = "with_popover_frame_like(ui, th, |ui| {\n    tasty_egui_theme::popup_below_widget(ui, id, &r, c, |ui| {});\n});";
    assert_eq!(judge(lookalike), (vec![2], 1));
    // 주석 안의 진입 문자열은 세지 않는다.
    assert_eq!(
        judge("// tasty_egui_theme::popup_below_widget(\n"),
        (vec![], 0)
    );
}

#[test]
fn the_judge_counts_the_unfocused_popup_helper_by_its_bare_name() {
    // 경로를 붙여 래퍼 안에서 부른 호출은 한 번만 센다.
    let full = "with_popover_frame(ui, th, |ui| {\n    tasty_egui_theme::popup_below_widget_unfocused(ui, id, &r, c, |ui| {})\n});";
    assert_eq!(judge(full), (vec![], 1));
    let short = "use tasty_egui_theme::popup_below_widget_unfocused;\nwith_popover_frame(ui, th, |ui| {\n    popup_below_widget_unfocused(ui, id, &r, c, |ui| {})\n});";
    assert_eq!(judge(short), (vec![], 1));
    // `use` 로 줄여 래퍼 밖에서 부르면 걸린다.
    let bare = "use tasty_egui_theme::popup_below_widget_unfocused;\nlet x = 1;\npopup_below_widget_unfocused(ui, id, &r, c, |ui| {});";
    assert_eq!(judge(bare), (vec![3], 1));
    // 정의와 다른 이름의 꼬리, 호출이 아닌 가져오기는 호출이 아니다.
    let defs = "pub fn popup_below_widget_unfocused<R>(\n) {}\nfn popup_below_widget_unfocused(\n) {}\nmy_popup_below_widget_unfocused(ui);\nuse tasty_egui_theme::popup_below_widget_unfocused;";
    assert_eq!(judge(defs), (vec![], 0));
    // turbofish 호출도 센다. 래퍼 밖이면 걸리고 래퍼 첫 식이면 통과한다.
    let turbofish = "let x = 1;\npopup_below_widget_unfocused::<()>(ui, id, &r, c, |ui| {});";
    assert_eq!(judge(turbofish), (vec![2], 1));
    let wrapped_turbofish = "with_popover_frame(ui, th, |ui| {\n    tasty_egui_theme::popup_below_widget_unfocused::<()>(ui, id, &r, c, |ui| {})\n});";
    assert_eq!(judge(wrapped_turbofish), (vec![], 1));
    // 맨 앞 `::` 로 시작하는 경로도 래퍼 첫 식이다. `::` 앞뒤에 공백을 둔 꼴도 같다.
    let rooted = "with_popover_frame(ui, th, |ui| {\n    ::tasty_egui_theme::popup_below_widget_unfocused(ui, id, &r, c, |ui| {})\n});";
    assert_eq!(judge(rooted), (vec![], 1));
    let spaced = "with_popover_frame(ui, th, |ui| {\n    :: tasty_egui_theme :: popup_below_widget_unfocused(ui, id, &r, c, |ui| {})\n});";
    assert_eq!(judge(spaced), (vec![], 1));
}

#[test]
fn array_types_do_not_end_the_popup_call() {
    let call = "popup_below_widget_unfocused::<[egui::Response; 2]>(ui, id, &r, c, draw)";
    assert_eq!(judge(call), (vec![1], 1));
    let wrapped = format!("with_popover_frame(ui, th, |ui| {{\n    {call}\n}});");
    assert_eq!(judge(&wrapped), (vec![], 1));
    assert!(uncounted_mentions(&wrapped).is_empty());
    assert_eq!(after_type_args("Vec<[[u8; 2]; 3]>> (x)"), Some(" (x)"));
    assert_eq!(after_type_args("[u8; 2>(x)"), None);
    assert_eq!(after_type_args("u8; other>(x)"), None);
    assert_eq!(after_type_args("[u8; 2]; other>(x)"), None);
}

#[test]
fn an_import_needs_both_a_statement_head_and_a_path() {
    let helper = "popup_below_widget_unfocused";
    for prefix in ["use m::", "pub(crate) use m::"] {
        let src = format!("{prefix}{helper};");
        assert!(in_use_declaration(&src, prefix.len()));
    }
    // 각각 한 조건만 어긋난다. 매크로 입력 안의 use는 문장 머리가 아니다.
    for prefix in ["tokens!(use m::", "use m::other as alias = "] {
        let src = format!("{prefix}{helper};");
        assert!(!in_use_declaration(&src, prefix.len()), "{src}");
    }
}

#[test]
fn the_guard_rejects_an_aliased_import_of_the_unfocused_popup_helper() {
    let aliased = "use tasty_egui_theme::popup_below_widget_unfocused as open_chooser;\nuse tasty_egui_theme::{\n    popup_below_widget_unfocused\n        as other,\n};";
    let lines: Vec<usize> = uncounted_mentions(aliased)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(lines, vec![1, 3]);
    let plain = "use tasty_egui_theme::popup_below_widget_unfocused;\nuse a::{b, popup_below_widget_unfocused};\nlet asked = popup_below_widget_unfocused(ui, id, &r, c, |ui| {});\n// use x::popup_below_widget_unfocused as y;";
    assert_eq!(uncounted_mentions(plain), vec![]);
}

#[test]
fn the_guard_rejects_mentions_it_cannot_count() {
    let lines = |src: &str| -> Vec<usize> {
        uncounted_mentions(src)
            .into_iter()
            .map(|(l, _)| l)
            .collect()
    };
    // 값으로 쓰기와 인자로 넘기기.
    assert_eq!(
        lines("let f = popup_below_widget_unfocused;\nf(ui, id, &r, c, |ui| {});"),
        vec![1]
    );
    assert_eq!(
        lines("run(tasty_egui_theme::popup_below_widget_unfocused);"),
        vec![1]
    );
    // 이름과 `::<`·`(` 사이에 주석·공백이 낀 꼴.
    assert_eq!(
        lines("popup_below_widget_unfocused /* x */ ::<()>(ui, id, &r, c, |ui| {});"),
        vec![1]
    );
    assert_eq!(
        lines("popup_below_widget_unfocused (ui, id, &r, c, |ui| {});"),
        vec![1]
    );
    // turbofish 를 붙인 값 쓰기. 래퍼 클로저 첫 식에 값으로 두고 밖에서 부르면 메뉴 틀 없이 열린다.
    let value = "let f = with_popover_frame(ui, th, |ui| {\n    tasty_egui_theme::popup_below_widget_unfocused::<()>\n});\nf(ui, id, &r, c, |ui| {});";
    assert_eq!(lines(value), vec![2]);
    assert_eq!(judge(value), (vec![], 0));
    // 정밀 캡처 `use<>` 뒤의 값 쓰기. `use` 낱말이 앞에 있어도 `use` 선언이 아니다.
    let capture = "fn draw(ui: &mut Ui) -> impl Sized + use<> {\n    let open = tasty_egui_theme::popup_below_widget_unfocused;\n    open(ui, id, &r, c, |_| ())\n}";
    assert_eq!(lines(capture), vec![2]);
    // 대조: 실제 `use` 선언은 가시성·속성 앞머리가 붙어도, 함수 본문 안이어도 가져오기다.
    let imports = "use tasty_egui_theme::popup_below_widget_unfocused;\npub use tasty_egui_theme::popup_below_widget_unfocused;\npub(crate) use tasty_egui_theme::{popup_below_widget_unfocused, b};\n#[cfg(test)]\npub(in crate::a) use m::popup_below_widget_unfocused;\nfn f() {\n    use m::popup_below_widget_unfocused;\n}";
    assert_eq!(lines(imports), Vec::<usize>::new());
    // 대조: 정의·use 경로·호출은 막지 않는다. turbofish 뒤 공백·주석·`->` 를 지나 `(` 가 오면 호출이다.
    let fine = "pub fn popup_below_widget_unfocused<R>() {}\npub use m::popup_below_widget_unfocused;\npopup_below_widget_unfocused::<()>(ui, id, &r, c, |ui| {});\npopup_below_widget_unfocused::<Box<dyn Fn() -> u8>> /* x */ (ui, id, &r, c, |ui| {});";
    assert_eq!(lines(fine), Vec::<usize>::new());
}

#[test]
fn the_guard_ignores_the_helper_name_inside_string_literals() {
    let call = "let s = \"popup_below_widget_unfocused::<()>(ui, id, &r, c, |ui| {})\";";
    assert_eq!(judge(call), (vec![], 0));
    assert_eq!(uncounted_mentions(call), vec![]);
    let alias = "let s = \"use tasty_egui_theme::popup_below_widget_unfocused as open_chooser;\";";
    assert_eq!(uncounted_mentions(alias), vec![]);
    // 대조: 같은 글자를 코드로 쓰면 센다.
    assert_eq!(
        judge("popup_below_widget_unfocused::<()>(ui, id, &r, c, |ui| {});"),
        (vec![1], 1)
    );
}

/// egui 기본 선택 행. 열린 ComboBox 목록 안에서는 쓰지 않는다.
const EGUI_SELECTABLE: &[&str] = &["selectable_value(", "selectable_label("];

/// `open` 위치의 `{` 와 짝이 되는 `}` 까지의 본문.
fn brace_body(code: &str, open: usize) -> &str {
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &code[open..open + i];
                }
            }
            _ => {}
        }
    }
    &code[open..]
}

/// egui 기본 선택 행을 쓰는 ComboBox 의 줄 번호와 검사한 ComboBox 수.
fn combo_rows(src: &str) -> (Vec<usize>, usize) {
    let code = crate::source_text::mask_comments_aligned(src);
    let mut offenders = Vec::new();
    let mut seen = 0;
    for (at, _) in code.match_indices("egui::ComboBox::from_id_salt(") {
        let Some(rel) = code[at..].find(".show_ui(ui, |ui| {") else {
            continue;
        };
        seen += 1;
        let open = at + rel + ".show_ui(ui, |ui| ".len();
        if EGUI_SELECTABLE
            .iter()
            .any(|e| brace_body(&code, open).contains(e))
        {
            offenders.push(code[..at].matches('\n').count() + 1);
        }
    }
    (offenders, seen)
}

/// 목록 행을 호출자 클로저로 받는 ComboBox 도우미를 쓰는 파일과 그 호출 문자열.
const HELPER_COMBO_FILE: &str = "src/adapters/ui/popup/kinds/remote_tool.rs";
const HELPER_COMBO_CALL: &str = "combo(";
/// 공용 옵션 행 함수.
const SHARED_ROWS: &[&str] = &["menu_option", "menu_option_value"];

/// `open` 위치의 `(` 와 짝이 되는 `)` 의 위치. `code` 는 리터럴·주석을 가린 텍스트다.
fn paren_end(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 인자 범위 `args`(리터럴·주석을 가린 텍스트)의 마지막 최상위 인자. 괄호·대괄호·중괄호 깊이 0 의 쉼표로 나누고
/// 끝의 빈 인자(뒤따르는 쉼표)는 건너뛴다. 비었는지는 같은 바이트 구간의 `kept`(주석만 가리고 리터럴은 남긴 텍스트)로
/// 본다. 가린 문자·문자열 리터럴 인자는 공백이지만 빈 인자가 아니다. 돌려주는 값은 그 인자의 시작 위치(범위 안
/// 상대)와 앞뒤 공백을 뺀 가린 텍스트다.
fn last_top_level_arg<'a>(args: &'a str, kept: &str) -> Option<(usize, &'a str)> {
    let mut depth = 0isize;
    let mut start = 0;
    let mut last = None;
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                last = Some((start, &args[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = &args[start..];
    let (at, arg) = if kept[start..].trim().is_empty() {
        last?
    } else {
        (start, tail)
    };
    let lead = arg.len() - arg.trim_start().len();
    Some((at + lead, arg.trim()))
}

/// 마지막 최상위 인자가 `|이름| { .. }` 클로저 하나이면 그 매개변수 이름과 본문(중괄호 안). `kept` 는
/// `last_top_level_arg` 와 같다.
fn last_closure<'a>(args: &'a str, kept: &str) -> Option<(&'a str, &'a str)> {
    let (_, arg) = last_top_level_arg(args, kept)?;
    let rest = arg.strip_prefix('|')?;
    let name_len = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
    if name_len == 0 {
        return None;
    }
    let body = rest[name_len..]
        .strip_prefix('|')?
        .trim_start()
        .strip_prefix('{')?
        .strip_suffix('}')?;
    Some((&rest[..name_len], body))
}

/// 본문(리터럴·주석을 가린 텍스트)이 공용 옵션 행 함수를 정확한 이름으로 부르고 첫 인자로 `param` 을 넘기는지.
fn calls_shared_row(body: &str, param: &str) -> bool {
    SHARED_ROWS.iter().any(|row| {
        body.match_indices(&format!("{row}(")).any(|(at, _)| {
            if body[..at].chars().next_back().is_some_and(is_ident) {
                return false;
            }
            let arg = body[at + row.len() + 1..].trim_start();
            arg.strip_prefix(param)
                .is_some_and(|r| r.trim_start().starts_with(','))
        })
    })
}

/// 도우미 `combo(` 호출 중 마지막 최상위 인자(목록 행 클로저)가 egui 기본 선택 행을 쓰거나 공용 옵션 행을 그
/// 클로저의 `Ui` 로 부르지 않는 호출의 줄 번호와 검사한 호출 수. 괄호 짝·인자 경계·클로저·공용 행 판정은
/// 문자열·문자 리터럴과 주석을 바이트 정렬로 가린 사본(`code`)에서, 마지막 구간이 비었는지(끝 쉼표인지)는 같은
/// 바이트 구간을 주석만 가린 사본(`kept`)에서 본다. 앞 글자가 식별자·`.` 이면 다른 이름이고, `fn combo(` 는 정의다. 마지막 인자가
/// 클로저가 아닌 호출도 위반이다.
fn helper_combo_rows(src: &str) -> (Vec<usize>, usize) {
    let code = crate::source_text::mask_non_code_aligned(src);
    let kept = crate::source_text::mask_comments_aligned(src);
    let mut offenders = Vec::new();
    let mut seen = 0;
    for (at, _) in code.match_indices(HELPER_COMBO_CALL) {
        let before = code[..at].chars().next_back();
        if before.is_some_and(|c| is_ident(c) || c == '.') || code[..at].ends_with("fn ") {
            continue;
        }
        seen += 1;
        let open = at + HELPER_COMBO_CALL.len() - 1;
        let line = code[..at].matches('\n').count() + 1;
        let Some(close) = paren_end(&code, open) else {
            offenders.push(line);
            continue;
        };
        let args = &code[open + 1..close];
        let ok = last_closure(args, &kept[open + 1..close]).is_some_and(|(param, body)| {
            !EGUI_SELECTABLE.iter().any(|e| body.contains(e)) && calls_shared_row(body, param)
        });
        if !ok {
            offenders.push(line);
        }
    }
    (offenders, seen)
}

#[test]
fn every_combo_helper_list_draws_shared_option_rows() {
    let src = rust_sources()
        .into_iter()
        .find(|(rel, _)| rel.to_string_lossy().replace('\\', "/") == HELPER_COMBO_FILE)
        .map(|(_, src)| src)
        .unwrap_or_else(|| panic!("{HELPER_COMBO_FILE} 를 순회에서 찾지 못했다"));
    let (offenders, seen) = helper_combo_rows(&src);
    // 현재 도우미 호출은 5곳이다. 순회가 비거나 호출 문자열이 낡아 0건으로 통과하는 것을 막는 하한이다.
    assert!(
        seen >= 5,
        "{HELPER_COMBO_FILE} 의 combo( 호출을 {seen}곳만 찾았다(하한 5). 호출 문자열을 확인한다."
    );
    assert!(
        offenders.is_empty(),
        "combo( 의 목록 행이 egui 기본 선택 행을 쓰거나 공용 menu_option · menu_option_value 를 쓰지 않는다:\n{}",
        offenders
            .iter()
            .map(|l| format!("{HELPER_COMBO_FILE}:{l}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn the_helper_combo_judge_reads_the_row_closure() {
    let shared = "fn combo(ui: &mut Ui, items: impl FnOnce(&mut Ui)) {}\ncombo(ui, pen, \"a\", sel, None, |ui| {\n    menu_option_value(ui, th, &mut v, 1, \"x\");\n});\nui.selectable_value(&mut w, 2, \"y\");";
    assert_eq!(helper_combo_rows(shared), (vec![], 1));
    let egui_row = "\ncombo(ui, pen, \"a\", sel, None, |ui| {\n    ui.selectable_value(&mut v, 1, \"x\");\n    menu_option(ui, th, false, \"y\");\n});";
    assert_eq!(helper_combo_rows(egui_row), (vec![2], 1));
    let no_shared = "combo(ui, pen, \"a\", sel, None, |ui| {\n    ui.label(\"x\");\n});\nreport_combo(x);\nself.combo(y);";
    assert_eq!(helper_combo_rows(no_shared), (vec![1], 1));
    // 행 클로저 매개변수 이름이 달라도 그 호출의 마지막 클로저를 본다. 뒤 호출의 공용 행으로 통과하지 않는다.
    let renamed = "combo(ui, pen, \"a\", sel, None, |rows| {\n    rows.selectable_value(&mut v, 1, \"x\");\n});\nform_row(ui, th, t(\"b\"), |ui| {\n    menu_option_value(ui, th, &mut w, 2, \"y\");\n});";
    assert_eq!(helper_combo_rows(renamed), (vec![1], 1));
    // 공용 행은 정확한 이름의 호출이고 첫 인자가 그 클로저의 매개변수다.
    let lookalike = "combo(ui, pen, \"a\", sel, None, |ui| {\n    menu_option_valuex(ui, th, &mut v, 1, \"x\");\n});";
    assert_eq!(helper_combo_rows(lookalike), (vec![1], 1));
    let outer_ui = "combo(ui, pen, \"a(\", sel, None, |rows| {\n    menu_option_value(ui, th, &mut v, 1, \"x\");\n});";
    assert_eq!(helper_combo_rows(outer_ui), (vec![1], 1));
    let rows_ok = "combo(ui, pen, \"a\", sel, None, |rows| {\n    tasty_ui_widgets::menu_option_value(rows, th, &mut v, 1, \"x\");\n},);";
    assert_eq!(helper_combo_rows(rows_ok), (vec![], 1));
    // 마지막 인자가 클로저가 아니면 위반이다.
    let trailing =
        "combo(ui, pen, \"a\", sel, |ui| {\n    menu_option(ui, th, false, \"x\");\n}, None);";
    assert_eq!(helper_combo_rows(trailing), (vec![1], 1));
    // 문자열 안의 공용 행 이름은 호출이 아니다.
    let in_string =
        "combo(ui, pen, \"a\", sel, None, |rows| {\n    rows.label(\"menu_option(rows,\");\n});";
    assert_eq!(helper_combo_rows(in_string), (vec![1], 1));
    // 행 클로저 안의 중첩 클로저는 마지막 인자가 아니다. 바깥 클로저 본문 전체를 본다.
    let nested = "combo(ui, pen, \"a\", sel, None, |rows| {\n    rows.horizontal(|inner| {\n        inner.add_space(1.0);\n    });\n    menu_option_value(rows, th, &mut v, 1, \"x\");\n});";
    assert_eq!(helper_combo_rows(nested), (vec![], 1));
    // 문자열 안의 짝 없는 중괄호는 인자 범위를 넘기지 않는다. 뒤 호출은 따로 판정한다.
    let open_brace = "combo(ui, pen, \"a\", sel, None, |rows| {\n    rows.label(\"{\");\n    menu_option(rows, th, false, \"x\");\n});\ncombo(ui, pen, \"b\", sel, None, |ui| {\n    ui.selectable_value(&mut v, 1, \"x\");\n});";
    assert_eq!(helper_combo_rows(open_brace), (vec![5], 2));
    // 가린 리터럴 마지막 인자는 끝 쉼표가 아니다. 마지막 인자가 클로저가 아니므로 위반이다.
    let literal_tail = "combo(ui, pen, \"a\", sel, |rows| {\n    menu_option(rows, th, false, \"x\");\n}, \"tail\");";
    assert_eq!(helper_combo_rows(literal_tail), (vec![1], 1));
    let char_tail =
        "combo(ui, pen, \"a\", sel, |rows| {\n    menu_option(rows, th, false, \"x\");\n}, 'x');";
    assert_eq!(helper_combo_rows(char_tail), (vec![1], 1));
}

#[test]
fn every_open_combo_box_list_draws_shared_option_rows() {
    let mut offenders = Vec::new();
    let mut seen = 0;
    for (rel, src) in rust_sources() {
        let rel = rel.to_string_lossy().replace('\\', "/");
        if super::is_guard_source(&rel) {
            continue;
        }
        let (lines, n) = combo_rows(&src);
        seen += n;
        offenders.extend(lines.into_iter().map(|l| format!("{rel}:{l}")));
    }
    // 현재 ComboBox 는 3곳이다(시험 하네스 1곳 포함). 순회가 비거나 진입 문자열이 낡아 0건으로 통과하는 것을 막는 하한이다.
    assert!(
        seen >= 3,
        "ComboBox 를 {seen}곳만 찾았다(하한 3). 순회 범위와 진입 문자열을 확인한다."
    );
    assert!(
        offenders.is_empty(),
        "열린 ComboBox 목록이 egui 기본 선택 행을 쓴다. 공용 menu_option · menu_option_value 로 그린다:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_combo_judge_tells_shared_rows_from_egui_selectable_rows() {
    let shared = "egui::ComboBox::from_id_salt(\"a\").show_ui(ui, |ui| {\n    menu_option_value(ui, th, &mut v, 1, \"x\");\n});\nui.selectable_value(&mut w, 2, \"y\");";
    assert_eq!(combo_rows(shared), (vec![], 1));
    let egui_row = "\negui::ComboBox::from_id_salt(\"a\").show_ui(ui, |ui| {\n    if ui.selectable_label(true, \"x\").clicked() {}\n});";
    assert_eq!(combo_rows(egui_row), (vec![2], 1));
}
