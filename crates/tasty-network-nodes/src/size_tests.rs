use super::*;
use crate::wire::{LinkResult, MIN_MAX_RESPONSE_BYTES, NodeInfo, ROLE_HUB, ROLE_LEAF};

/// 길이가 정해진 값이 모두 가장 긴 노드 정보. 라벨은 직렬화한 크기가 32 KiB에 닿을 때까지 채운다.
fn widest_node() -> NodeInfo {
    let label = "l".repeat(64);
    // 라벨 하나는 따옴표 둘과 쉼표 하나를 더해 67바이트를 쓴다.
    let labels = vec![label; (32 * 1024 - 2) / 67];
    NodeInfo {
        device_id: "f".repeat(64),
        role: "master".into(),
        version: Some("999.999.999-prerelease.999+build.999".into()),
        labels: Some(labels),
        stop: None,
    }
}

fn leaf(id: &str, labels: usize) -> ConfigureResponse {
    ConfigureResponse {
        node: NodeInfo {
            device_id: id.into(),
            role: ROLE_LEAF.into(),
            version: Some("0.1.0".into()),
            labels: Some(vec!["l".repeat(64); labels]),
            stop: None,
        },
        too_large: false,
        links_unread: false,
        links: Vec::new(),
    }
}

fn link(machine: &str, response: ConfigureResponse) -> LinkReport {
    LinkReport {
        machine: machine.into(),
        result: LinkResult::of_answer(&response),
        to: Some(response.node.device_id.clone()),
        detail: None,
        response: Some(response),
    }
}

fn hub(links: Vec<LinkReport>) -> ConfigureResponse {
    ConfigureResponse {
        node: NodeInfo {
            device_id: "hub".into(),
            role: ROLE_HUB.into(),
            version: Some("0.1.0".into()),
            labels: Some(Vec::new()),
            stop: None,
        },
        too_large: false,
        links_unread: false,
        links,
    }
}

#[test]
fn the_part_that_cannot_be_left_out_fits_in_the_smallest_limit() {
    let node = widest_node();
    let labels = serde_json::to_vec(&node.labels).unwrap().len();
    assert!((32 * 1024 - 67..=32 * 1024).contains(&labels), "{labels}");
    let failed = ConfigureResponse {
        node,
        too_large: true,
        links_unread: false,
        links: Vec::new(),
    };
    let bytes = response_bytes(&failed);
    assert!(bytes <= MIN_MAX_RESPONSE_BYTES, "{bytes}");
    // 그 노드가 아래 응답을 하나도 싣지 못해도 실패 응답은 제한 안에 든다.
    let mut full = failed.clone();
    full.too_large = false;
    full.links = vec![link("big", leaf("big", 600))];
    let fitted = fit(full, MIN_MAX_RESPONSE_BYTES);
    assert!(fitted.too_large);
    assert!(response_bytes(&fitted) <= MIN_MAX_RESPONSE_BYTES);
}

#[test]
fn an_answer_within_the_limit_goes_up_unchanged() {
    let answer = hub(vec![link("a", leaf("a", 3)), link("b", leaf("b", 3))]);
    let bytes = response_bytes(&answer);
    assert_eq!(fit(answer.clone(), bytes), answer);
}

#[test]
fn an_answer_one_byte_over_becomes_a_failed_answer_within_the_limit() {
    let answer = hub(vec![link("a", leaf("a", 300)), link("b", leaf("b", 300))]);
    let limit = response_bytes(&answer) - 1;
    let fitted = fit(answer.clone(), limit);
    assert!(fitted.too_large);
    assert_eq!(fitted.node, answer.node);
    assert!(response_bytes(&fitted) <= limit);
    // 자기 머신 목록의 연결선은 둘 다 남고, 아래 응답은 드는 것만 남는다.
    assert_eq!(fitted.links.len(), 2);
    assert!(fitted.links[0].response.is_some());
    assert_eq!(fitted.links[1].response, None);
    assert_eq!(fitted.links[1].to.as_deref(), Some("b"));
}

#[test]
fn links_alone_over_the_limit_keep_as_many_links_as_fit() {
    let links: Vec<LinkReport> = (0..2_000)
        .map(|n| LinkReport {
            machine: format!("machine-{n:04}"),
            result: LinkResult::Unreachable,
            to: Some("f".repeat(64)),
            detail: Some("the peer closed the channel during the handshake".into()),
            response: None,
        })
        .collect();
    let fitted = fit(hub(links), MIN_MAX_RESPONSE_BYTES);
    assert!(fitted.too_large);
    assert!(response_bytes(&fitted) <= MIN_MAX_RESPONSE_BYTES);
    assert!(
        (1..2_000).contains(&fitted.links.len()),
        "{}",
        fitted.links.len()
    );
    assert_eq!(fitted.links[0].machine, "machine-0000");
}

#[test]
fn an_answer_from_below_that_does_not_fit_whole_keeps_its_node_and_what_fits() {
    // 허브 아래 허브: 아래 허브의 응답은 통째로 들지 않지만 그 노드 정보와 연결선 일부는 든다.
    let lower = ConfigureResponse {
        too_large: true,
        links_unread: false,
        ..hub((0..40)
            .map(|n| link(&format!("leaf-{n:02}"), leaf(&format!("id-{n:02}"), 30)))
            .collect())
    };
    let upper = hub(vec![link("lower", lower)]);
    let fitted = fit(upper, MIN_MAX_RESPONSE_BYTES);
    assert!(fitted.too_large);
    assert!(response_bytes(&fitted) <= MIN_MAX_RESPONSE_BYTES);
    let kept = fitted.links[0]
        .response
        .as_ref()
        .expect("the lower hub's node");
    // 아래에서 올라온 실패 표시는 그대로 올라간다.
    assert!(kept.too_large);
    assert_eq!(kept.links.len(), 40);
    let with_answer = kept
        .links
        .iter()
        .filter(|link| link.response.is_some())
        .count();
    assert!((1..40).contains(&with_answer), "{with_answer}");
}

#[test]
fn the_measured_size_is_the_serialized_answer_plus_the_envelope() {
    let answer = hub(vec![link("a", leaf("a", 1))]);
    let body = serde_json::to_vec(&answer).unwrap().len() as u64;
    assert_eq!(response_bytes(&answer), body + ENVELOPE_BYTES);
}
