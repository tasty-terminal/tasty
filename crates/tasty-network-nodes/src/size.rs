//! 구성 응답의 크기 제한. 올릴 응답이 제한을 넘으면 제한 안에 드는 만큼만 실은 실패 응답을 만든다.

use crate::wire::{ConfigureResponse, LinkReport};

/// 응답을 넘기는 봉투(요청 채널이 응답 본문 둘레에 붙이는 것)의 크기로 잡는 값.
pub const ENVELOPE_BYTES: u64 = 256;

fn json_len(value: &impl serde::Serialize) -> u64 {
    // 직렬화하지 못하는 값은 실을 수 없는 크기로 친다.
    serde_json::to_vec(value).map_or(u64::MAX, |bytes| bytes.len() as u64)
}

/// 봉투를 포함한 응답 전체의 크기.
pub fn response_bytes(response: &ConfigureResponse) -> u64 {
    json_len(response).saturating_add(ENVELOPE_BYTES)
}

/// 올릴 응답을 크기 제한에 맞춘다. 제한 안에 들면 그대로 돌려준다. 넘으면 실패 표시와 자기 노드 정보를
/// 먼저 싣고, 자기 머신 목록의 연결선, 아래에서 올라온 응답의 차례로 제한 안에 드는 만큼 싣는다.
pub fn fit(response: ConfigureResponse, max_bytes: u64) -> ConfigureResponse {
    if response_bytes(&response) <= max_bytes {
        return response;
    }
    let mut failed = ConfigureResponse {
        node: response.node,
        too_large: true,
        links_unread: response.links_unread,
        links: Vec::new(),
    };
    // 빈 목록은 직렬화에서 빠지므로 `,"links":[]`의 자리를 따로 잡는다.
    let mut used = response_bytes(&failed).saturating_add(11);
    failed.links = pack(response.links, max_bytes.saturating_sub(used), &mut used);
    failed
}

/// 연결선을 `budget` 안에 드는 만큼 고른다. 먼저 아래 응답을 뗀 연결선을 싣고, 남는 자리에 아래 응답을
/// 붙인다. 통째로 들지 않는 아래 응답은 그 응답의 노드 정보와 연결선을 같은 차례로 드는 만큼 싣는다.
fn pack(links: Vec<LinkReport>, budget: u64, used: &mut u64) -> Vec<LinkReport> {
    let mut left = budget;
    let mut kept: Vec<LinkReport> = Vec::new();
    let mut answers = Vec::new();
    for mut link in links {
        let answer = link.response.take();
        // 목록에서 항목 사이의 쉼표 하나를 더한다.
        let cost = json_len(&link).saturating_add(1);
        if cost > left {
            continue;
        }
        left -= cost;
        kept.push(link);
        answers.push(answer);
    }
    for (link, answer) in kept.iter_mut().zip(answers) {
        let Some(answer) = answer else { continue };
        // `,"response":`의 자리.
        let key = 12;
        let whole = json_len(&answer).saturating_add(key);
        if whole <= left {
            left -= whole;
            link.response = Some(answer);
            continue;
        }
        let mut part = ConfigureResponse {
            node: answer.node,
            too_large: answer.too_large,
            links_unread: answer.links_unread,
            links: Vec::new(),
        };
        let base = json_len(&part).saturating_add(key + 11);
        if base > left {
            continue;
        }
        left -= base;
        let mut spent = 0;
        part.links = pack(answer.links, left, &mut spent);
        left = left.saturating_sub(spent);
        link.response = Some(part);
    }
    *used = used.saturating_add(budget - left);
    kept
}

#[cfg(test)]
#[path = "size_tests.rs"]
mod tests;
