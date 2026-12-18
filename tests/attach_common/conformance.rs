//! Protocol assertions shared by host adapters. The caller supplies post-handshake frames,
//! with transport heartbeats removed and a bounded read deadline.
use serde_json::Value;
const TAG_CONTROL: u8 = 1;

pub fn workspace_opening_frame((tag, payload): (u8, Vec<u8>), workspace_id: u64) -> Option<Value> {
    assert_eq!(tag, TAG_CONTROL, "workspace data preceded the descriptor");
    let v: Value = serde_json::from_slice(&payload).expect("workspace opening JSON");
    match v["event"].as_str() {
        Some("attached_workspace") => {
            assert_eq!(v["workspace_id"], workspace_id);
            assert!(v["surfaces"].is_array());
            assert!(v["tree"].is_object());
            Some(v)
        }
        Some("attach_error") => None,
        other => panic!("unexpected first workspace event: {other:?}"),
    }
}

/// A holder-initiated split must acknowledge its operation before publishing the new tree.
pub fn split_frames(mut read: impl FnMut() -> (u8, Vec<u8>), op_id: u64, anchor: u64) -> u64 {
    let mut acked = false;
    loop {
        let (tag, payload) = read();
        if tag == 0 {
            continue;
        }
        assert_eq!(tag, TAG_CONTROL);
        let v: Value = serde_json::from_slice(&payload).expect("control JSON");
        match v["event"].as_str() {
            Some("structural_result") => {
                assert!(!acked, "duplicate result");
                assert_eq!(v["op_id"], op_id);
                assert_eq!(v["ok"], true, "split rejected: {v}");
                let expected = match v.get("created_surface_id") {
                    Some(id) => format!(
                        r#"{{"event":"structural_result","op_id":{op_id},"created_surface_id":{id},"ok":true}}"#
                    ),
                    None => format!(r#"{{"event":"structural_result","op_id":{op_id},"ok":true}}"#),
                };
                assert_eq!(payload, expected.as_bytes());
                acked = true;
            }
            Some("structural_delta") => {
                assert!(acked, "structural_delta before structural_result");
                let expected = format!(
                    r#"{{"event":"structural_delta","workspace_id":{},"tree":{},"surfaces":{}}}"#,
                    v["workspace_id"], v["tree"], v["surfaces"]
                );
                assert_eq!(payload, expected.as_bytes());
                let rows = v["surfaces"].as_array().unwrap();
                assert!(rows.iter().any(|row| row["remote_id"] == anchor));
                return rows
                    .iter()
                    .find_map(|row| row["remote_id"].as_u64().filter(|sid| *sid != anchor))
                    .expect("missing split surface");
            }
            Some("force_detached") => panic!("lost holder during split"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "structural_delta before structural_result")]
    fn reordered_split_is_rejected() {
        split_frames(
            || (TAG_CONTROL, br#"{"event":"structural_delta"}"#.to_vec()),
            7,
            1,
        );
    }
}
