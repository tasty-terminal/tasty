//! Server reply encoding. Preserve absent fields separately from explicit JSON nulls.
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ServerReply<'a> {
    AttachError {
        reason: &'a str,
        holder: Option<u32>,
    },
    MarkdownChanged {
        surface_id: u32,
    },
    MarkdownContentResult {
        request_id: u64,
        surface_id: u32,
        #[serde(flatten)]
        result: Outcome<Markdown>,
    },
    ListDirResult {
        request_id: u64,
        #[serde(flatten)]
        result: Outcome<Listing>,
    },
    GitQueryResult {
        request_id: u64,
        kind: &'a str,
        #[serde(flatten)]
        result: Outcome<Value>,
    },
    CaptureResult {
        upload_id: u64,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        image: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        image_reason: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(Serialize)]
pub struct Markdown {
    pub file: String,
    pub source: String,
    pub truncated: bool,
}

#[derive(Serialize)]
pub struct Listing {
    pub dir: String,
    pub entries: Vec<Value>,
    pub truncated: bool,
    pub volume: Option<u64>,
}

#[derive(Serialize)]
pub struct Outcome<T> {
    ok: bool,
    #[serde(flatten)]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

impl<T> From<Result<T, String>> for Outcome<T> {
    fn from(result: Result<T, String>) -> Self {
        match result {
            Ok(data) => Self {
                ok: true,
                data: Some(data),
                reason: None,
            },
            Err(reason) => Self {
                ok: false,
                data: None,
                reason: Some(reason),
            },
        }
    }
}

impl ServerReply<'_> {
    /// The deployed protocol serializes through a JSON map (sorted keys).
    pub fn into_value(self) -> Value {
        serde_json::to_value(self).expect("server reply fields are JSON objects")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply::AttachReply;
    #[test]
    fn stable_bytes_and_decode() {
        let cases = [
            (
                ServerReply::MarkdownChanged { surface_id: 4 },
                r#"{"event":"markdown_changed","surface_id":4}"#,
            ),
            (
                ServerReply::ListDirResult {
                    request_id: 5,
                    result: Ok(Listing {
                        dir: "/".into(),
                        entries: vec![],
                        truncated: false,
                        volume: None,
                    })
                    .into(),
                },
                r#"{"dir":"/","entries":[],"event":"list_dir_result","ok":true,"request_id":5,"truncated":false,"volume":null}"#,
            ),
            (
                ServerReply::MarkdownContentResult {
                    request_id: 6,
                    surface_id: 7,
                    result: Ok(Markdown {
                        file: "a".into(),
                        source: "abc".into(),
                        truncated: false,
                    })
                    .into(),
                },
                r#"{"event":"markdown_content_result","file":"a","ok":true,"request_id":6,"source":"abc","surface_id":7,"truncated":false}"#,
            ),
            (
                ServerReply::GitQueryResult {
                    request_id: 9,
                    kind: "diff",
                    result: Ok(serde_json::json!({"lines":[]})).into(),
                },
                r#"{"event":"git_query_result","kind":"diff","lines":[],"ok":true,"request_id":9}"#,
            ),
            (
                ServerReply::AttachError {
                    reason: "full",
                    holder: None,
                },
                r#"{"event":"attach_error","holder":null,"reason":"full"}"#,
            ),
            (
                ServerReply::CaptureResult {
                    upload_id: 2,
                    ok: true,
                    path: Some("p".into()),
                    image: Some(false),
                    image_reason: Some("missing".into()),
                    reason: None,
                },
                r#"{"event":"capture_result","image":false,"image_reason":"missing","ok":true,"path":"p","upload_id":2}"#,
            ),
        ];
        for (reply, expected) in cases {
            let encoded = reply.into_value();
            assert_eq!(encoded.to_string(), expected);
            serde_json::from_value::<AttachReply>(encoded).unwrap();
        }
    }
}
