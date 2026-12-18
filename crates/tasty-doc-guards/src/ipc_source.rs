//! IPC 가드에서 쓰는 소스 판독기와 대상 파일.

use crate::local_path::LocalPathExt as _;
use std::collections::BTreeSet;

use crate::match_arms::fn_body;
use crate::repo_root;
use crate::source_text::{mask_non_code, strip_comment_lines as strip_comments};

pub fn read(rel: &str) -> String {
    let p = repo_root().join_local(rel);
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n")
}

/// 첫 줄 시작의 #[cfg(test)] 앞까지만 읽는다. 모든 cfg 형태를 분석하는 것은 아니다.
pub fn shipped(src: &str) -> &str {
    src.split("\n#[cfg(test)]").next().unwrap_or(src)
}

pub const HEADLESS_PUMP: &str = "src/boot/headless_dispatch.rs";
/// 헤드리스에서 이름을 수집하는 함수들. pump_ipc도 다시 분기가 추가될 수 있어 포함하고 모든 함수의 존재를 확인한다.
pub const HEADLESS_DISPATCH_FNS: &[&str] = &[
    "fn explain_plugin_approval(",
    "fn pump_ipc(",
    "fn intercept_app_layer(",
    "fn intercept_debug_app_layer(",
];

pub fn method_literals(body: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = body;
    while let Some(at) = rest.find('"') {
        let after = &rest[at + 1..];
        let Some(end) = after.find('"') else { break };
        let lit = &after[..end];
        let dotted = lit.split('.').count() >= 2;
        // starts_with로 비교하는 prefix도 처리 목록에 포함해야 한다.
        let shaped = !lit.is_empty()
            && lit
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_');
        if dotted && shaped {
            out.insert(lit.to_string());
        }
        rest = &after[end + 1..];
    }
    out
}

/// 이름과 대조 토큰 모두 같은 함수 본문에서 찾도록 주석을 제거해 합친다.
pub fn headless_dispatch_code() -> String {
    let src = read(HEADLESS_PUMP);
    let mut out = String::new();
    for sig in HEADLESS_DISPATCH_FNS {
        let body = fn_body(&src, sig).unwrap_or_else(|| {
            panic!(
                "{HEADLESS_PUMP}에서 `{sig}` 본문을 읽지 못했다. 이름·이동 여부와 HEADLESS_DISPATCH_FNS를 확인한다."
            )
        });
        out.push_str(&strip_comments(&body));
        out.push('\n');
    }
    out
}

const DISPATCH_SOURCES: &[&str] = &[
    "src/app/dispatch/plugin_ipc.rs",
    "src/boot/headless_plugins.rs",
];

/// 처리 분기가 비교하는 메서드 이름 상수를 정의한 파일들이다.
const PROTOCOL_CONSTS: &[&str] = &[
    "crates/tasty-plugin-protocol/src/protocol.rs",
    "crates/tasty-plugin-protocol/src/popup_spec.rs",
];

pub fn protocol_consts() -> Vec<(String, String)> {
    PROTOCOL_CONSTS
        .iter()
        .flat_map(|f| string_consts(&read(f)))
        .collect()
}

fn string_consts(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in src.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("pub const ") else {
            continue;
        };
        let Some((name, tail)) = rest.split_once(':') else {
            continue;
        };
        let Some((_, value)) = tail.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim();
        let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
            continue;
        };
        out.push((name.trim().to_string(), inner.to_string()));
    }
    out
}

/// 코드에서 call.method ==를 찾고 원문의 리터럴·상수 값을 읽는다. 한 줄 비교만 지원한다.
pub fn intercepted(src: &str, consts: &[(String, String)]) -> BTreeSet<String> {
    let masked = mask_non_code(src);
    let mut out = BTreeSet::new();
    for (raw, code) in src.lines().zip(masked.lines()) {
        let Some(at) = code.find("call.method ==") else {
            continue;
        };
        let after_raw = &raw[at.min(raw.len())..];
        let Some(rhs) = after_raw.split_once("==").map(|(_, r)| r.trim()) else {
            continue;
        };
        if let Some(lit) = rhs.strip_prefix('"').and_then(|v| v.split('"').next()) {
            out.insert(lit.to_string());
            continue;
        }
        let ident: String = rhs
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
            .next()
            .unwrap_or("")
            .rsplit("::")
            .next()
            .unwrap_or("")
            .to_string();
        if let Some((_, v)) = consts.iter().find(|(n, _)| *n == ident) {
            out.insert(v.clone());
        }
    }
    out
}

pub fn dispatched_names() -> BTreeSet<String> {
    let consts = protocol_consts();
    let mut out = BTreeSet::new();
    for f in DISPATCH_SOURCES {
        out.extend(intercepted(&read(f), &consts));
    }
    out
}

/// 번들 플러그인이 사용하는 namespace를 예약하면 매니페스트가 거절된다. 겹치는 호스트 구현은 아래 중계 목록과 별도로 대조한다.
pub const CLAIMED_BY_A_BUNDLED_PLUGIN: &[(&str, &str)] = &[
    ("image", "공식 image 플러그인의 ipc_namespace"),
    ("markdown", "공식 markdown 플러그인의 ipc_namespace"),
];
