//! Attach discovery RPCs. Older peers may omit optional metadata, but IDs must fit u32.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceRow {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub pane_count: usize,
    #[serde(default)]
    pub busy_count: usize,
    #[serde(default)]
    pub remote_row: Value,
    #[serde(default)]
    pub remote_state: Value,
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub category: u32,
    pub category_name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceCreated {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub index: usize,
    pub surface_id: Option<u32>,
    #[serde(default)]
    pub category: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SurfaceLock {
    pub surface_id: u32,
    pub holder: u32,
    pub granted_seq: u64,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceLock {
    pub workspace_id: u32,
    pub holder: Option<u32>,
    #[serde(default)]
    pub granted_seq: u64,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct AttachList {
    #[serde(default)]
    pub attached: Vec<SurfaceLock>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceLock>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct SystemInfo {
    pub version: String,
    pub scope: String,
    pub layout_slot: Option<u32>,
    pub workspace_count: usize,
    pub workspace_ids: Vec<u32>,
    pub active_workspace: usize,
    pub active_workspace_id: Option<u32>,
}
#[derive(Debug, Deserialize)]
pub struct Capability<'a> {
    #[serde(borrow)]
    pub name: std::borrow::Cow<'a, str>,
    pub version: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn golden<T: serde::de::DeserializeOwned + Serialize>(bytes: &str) {
        let decoded: T = serde_json::from_str(bytes).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap().to_string(), bytes);
    }
    #[test]
    fn rpc_keys_nulls_and_defaults() {
        golden::<Vec<WorkspaceRow>>(
            r#"[{"active":true,"busy_count":0,"category":1,"category_name":null,"description":"","id":2,"mirror":false,"name":"shell","pane_count":1,"remote_row":null,"remote_state":null,"subtitle":""}]"#,
        );
        golden::<AttachList>(
            r#"{"attached":[{"granted_seq":2,"holder":3,"surface_id":4}],"workspaces":[{"granted_seq":1,"holder":3,"workspace_id":2}]}"#,
        );
        golden::<WorkspaceCreated>(
            r#"{"category":1,"description":"","id":2,"index":0,"name":"shell","subtitle":"","surface_id":4}"#,
        );
        golden::<SystemInfo>(
            r#"{"active_workspace":0,"active_workspace_id":null,"layout_slot":null,"scope":"engine","version":"0.16.2","workspace_count":0,"workspace_ids":[]}"#,
        );
        let legacy: WorkspaceRow = serde_json::from_str(r#"{"id":1}"#).unwrap();
        assert!(!legacy.mirror && legacy.category_name.is_none());
    }
    #[test]
    fn oversized_ids_never_alias_another_workspace() {
        for raw in [r#"{"id":4294967297}"#, r#"{"id":-1}"#, r#"{}"#] {
            assert!(serde_json::from_str::<WorkspaceCreated>(raw).is_err());
            assert!(serde_json::from_str::<WorkspaceRow>(raw).is_err());
        }
        assert!(
            serde_json::from_str::<WorkspaceLock>(r#"{"workspace_id":1,"holder":4294967297}"#)
                .is_err()
        );
    }
}
