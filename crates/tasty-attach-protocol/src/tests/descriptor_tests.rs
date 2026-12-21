//! descriptor의 wire 형식 시험. 기대값의 키는 글자로 적어 struct와 상수의 이름 변경을 함께 잡는다.

use super::AttachedWorkspaceDescriptor;
use crate::{
    DESCRIPTOR_CAPABILITIES, DESCRIPTOR_PATH_SYNTAX, DESCRIPTOR_PTY_INPUT, PATH_SYNTAX_WINDOWS,
    PTY_INPUT_VT,
};
use serde_json::json;

fn sample() -> AttachedWorkspaceDescriptor {
    AttachedWorkspaceDescriptor {
        workspace_id: 7,
        name: "work".to_string(),
        tree: json!({"kind": "leaf", "pane": 1}),
        surfaces: vec![json!({"remote_id": 3, "role": "terminal", "cols": 80, "rows": 24})],
        stream_capabilities: vec!["ipc.stream.resize-ack".to_string()],
        pty_input: "win32-console".to_string(),
        path_syntax: Some("windows".to_string()),
    }
}

#[test]
fn a_descriptor_serializes_to_the_wire_keys() {
    let value = serde_json::to_value(sample()).expect("descriptor serializes");
    assert_eq!(
        value,
        json!({
            "event": "attached_workspace",
            "workspace_id": 7,
            "name": "work",
            "tree": {"kind": "leaf", "pane": 1},
            "surfaces": [{"remote_id": 3, "role": "terminal", "cols": 80, "rows": 24}],
            "stream_capabilities": ["ipc.stream.resize-ack"],
            "pty_input": "win32-console",
            "path_syntax": "windows",
        })
    );
    assert_eq!(value[DESCRIPTOR_PATH_SYNTAX], json!(PATH_SYNTAX_WINDOWS));
    assert_eq!(
        value[DESCRIPTOR_CAPABILITIES],
        json!(["ipc.stream.resize-ack"])
    );
    assert_eq!(value[DESCRIPTOR_PTY_INPUT], json!("win32-console"));
    assert!(crate::descriptor_wants_win32_console_input(&value));
}

#[test]
fn a_descriptor_reads_back_what_it_writes() {
    let text = serde_json::to_string(&sample()).expect("descriptor serializes");
    let back: AttachedWorkspaceDescriptor = serde_json::from_str(&text).expect("descriptor parses");
    assert_eq!(back, sample());
}

#[test]
fn an_older_server_descriptor_reads_with_no_capabilities_and_vt_input() {
    let older = json!({
        "event": "attached_workspace",
        "workspace_id": 7,
        "name": "work",
        "tree": null,
        "surfaces": [],
    });
    let read: AttachedWorkspaceDescriptor =
        serde_json::from_value(older.clone()).expect("older descriptor parses");
    assert!(read.stream_capabilities.is_empty());
    assert_eq!(read.pty_input, PTY_INPUT_VT);
    assert_eq!(read.path_syntax, None);
    assert!(!crate::descriptor_wants_win32_console_input(&older));
}

#[test]
fn another_event_is_not_a_workspace_descriptor() {
    let mut other = serde_json::to_value(sample()).expect("descriptor serializes");
    other["event"] = json!("attach_error");
    assert!(serde_json::from_value::<AttachedWorkspaceDescriptor>(other.clone()).is_err());
    other
        .as_object_mut()
        .expect("descriptor is an object")
        .remove("event");
    assert!(serde_json::from_value::<AttachedWorkspaceDescriptor>(other).is_err());
}

#[test]
fn every_public_read_of_a_descriptor_checks_the_event() {
    let mut missing = serde_json::to_value(sample()).expect("descriptor serializes");
    missing
        .as_object_mut()
        .expect("descriptor is an object")
        .remove("event");
    let mut other = serde_json::to_value(sample()).expect("descriptor serializes");
    other["event"] = json!("attached");
    for value in [missing, other] {
        let text = value.to_string();
        assert!(
            serde_json::from_str::<AttachedWorkspaceDescriptor>(&text).is_err(),
            "from_str {text}"
        );
        assert!(
            serde_json::from_slice::<AttachedWorkspaceDescriptor>(text.as_bytes()).is_err(),
            "from_slice {text}"
        );
        assert!(
            serde_json::from_reader::<_, AttachedWorkspaceDescriptor>(text.as_bytes()).is_err(),
            "from_reader {text}"
        );
        assert!(
            serde_json::from_value::<AttachedWorkspaceDescriptor>(value.clone()).is_err(),
            "from_value {text}"
        );
        assert!(
            <AttachedWorkspaceDescriptor as serde::Deserialize>::deserialize(value).is_err(),
            "trait {text}"
        );
    }
}

#[test]
fn a_descriptor_missing_a_key_every_server_sends_is_rejected() {
    for key in ["event", "workspace_id", "name", "tree", "surfaces"] {
        let mut value = serde_json::to_value(sample()).expect("descriptor serializes");
        value
            .as_object_mut()
            .expect("descriptor is an object")
            .remove(key);
        assert!(
            serde_json::from_value::<AttachedWorkspaceDescriptor>(value).is_err(),
            "{key}"
        );
    }
}

#[test]
fn a_descriptor_without_a_path_syntax_writes_no_key_and_reads_back_none() {
    let mut descriptor = sample();
    descriptor.path_syntax = None;
    let value = serde_json::to_value(&descriptor).expect("descriptor serializes");
    assert!(value.get(DESCRIPTOR_PATH_SYNTAX).is_none(), "{value}");
    let back: AttachedWorkspaceDescriptor =
        serde_json::from_value(value).expect("descriptor parses");
    assert_eq!(back, descriptor);
}

#[test]
fn an_unknown_path_syntax_value_still_reads_the_descriptor() {
    let mut value = serde_json::to_value(sample()).expect("descriptor serializes");
    value[DESCRIPTOR_PATH_SYNTAX] = json!("vms");
    let read: AttachedWorkspaceDescriptor =
        serde_json::from_value(value).expect("descriptor parses");
    assert_eq!(read.path_syntax.as_deref(), Some("vms"));
}

/// serialize_struct가 받은 필드 수만 알려 주는 Serializer. 다른 형식은 쓰지 않는다.
mod struct_len_probe {
    use serde::ser::{self, Impossible, Serialize};
    use std::fmt;

    #[derive(Debug)]
    pub(super) enum Probe {
        Len(usize),
        Other(String),
    }
    impl fmt::Display for Probe {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Len(len) => write!(f, "struct of {len} fields"),
                Self::Other(what) => write!(f, "not a struct: {what}"),
            }
        }
    }
    impl std::error::Error for Probe {}
    impl ser::Error for Probe {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Self::Other(msg.to_string())
        }
    }

    struct LenProbe;

    macro_rules! not_a_struct {
        ($($name:ident($($arg:ty),*);)*) => {$(
            fn $name(self, $(_: $arg),*) -> Result<(), Probe> {
                Err(Probe::Other(stringify!($name).into()))
            }
        )*};
    }

    impl ser::Serializer for LenProbe {
        type Ok = ();
        type Error = Probe;
        type SerializeSeq = Impossible<(), Probe>;
        type SerializeTuple = Impossible<(), Probe>;
        type SerializeTupleStruct = Impossible<(), Probe>;
        type SerializeTupleVariant = Impossible<(), Probe>;
        type SerializeMap = Impossible<(), Probe>;
        type SerializeStruct = Impossible<(), Probe>;
        type SerializeStructVariant = Impossible<(), Probe>;

        not_a_struct! {
            serialize_bool(bool); serialize_i8(i8); serialize_i16(i16); serialize_i32(i32);
            serialize_i64(i64); serialize_u8(u8); serialize_u16(u16); serialize_u32(u32);
            serialize_u64(u64); serialize_f32(f32); serialize_f64(f64); serialize_char(char);
            serialize_str(&str); serialize_bytes(&[u8]); serialize_none(); serialize_unit();
            serialize_unit_struct(&'static str);
            serialize_unit_variant(&'static str, u32, &'static str);
        }

        fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), Probe> {
            Err(Probe::Other("some".into()))
        }
        fn serialize_newtype_struct<T: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: &T,
        ) -> Result<(), Probe> {
            Err(Probe::Other("newtype_struct".into()))
        }
        fn serialize_newtype_variant<T: ?Sized + Serialize>(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: &T,
        ) -> Result<(), Probe> {
            Err(Probe::Other("newtype_variant".into()))
        }
        fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Probe> {
            Err(Probe::Other("seq".into()))
        }
        fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Probe> {
            Err(Probe::Other("tuple".into()))
        }
        fn serialize_tuple_struct(
            self,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeTupleStruct, Probe> {
            Err(Probe::Other("tuple_struct".into()))
        }
        fn serialize_tuple_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeTupleVariant, Probe> {
            Err(Probe::Other("tuple_variant".into()))
        }
        fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Probe> {
            Err(Probe::Other("map".into()))
        }
        fn serialize_struct(
            self,
            _: &'static str,
            len: usize,
        ) -> Result<Self::SerializeStruct, Probe> {
            Err(Probe::Len(len))
        }
        fn serialize_struct_variant(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: usize,
        ) -> Result<Self::SerializeStructVariant, Probe> {
            Err(Probe::Other("struct_variant".into()))
        }
    }

    /// `value`가 serialize_struct에 알린 필드 수.
    pub(super) fn struct_len<T: Serialize>(value: &T) -> usize {
        match value.serialize(LenProbe) {
            Err(Probe::Len(len)) => len,
            other => panic!("serialize_struct를 부르지 않았다: {other:?}"),
        }
    }
}

/// 길이 힌트를 쓰는 형식(예: 길이를 먼저 적는 이진 형식)이 깨지지 않게 알린 필드 수가 실제로 쓰는 수와 같다.
#[test]
fn the_struct_length_counts_only_the_fields_that_are_written() {
    let with = sample();
    let written = serde_json::to_value(&with).expect("descriptor serializes");
    assert_eq!(struct_len_probe::struct_len(&with), 8);
    assert_eq!(written.as_object().expect("object").len(), 8);

    let mut without = sample();
    without.path_syntax = None;
    let written = serde_json::to_value(&without).expect("descriptor serializes");
    assert_eq!(struct_len_probe::struct_len(&without), 7);
    assert_eq!(written.as_object().expect("object").len(), 7);
}

#[test]
fn unknown_role_round_trips_its_remote_id_and_extension_fields() {
    let mut value = serde_json::to_value(sample()).unwrap();
    value["surfaces"][0] =
        json!({"remote_id":4294967294_u32,"role":"future-widget","extra":[1,null]});
    let decoded: AttachedWorkspaceDescriptor = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
}
