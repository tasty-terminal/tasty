//! Server Control replies. The host owns filesystem, clock and UI conversion.
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AttachReply {
    CaptureResult(CaptureResultWire),
    GitQueryResult(GitQueryResultWire),
    ListDirResult(ListDirResultWire),
    MarkdownContentResult(MarkdownContentResultWire),
    MarkdownChanged { surface_id: u32 },
    AttachError { reason: String, holder: Option<u32> },
}

/// 옛 서버는 `image`·`image_reason` 을 싣지 않는다. 그 응답의 `ok` 는 경로만 쓴 성공이다.
#[derive(Debug, Deserialize)]
pub struct CaptureResultWire {
    #[serde(default)]
    pub upload_id: Option<u64>,
    pub ok: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub image: Option<bool>,
    #[serde(default)]
    pub image_reason: Option<String>,
}

/// kind별 데이터는 flatten으로 받고 호스트가 해석하지 않은 채 git-viewer로 전달한다.
#[derive(Debug, Deserialize)]
pub struct GitQueryResultWire {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub truncated_status: bool,
    #[serde(default)]
    pub truncated_log: bool,
    #[serde(default)]
    pub truncated_diff: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct MarkdownContentResultWire {
    pub request_id: u64,
    pub surface_id: u32,
    pub ok: bool,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

/// modified_unix는 epoch 초이며 DirEntryInfo의 SystemTime으로 변환한다.
#[derive(Debug, Deserialize)]
pub struct ListDirEntryWire {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    #[serde(default)]
    pub modified_unix: Option<u64>,
    #[serde(default)]
    pub ext: String,
    /// OS 숨김 표시. 이 필드를 싣지 않는 옛 server 의 응답은 거짓으로 읽어 점 규칙만 쓴다.
    #[serde(default)]
    pub os_hidden: bool,
    /// 링크 상태(`"valid"`·`"broken"`). 옛 server 는 싣지 않고, 모르는 값과 함께 링크 아님으로 읽는다.
    #[serde(default)]
    pub link: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListDirResultWire {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub entries: Option<Vec<ListDirEntryWire>>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub volume: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_tags_and_legacy_fields_are_checked_together() {
        let parse = serde_json::from_str::<AttachReply>;
        let AttachReply::CaptureResult(c) =
            parse(r#"{"event":"capture_result","ok":true}"#).unwrap()
        else {
            panic!()
        };
        assert!(c.image.is_none() && c.upload_id.is_none());
        let AttachReply::AttachError { reason, holder } =
            parse(r#"{"event":"attach_error","reason":"occupied","holder":7}"#).unwrap()
        else {
            panic!()
        };
        assert_eq!((reason.as_str(), holder), ("occupied", Some(7)));
        assert!(parse(r#"{"event":"markdown_changed","surface_id":4294967296}"#).is_err());
        assert!(parse(r#"{"event":"unknown","ok":true}"#).is_err());
        let AttachReply::GitQueryResult(g) = parse(
            r#"{"event":"git_query_result","request_id":9,"ok":true,"extension":{"a":[1,null]}}"#,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(g.rest["extension"]["a"], serde_json::json!([1, null]));
    }
}
