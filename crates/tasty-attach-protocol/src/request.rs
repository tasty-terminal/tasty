//! Control requests for directory listings, Git queries and Markdown content.
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AttachRequest {
    ListDirRequest {
        request_id: u64,
        dir: String,
    },
    GitQueryRequest {
        request_id: u64,
        surface_id: u32,
        kind: String,
        worktree_path: Option<String>,
        diff_path: Option<String>,
    },
    MarkdownContentRequest {
        request_id: u64,
        surface_id: u32,
    },
}

impl AttachRequest {
    /// 기존 json! 경로의 키 순서와 선택 경로의 명시적인 null을 유지한다.
    pub fn into_control(self) -> serde_json::Result<serde_json::Value> {
        serde_json::to_value(self)
    }
}

#[cfg(test)]
mod tests {
    use super::AttachRequest::*;

    #[test]
    fn request_control_bytes_keep_names_null_paths_and_sequence_numbers() {
        for (request, bytes) in [
            (
                ListDirRequest {
                    request_id: 42,
                    dir: "/tmp".into(),
                },
                r#"{"dir":"/tmp","event":"list_dir_request","request_id":42}"#,
            ),
            (
                GitQueryRequest {
                    request_id: 43,
                    surface_id: 7,
                    kind: "snapshot".into(),
                    worktree_path: None,
                    diff_path: None,
                },
                r#"{"diff_path":null,"event":"git_query_request","kind":"snapshot","request_id":43,"surface_id":7,"worktree_path":null}"#,
            ),
            (
                MarkdownContentRequest {
                    request_id: 44,
                    surface_id: 7,
                },
                r#"{"event":"markdown_content_request","request_id":44,"surface_id":7}"#,
            ),
        ] {
            assert_eq!(
                serde_json::from_str::<super::AttachRequest>(bytes).unwrap(),
                request
            );
            assert_eq!(
                serde_json::to_vec(&request.into_control().unwrap()).unwrap(),
                bytes.as_bytes()
            );
        }
    }
}
