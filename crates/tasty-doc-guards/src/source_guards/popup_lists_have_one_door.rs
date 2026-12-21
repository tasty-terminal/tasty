//! host·plugin 팝업의 소유 목록은 입구 모듈 하나로만 바뀐다.
//!
//! 레이아웃 노드와 팝업은 자기 위에 뜬 팝업 목록(`PopupLists`)을 소유하고, 팝업이 어느 목록에 들어
//! 있는지가 곧 소속이다(부모 칸을 따로 두지 않는다). 그 사실이 어긋나지 않도록 아래를 고정한다.
//!
//! 1. 팝업 값이 살아나는 자리(닫힘 표지 `CloseTicket::open` 발급)는 입구 모듈 `lists.rs`의 `insert` 한 곳이다.
//!    입구 밖 popup 모듈은 표지 칸 `ticket`에 값을 쓰거나 옮기지 않는다. 선언 템플릿(등록 원본)은 `ticket: None`이다.
//! 2. 목록의 붙이기·옮기기·떼기(`LIST_EDITS`)는 `impl PopupLists`의 비공개 함수다. 입구 밖 popup 모듈은
//!    목록(`….popups`)에서 그 함수를 부르지 않고 `PopupManager`의 입구 메서드(`place`·`detach` 등)를 쓴다.
//!    `PopupLists` 이름은 관리자의 칸 타입 한 곳에만 나온다.
//! 3. 목록·관리자·팝업 값·표지를 통째로 바꾸거나 꺼내지 않는다: `mem::take`·`replace`·`swap`과 `….popups =` 대입은
//!    저장소 전체, 목록 전체의 가변 대여 `&mut self.popups`는 목록이 보이는 popup 모듈에서 본다. 그리기 패스가
//!    관리자를 잠시 빼고 되돌리는 `frame.rs` 한 쌍만 예외이고, 시험 코드는 보지 않는다.
//! 4. 소속을 따로 드는 칸을 더하지 않는다. 팝업 값·관리자·목록의 칸과 자식 목록의 두 노드 타입을 검사한다.
//!    plugin 선언 색인은 노드 키를 가리키며 실제 소속은 View의 트리가 갖는다.
//!
//! 주석·문자열을 가린 원문에서 본다. 한계: 매크로가 만든 이름, 경로 없이 가져온 `replace`(`use std::mem::replace`),
//! 별칭(`use … as`)과 trait 객체를 거친 간접 호출은 추적하지 않는다. 비공개 함수 호출 자체는 컴파일러가 막고,
//! 이 가드는 그 가시성과 칸 목록이 넓어지는 것과 입구 모듈 안에서도 막지 못하는 통째 교체를 잡는다.

use std::collections::BTreeSet;
use std::ops::Range;

use super::{line_of, matching_delim, word_positions};
use crate::source_text::mask_non_code_aligned;

const POPUP: &str = "src/adapters/ui/popup.rs";
const POPUP_DIR: &str = "src/adapters/ui/popup/";
const LISTS: &str = "src/adapters/ui/popup/lists.rs";
const LISTS_TESTS: &str = "src/adapters/ui/popup/tests/lists_tests.rs";
const TICKET: &str = "src/adapters/ui/popup/close_ticket.rs";
const PLUGIN_MANAGER: &str = "crates/tasty-host-plugin/src/manager.rs";
const PLUGIN_KEYS: &str = "crates/tasty-host-plugin/src/manager/popup_keys.rs";
const VIEW_STATE: &str = "src/state/main.rs";
const OWNERSHIP_FILES: [&str; 6] = [
    POPUP,
    LISTS,
    TICKET,
    PLUGIN_MANAGER,
    PLUGIN_KEYS,
    VIEW_STATE,
];
/// 그리기 패스가 관리자를 잠시 빼고 되돌리는 자리.
const DRAW_SWAP: &str = "src/adapters/ui/popup/frame.rs";

/// `impl PopupLists`의 목록 변경 함수.
const LIST_EDITS: [&str; 10] = [
    "insert",
    "bind",
    "refresh",
    "remove",
    "remove_entry",
    "list_mut",
    "update_paths",
    "relocate",
    "insert_plugin",
    "remove_plugin",
];

/// 소속을 드는 칸으로 읽히는 이름 조각.
const OWNERSHIP_WORDS: [&str; 5] = ["parent", "scope", "owner", "address", "layout"];

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `at` 앞(공백 제외)과 `word` 뒤(공백 제외)의 원문.
fn before(masked: &str, at: usize) -> &str {
    masked[..at].trim_end()
}

fn after<'a>(masked: &'a str, at: usize, word: &str) -> &'a str {
    masked[at + word.len()..].trim_start()
}

/// `text`가 식별자 `name`으로 끝나는가(앞이 식별자 문자가 아님).
fn ends_with_word(text: &str, name: &str) -> bool {
    text.strip_suffix(name)
        .is_some_and(|head| !head.chars().next_back().is_some_and(is_ident_char))
}

/// `at`의 이름이 `….name.` 뒤에 붙은 메서드·칸인가. `plugin_window_popups.insert`는 `popups`가 아니다.
fn receiver_is(masked: &str, at: usize, name: &str) -> bool {
    before(masked, at)
        .strip_suffix('.')
        .is_some_and(|head| ends_with_word(head.trim_end(), name))
}

/// `word` 뒤가 대입(`=`이되 `==`·`=>`가 아님)인가.
fn assigned(masked: &str, at: usize, word: &str) -> bool {
    let rest = after(masked, at, word);
    rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>")
}

/// 규칙 1: `CloseTicket::open`(함수 값으로 쓰는 자리 포함).
fn ticket_issues(masked: &str) -> Vec<usize> {
    word_positions(masked, "CloseTicket")
        .into_iter()
        .filter(|at| {
            after(masked, *at, "CloseTicket")
                .strip_prefix("::")
                .is_some_and(|rest| ends_with_word_prefix(rest.trim_start(), "open"))
        })
        .collect()
}

/// `text`가 식별자 `name`으로 시작하는가(뒤가 식별자 문자가 아님).
fn ends_with_word_prefix(text: &str, name: &str) -> bool {
    text.strip_prefix(name)
        .is_some_and(|tail| !tail.chars().next().is_some_and(is_ident_char))
}

/// 규칙 1: `.ticket`에 쓰는 자리: 대입, `replace`·`insert`·`get_or_insert*`.
fn ticket_writes(masked: &str) -> Vec<usize> {
    word_positions(masked, "ticket")
        .into_iter()
        .filter(|at| before(masked, *at).ends_with('.'))
        .filter(|at| {
            assigned(masked, *at, "ticket")
                || after(masked, *at, "ticket")
                    .strip_prefix('.')
                    .is_some_and(|call| {
                        let call = call.trim_start();
                        ["replace", "insert"]
                            .iter()
                            .any(|m| ends_with_word_prefix(call, m))
                            || call.starts_with("get_or_insert")
                    })
        })
        .collect()
}

/// 규칙 1: 칸 자리의 `ticket`(리터럴·선언)인데 값이 템플릿의 `None`이나 선언 타입 `Option<…>`이 아닌 자리.
fn ticket_field_values(masked: &str, within: Range<usize>) -> Vec<usize> {
    word_positions(masked, "ticket")
        .into_iter()
        .filter(|at| within.contains(at))
        .filter(|at| before(masked, *at).ends_with(['{', ',']))
        .filter(|at| {
            let rest = after(masked, *at, "ticket");
            match rest.strip_prefix(':').filter(|_| !rest.starts_with("::")) {
                Some(value) => {
                    let value = value.trim_start();
                    !(ends_with_word_prefix(value, "None") || value.starts_with("Option<"))
                }
                None => rest.starts_with([',', '}']),
            }
        })
        .collect()
}

/// `NAME { … }`(선언·리터럴)의 본문 범위. `struct`만 고르면 선언 하나다.
fn braced_bodies(masked: &str, name: &str, declaration_only: bool) -> Vec<Range<usize>> {
    word_positions(masked, name)
        .into_iter()
        .filter(|at| !declaration_only || ends_with_word(before(masked, *at), "struct"))
        .filter_map(|at| {
            let open = masked.len() - after(masked, at, name).len();
            masked[open..]
                .starts_with('{')
                .then(|| Some(open..matching_delim(masked, open)?))
                .flatten()
        })
        .collect()
}

/// 규칙 2: 목록(`….popups`)에서 목록 변경 함수를 부르는 자리.
fn list_edit_calls(masked: &str) -> Vec<usize> {
    LIST_EDITS
        .iter()
        .flat_map(|name| word_positions(masked, name))
        .filter(|at| receiver_is(masked, *at, "popups"))
        .collect()
}

/// 최상위 쉼표로 나눈 인자. 공백은 하나로 줄인다.
fn top_level_args(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        out.last_mut().expect("one arg").push(c);
    }
    out.into_iter()
        .map(|arg| arg.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|arg| !arg.is_empty())
        .collect()
}

/// 바꿀 자리 인자가 목록·관리자(`&mut ….popups`)·표지(`&mut ….ticket`)이거나, 목록·조회(`instance_mut` 등)에서
/// 얻은 팝업 값 하나(`&mut ….popups[i]`, 이미 `&mut`를 내는 `state.popups.instance_mut(id).unwrap()`)인가.
/// 팝업 값의 칸 하나(`….payload`)는 해당하지 않는다.
fn names_a_whole_owner(arg: &str) -> bool {
    let borrowed = arg.strip_prefix("&mut");
    let place = borrowed
        .unwrap_or(arg)
        .trim()
        .trim_start_matches('*')
        .trim();
    if borrowed.is_some() && (ends_with_word(place, "popups") || ends_with_word(place, "ticket")) {
        return true;
    }
    let lookup = ["popups", "instance_mut", "entries_of_mut"]
        .iter()
        .any(|name| place.contains(name));
    lookup && place.ends_with([')', ']'])
}

/// 규칙 3: `mem::take`·`replace`·`swap`으로 목록·관리자·팝업 값·표지를 통째로 다루는 자리.
fn whole_takes(masked: &str) -> Vec<usize> {
    ["take", "replace", "swap"]
        .iter()
        .flat_map(|name| {
            word_positions(masked, name).into_iter().filter(move |at| {
                let open = masked.len() - after(masked, *at, name).len();
                before(masked, *at).ends_with("mem::")
                    && masked[open..].starts_with('(')
                    && matching_delim(masked, open).is_some_and(|close| {
                        // take·replace는 첫 인자가 바꿀 자리이고 swap은 둘 다다.
                        let places = if *name == "swap" { 2 } else { 1 };
                        top_level_args(&masked[open + 1..close])
                            .iter()
                            .take(places)
                            .any(|arg| names_a_whole_owner(arg))
                    })
            })
        })
        .collect()
}

/// 규칙 3: 통째 대입: `….popups = …`, `….popups[i] = …`, 조회가 낸 팝업 값 `*state.popups.instance_mut(id).unwrap() = …`.
/// 칸 하나(`….payload = …`)와 복합 대입·비교는 해당하지 않는다. 대입 문의 왼쪽은 직전 `;`·`{`·`}` 뒤부터다.
fn whole_assignments(masked: &str) -> Vec<usize> {
    masked
        .match_indices('=')
        .map(|(at, _)| at)
        .filter(|at| {
            let prev = masked[..*at].chars().next_back();
            let next = masked[at + 1..].chars().next();
            !prev.is_some_and(|c| "=!<>+-*/%&|^".contains(c))
                && !next.is_some_and(|c| c == '=' || c == '>')
        })
        .filter_map(|at| {
            let start = masked[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
            let lhs = masked[start..at].trim();
            let lhs_at = at - masked[start..at].trim_start().len();
            assigns_a_whole_owner(lhs).then_some(lhs_at)
        })
        .collect()
}

fn assigns_a_whole_owner(lhs: &str) -> bool {
    if let Some(place) = lhs.strip_prefix('*') {
        return names_a_whole_owner(place.trim());
    }
    // `….popups[i]`: 마지막 괄호 묶음 앞이 `popups`.
    let indexed = lhs
        .strip_suffix(']')
        .and_then(|head| head.rfind('[').map(|open| head[..open].trim_end()))
        .is_some_and(|head| ends_with_word(head, "popups"));
    let field = lhs
        .rsplit_once('.')
        .is_some_and(|(_, last)| last.trim() == "popups");
    indexed || field
}

/// 규칙 3: 목록 전체의 가변 대여 `&mut self.popups`(뒤에 `.`·`[`가 없는 자리).
fn whole_list_borrows(masked: &str) -> Vec<usize> {
    word_positions(masked, "popups")
        .into_iter()
        .filter(|at| receiver_is(masked, *at, "self"))
        .filter(|at| {
            let head = before(masked, *at).strip_suffix('.').unwrap_or("");
            let head = head.trim_end().strip_suffix("self").unwrap_or("");
            ends_with_word(head.trim_end(), "mut")
                && !after(masked, *at, "popups").starts_with(['.', '['])
        })
        .collect()
}

/// `struct NAME { … }`의 칸 이름.
fn struct_fields(masked: &str, name: &str) -> Option<Vec<String>> {
    let body = braced_bodies(masked, name, true).into_iter().next()?;
    let fields = top_level_args(&masked[body.start + 1..body.end])
        .into_iter()
        .filter_map(|segment| {
            let mut rest = segment.as_str();
            while rest.starts_with("#[") {
                rest = rest[matching_delim(rest, 1)? + 1..].trim_start();
            }
            if let Some(tail) = rest.strip_prefix("pub") {
                rest = tail.trim_start();
                if rest.starts_with('(') {
                    rest = rest[matching_delim(rest, 0)? + 1..].trim_start();
                }
            }
            let end = rest.find(|c: char| !is_ident_char(c)).unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_string())
        })
        .collect();
    Some(fields)
}

/// 이름이 `name`인 함수의 머리(직전 `{`·`}`·`;` 뒤부터 `fn`까지)와 본문 범위.
fn fn_items<'a>(masked: &'a str, name: &str) -> Vec<(&'a str, Range<usize>)> {
    word_positions(masked, "fn")
        .into_iter()
        .filter(|at| ends_with_word_prefix(after(masked, *at, "fn"), name))
        .filter_map(|at| {
            let head = &masked[masked[..at].rfind(['{', '}', ';']).map_or(0, |i| i + 1)..at];
            let open = at + masked[at..].find('{')?;
            Some((head, open..matching_delim(masked, open)?))
        })
        .collect()
}

/// `impl PopupLists { … }` 안의 목록 변경 함수 중 공개한 것.
fn public_list_edits(masked: &str) -> Vec<&'static str> {
    // 고유 impl만: `impl Index<usize> for PopupLists`는 `impl` 바로 뒤가 `PopupLists`가 아니다.
    let impls: Vec<Range<usize>> = braced_bodies(masked, "PopupLists", false)
        .into_iter()
        .filter(|body| {
            let head = before(masked, body.start);
            ends_with_word(head, "PopupLists")
                && ends_with_word(head[..head.len() - "PopupLists".len()].trim_end(), "impl")
        })
        .collect();
    LIST_EDITS
        .iter()
        .copied()
        .filter(|name| {
            fn_items(masked, name).iter().any(|(head, body)| {
                impls.iter().any(|i| i.contains(&body.start))
                    && !word_positions(head, "pub").is_empty()
            })
        })
        .collect()
}

fn ownership_fields(fields: &[String]) -> BTreeSet<&str> {
    fields
        .iter()
        .map(String::as_str)
        .filter(|f| OWNERSHIP_WORDS.iter().any(|w| f.contains(w)))
        .collect()
}

/// 시험일 때만 참인 cfg 항목(`cfg(test)`·`cfg(all(test, …))`)을 비우고 주석·문자열을 가린 사본.
/// `any(windows, test)`처럼 시험 밖에서도 참인 항목은 남는다(`cfg_predicate::implies`). 줄 번호는 원문과 같다.
fn shipped_code(raw: &str) -> String {
    mask_non_code_aligned(&crate::cfg_predicate::blank_gated_lines(raw, "test"))
}

/// 3번 규칙에 걸린 자리. 목록 전체 대여는 목록 타입이 보이는 popup 모듈에서만 본다.
fn whole_sites(shipped: &str, popup_module: bool) -> Vec<usize> {
    let mut sites = whole_takes(shipped);
    sites.extend(whole_assignments(shipped));
    if popup_module {
        sites.extend(whole_list_borrows(shipped));
    }
    sites
}

/// 저장소 한 번 순회의 결과. 규칙마다 한 함수가 파일 하나를 본다.
#[derive(Default)]
struct Scan {
    problems: BTreeSet<String>,
    seen: BTreeSet<String>,
    issues_in_insert: usize,
    draw_swaps: BTreeSet<usize>,
}

/// 파일 하나와 그 가린 사본.
struct Source<'a> {
    rel: String,
    raw: &'a str,
    masked: String,
}

impl Source<'_> {
    fn popup_module(&self) -> bool {
        self.rel == POPUP || self.rel.starts_with(POPUP_DIR)
    }

    fn door(&self) -> bool {
        self.rel == LISTS || self.rel == LISTS_TESTS
    }
}

impl Scan {
    /// 걸린 자리. 같은 줄이 두 검사에 걸려도 한 번만 센다.
    fn report(&mut self, rel: &str, masked: &str, sites: Vec<usize>, what: &str) {
        for at in sites {
            self.problems
                .insert(format!("  {rel}:{}: {what}", line_of(masked, at)));
        }
    }

    /// 규칙 1: 살아나는 자리와 표지 칸.
    fn live_values(&mut self, src: &Source) {
        let (rel, masked) = (src.rel.as_str(), src.masked.as_str());
        let insert_bodies = if rel == LISTS {
            fn_items(masked, "insert")
        } else {
            Vec::new()
        };
        let (inside, outside): (Vec<usize>, Vec<usize>) = ticket_issues(masked)
            .into_iter()
            .partition(|at| insert_bodies.iter().any(|(_, body)| body.contains(at)));
        self.issues_in_insert += inside.len();
        self.report(
            rel,
            masked,
            outside,
            "`CloseTicket::open`은 `PopupLists::insert`에서만 부른다",
        );
        if !src.popup_module() || src.door() || rel == TICKET {
            return;
        }
        self.report(
            rel,
            masked,
            ticket_writes(masked),
            "입구 밖에서 `ticket`에 쓴다",
        );
        let mut literals = braced_bodies(masked, "PopupState", false);
        if rel == POPUP {
            literals.push(0..masked.len());
        }
        let values = literals
            .into_iter()
            .flat_map(|r| ticket_field_values(masked, r))
            .collect();
        self.report(rel, masked, values, "`ticket` 칸은 템플릿의 `None`만 쓴다");
    }

    /// 규칙 2: 목록 변경 함수와 목록 타입 이름.
    fn list_edits(&mut self, src: &Source) {
        if !src.popup_module() || src.door() {
            return;
        }
        let (rel, masked) = (src.rel.as_str(), src.masked.as_str());
        self.report(
            rel,
            masked,
            list_edit_calls(masked),
            "입구 밖에서 목록 변경 함수를 부른다",
        );
        let names = word_positions(masked, "PopupLists");
        if names.len() != usize::from(rel == POPUP) {
            self.report(
                rel,
                masked,
                names,
                "`PopupLists`는 관리자의 칸 타입 한 곳에만 쓴다",
            );
        }
    }

    /// 규칙 3: 통째 교체·꺼내기. 제품 코드만 본다(시험 전용 파일과 시험일 때만 참인 cfg 항목을 뺀다).
    fn whole_replacements(&mut self, src: &Source) {
        if src.door() {
            return;
        }
        let shipped = shipped_code(src.raw);
        let sites = whole_sites(&shipped, src.popup_module());
        if src.rel == DRAW_SWAP {
            self.draw_swaps
                .extend(sites.iter().map(|at| line_of(&shipped, *at)));
        } else {
            self.report(
                &src.rel,
                &shipped,
                sites,
                "목록·관리자·팝업 값을 통째로 바꾸거나 꺼낸다",
            );
        }
    }

    /// 규칙 4: 칸 목록과 목록 함수의 가시성.
    fn fields(&mut self, src: &Source) {
        let (rel, masked) = (src.rel.as_str(), src.masked.as_str());
        let pinned: &[(&str, &[&str])] = match rel {
            LISTS => &[
                (
                    "PopupLists",
                    &[
                        "layouts",
                        "addresses",
                        "plugins",
                        "parent_closed_plugins",
                        "stale_frame",
                        "order",
                        "last_rank",
                        "last_quiet_rank",
                        "placement_pass",
                        "layout",
                    ],
                ),
                ("Entry", &["content", "children"]),
                ("Address", &["layout", "path"]),
                ("LayoutOwner", &["key", "scope"]),
            ],
            PLUGIN_MANAGER => &[(
                "PopupInstance",
                &["plugin_id", "popup_id", "contribute", "z_seq"],
            )],
            PLUGIN_KEYS => &[
                ("PopupKeys", &["by_instance", "instance_of", "by_decl"]),
                ("PopupKeyEntry", &["key", "owned"]),
            ],
            TICKET => &[
                ("PopupLifetimes", &["instances", "closed"]),
                ("CloseTicket", &["key", "reason", "owner"]),
            ],
            // 팝업 관리자와 상태에서는 소속으로 읽히는 칸만 고정한다.
            POPUP => &[
                ("PopupState", &["layout", "scope_visible"]),
                ("PopupManager", &[]),
            ],
            _ => &[],
        };
        for (name, want) in pinned {
            let fields = struct_fields(masked, name)
                .unwrap_or_else(|| panic!("{rel}에 `{name}` 선언이 없다"));
            let got: Vec<&str> = if rel == POPUP {
                ownership_fields(&fields).into_iter().collect()
            } else {
                fields.iter().map(String::as_str).collect()
            };
            if got != *want {
                self.problems.insert(format!(
                    "  {rel}: `{name}`의 칸이 {got:?}다({want:?}여야 한다)"
                ));
            }
        }
        if rel == VIEW_STATE {
            let body = braced_bodies(masked, "MainViewState", true)
                .pop()
                .expect("View state");
            assert!(
                word_positions(&masked[body], "plugin_window_popups").is_empty(),
                "a View keeps its plugin popups in its popup tree"
            );
        }
        if rel != LISTS {
            return;
        }
        let content = braced_bodies(masked, "Content", false)
            .into_iter()
            .find(|body| {
                ends_with_word(
                    before(masked, body.start)
                        .trim_end_matches("Content")
                        .trim_end(),
                    "enum",
                )
            })
            .expect("popup entry content enum");
        let variants = top_level_args(&masked[content.start + 1..content.end])
            .into_iter()
            .map(|v| v.split_whitespace().collect::<String>())
            .collect::<Vec<_>>();
        assert_eq!(variants, ["Host(Box<PopupState>)", "Plugin(PluginPopup)"]);
        let plugin = braced_bodies(masked, "PluginPopup", true)
            .pop()
            .expect("owned plugin state");
        assert_eq!(
            masked[plugin.start + 1..plugin.end]
                .split_whitespace()
                .collect::<String>(),
            "id:u64,key:OwnedNodeKey,rank:u64,quiet_rank:u64,expanded:bool,scope_visible:bool,placed_in:Option<u64>,policy:Option<PopupInputPolicy>,"
        );
        let pub_fields = braced_bodies(masked, "PopupLists", true)
            .iter()
            .any(|body| !word_positions(&masked[body.clone()], "pub").is_empty());
        if pub_fields {
            self.problems
                .insert(format!("  {rel}: `PopupLists`의 칸은 비공개여야 한다"));
        }
        for name in public_list_edits(masked) {
            self.problems
                .insert(format!("  {rel}: `PopupLists::{name}`은 비공개여야 한다"));
        }
    }
}

#[test]
fn host_popup_lists_change_only_through_their_door() {
    let files = super::rust_sources();
    assert!(
        super::scanned_units(&files).contains("src"),
        "수집 단위에 `src`가 없다."
    );
    let test_only = crate::shipping_scope::test_only_files(&crate::repo_root(), &files);
    let mut scan = Scan::default();
    for (rel_path, raw) in &files {
        let src = Source {
            rel: rel_path.to_string_lossy().replace('\\', "/"),
            raw,
            masked: mask_non_code_aligned(raw),
        };
        if OWNERSHIP_FILES.contains(&src.rel.as_str()) {
            scan.seen.insert(src.rel.clone());
        }
        scan.live_values(&src);
        scan.list_edits(&src);
        if !test_only.contains(rel_path) {
            scan.whole_replacements(&src);
        }
        scan.fields(&src);
    }
    assert_eq!(
        scan.seen.len(),
        OWNERSHIP_FILES.len(),
        "{OWNERSHIP_FILES:?} 중 수집되지 않은 파일이 있다: {:?}",
        scan.seen
    );
    assert_eq!(
        scan.issues_in_insert, 1,
        "`PopupLists::insert`가 `CloseTicket::open`을 한 번 불러야 한다"
    );
    assert_eq!(
        scan.draw_swaps.len(),
        2,
        "관리자 교체는 `{DRAW_SWAP}` 그리기 패스의 빼기·되돌리기 두 줄뿐이어야 한다: {:?}",
        scan.draw_swaps
    );
    assert!(
        scan.problems.is_empty(),
        "host 팝업 목록은 `{LISTS}`의 입구로만 바뀐다:\n{}",
        scan.problems.into_iter().collect::<Vec<_>>().join("\n")
    );
}

fn hits(detect: fn(&str) -> Vec<usize>, src: &str) -> usize {
    detect(&mask_non_code_aligned(src)).len()
}

#[test]
fn ticket_detectors() {
    for src in [
        "p.ticket = Some(CloseTicket::open(&l, id));",
        "let f = CloseTicket :: open;",
    ] {
        assert_eq!(hits(ticket_issues, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "// CloseTicket::open(&l, id)",
        "let s = \"CloseTicket::open\";",
        "CloseTicket::opener()",
        "MyCloseTicket::open()",
    ] {
        assert_eq!(hits(ticket_issues, src), 0, "걸리면 안 된다: {src}");
    }
    for src in [
        "a.ticket = b.ticket.take();",
        "a.ticket=other;",
        "a.ticket.replace(t);",
        "a.ticket.insert(t);",
        "a.ticket.get_or_insert_with(|| t);",
    ] {
        assert_eq!(hits(ticket_writes, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "drop(p.ticket.take());",
        "if a.ticket == b {}",
        "debug_assert!(self.ticket.is_none());",
        "let ticket = 1;",
        "ticket.reason = r;",
    ] {
        assert_eq!(hits(ticket_writes, src), 0, "걸리면 안 된다: {src}");
    }
    let literal_values = |src: &str| {
        let m = mask_non_code_aligned(src);
        braced_bodies(&m, "PopupState", false)
            .into_iter()
            .flat_map(|r| ticket_field_values(&m, r))
            .count()
    };
    for src in [
        "PopupState { id, ticket: other.ticket.take(), payload }",
        "PopupState { id, ticket, payload }",
        "PopupState { id, ticket: Some(t) }",
    ] {
        assert_eq!(literal_values(src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "PopupState { id, ticket: None, payload }",
        "struct PopupState { id: u8, ticket: Option<CloseTicket>, }",
        "Other { ticket: Arc::new(()) }",
        "PopupState::new(id)",
    ] {
        assert_eq!(literal_values(src), 0, "걸리면 안 된다: {src}");
    }
}

#[test]
fn list_edit_and_whole_take_detectors() {
    for src in [
        "self.popups.insert(popup, &scope, &l);",
        "self.popups .bind(id, None, &s);",
        "mgr.popups.remove(id)",
        "state.popups.refresh(w, core)",
        "self.popups.insert_plugin(id, key, scope, parent)",
        "self.popups.remove_plugin(id)",
        "self.popups.relocate(old, new)",
    ] {
        assert_eq!(hits(list_edit_calls, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "state.plugin_window_popups.insert(k, v);",
        "self.registered.remove(id)",
        "self.popups.raise(at);",
        "popups_insert(x)",
    ] {
        assert_eq!(hits(list_edit_calls, src), 0, "걸리면 안 된다: {src}");
    }

    for src in [
        "let l = std::mem::take(&mut self.popups);",
        "let m = std::mem::replace(&mut state.popups, PopupManager::new());",
        "mem::swap(&mut a.popups, &mut other);",
        "core::mem::replace(&mut self.popups[i], other);",
        "mem::replace(&mut *state.popups.instance_mut(id).unwrap(), other);",
        "mem::swap(&mut a, &mut *mgr.instance_mut(id).expect(\"x\"));",
        "mem::replace(state.popups.instance_mut(id).unwrap(), other);",
        "std::mem::take(self.instance_mut(id).expect(\"live\"))",
        "mem::swap(state.popups.instance_mut(a).unwrap(), state.popups.instance_mut(b).unwrap());",
        "mem::swap(&mut a.ticket, &mut b.ticket);",
    ] {
        assert_eq!(hits(whole_takes, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "let p = std::mem::take(&mut state.popups.instance_mut(iid).expect(\"i\").payload);",
        "std::mem::take(&mut self.lifetimes.borrow_mut().closed)",
        "std::mem::take(&mut self.plugin_window_popups)",
        "mem::replace(&mut slot, state.popups.instance_mut(id).unwrap().clone());",
        "mem::take(&mut state.popups.instance_mut(iid).unwrap().payload)",
        "// mem::take(&mut self.popups)",
    ] {
        assert_eq!(hits(whole_takes, src), 0, "걸리면 안 된다: {src}");
    }

    for src in [
        "state.popups = popups;",
        "self.popups = Default::default();",
    ] {
        assert_eq!(hits(whole_assignments, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "if state.popups == other {}",
        "state.popups.instance_mut(iid).unwrap().payload = other;",
        "self.popups[i].z_seq = next;",
        "let p = state.popups.instance_mut(iid).unwrap();",
        "*count += 1; x <= y; a != b;",
        "match a { _ => *self.popups.len() }",
        "self.plugin_window_popups = x;",
        "Self { popups: Default::default() }",
    ] {
        assert_eq!(hits(whole_assignments, src), 0, "걸리면 안 된다: {src}");
    }

    for src in ["let l = &mut self.popups;", "f(&mut self.popups)"] {
        assert_eq!(hits(whole_list_borrows, src), 1, "걸려야 한다: {src}");
    }
    for src in [
        "self.popups.iter_mut()",
        "let p = &mut self.popups[i];",
        "let n = &mut state.popups;",
        "&mut self.plugin_window_popups",
    ] {
        assert_eq!(hits(whole_list_borrows, src), 0, "걸리면 안 된다: {src}");
    }
}

#[test]
fn only_test_gated_items_leave_the_shipped_scan() {
    let src = "fn a() { mem::take(&mut self.popups); }\n\
               #[cfg(test)]\nmod tests { fn b() { state.popups = x; } }\n\
               #[cfg(all(test, feature = \"gui\"))]\nfn c() { state.popups = y; }\n\
               #[cfg(any(windows, target_os = \"macos\", test))]\nfn d() { state.popups = z; }\n\
               #[cfg(any(feature = \"gui\", test))]\nfn e() { let m = mem::replace(&mut state.popups, PopupManager::new()); }\n\
               #[cfg(not(test))]\nfn f() { state.popups = w; }\n";
    let shipped = shipped_code(src);
    let lines: BTreeSet<usize> = whole_sites(&shipped, false)
        .into_iter()
        .map(|at| line_of(&shipped, at))
        .collect();
    assert_eq!(
        lines,
        BTreeSet::from([1, 7, 9, 11]),
        "시험일 때만 참인 b·c만 빠지고 a·d·e·f는 남아야 한다"
    );
}

#[test]
fn field_and_visibility_detectors() {
    let src = "pub struct PopupState {\n    #[allow(dead_code)]\n    pub(crate) plugin_parent: Option<u64>,\n    ticket: Option<CloseTicket>,\n    pub parent: Option<u64>,\n    layout: Rc<LayoutOwner>,\n    map: HashMap<u8, Vec<u8>>,\n}\n";
    let fields = struct_fields(&mask_non_code_aligned(src), "PopupState").unwrap();
    assert_eq!(
        fields,
        ["plugin_parent", "ticket", "parent", "layout", "map"]
    );
    assert_eq!(
        ownership_fields(&fields),
        BTreeSet::from(["plugin_parent", "parent", "layout"])
    );

    let lists = "impl PopupLists {\n    fn insert(&mut self) {}\n    pub(super) fn bind(&mut self) {}\n    pub fn get(&self) {}\n    pub(crate) fn remove(&mut self) {}\n}\nimpl Index<usize> for PopupLists { fn index(&self) {} }\nimpl PopupManager { pub(super) fn insert(&mut self) {} }\n";
    assert_eq!(
        public_list_edits(&mask_non_code_aligned(lists)),
        ["bind", "remove"]
    );
}
