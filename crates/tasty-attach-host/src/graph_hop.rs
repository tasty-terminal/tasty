//! Read-only graph traversal over the existing attach holder stream.
use serde::{Deserialize, Serialize};

pub const CAPABILITY: &str = "ipc.stream.graph-hop";
pub const VERSION: u32 = 1;
/// Workflow reads ride the same hello and peers as [`CAPABILITY`] but are only sent to a holder
/// that advertises this. [`VERSION`] stays the same, so an older holder keeps answering ordinary
/// graph requests while the mirror reports its workflow reads as [`Gap::Unsupported`].
pub const WORKFLOW_CAPABILITY: &str = "ipc.stream.graph-hop.workflow";
pub const WORKFLOW_VERSION: u32 = 1;
pub const MAX_HOPS: u8 = 8;
pub const MAX_QUERIES: usize = 64;
pub const MAX_NODES: usize = 2048;
pub const MAX_BYTES: usize = crate::stream::MAX_FRAME_LEN as usize / 2;

/// Surface numbers are local to a single running Tasty instance.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address {
    pub instance: String,
    pub surface: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Query {
    /// First downward request. The receiver checks the holder of this surface.
    Tree { surface: u32, full_tree: bool },
    /// First upward request. The receiver maps this child in the sending attach session only.
    ParentOfRemote { child: u32, full_tree: bool },
    /// Opaque continuation issued to the peer by this connection.
    Follow { route: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    Unsupported,
    Disconnected,
    Stale,
    Pending,
    Malformed,
    Refused,
    Limit,
    Timeout,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeKey {
    Surface(Address),
    External { instance: String, key: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    pub id: NodeKey,
    pub parent: Option<NodeKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    pub nickname: Option<String>,
    pub role: Option<String>,
    pub cwd: Option<String>,
    pub state: Option<String>,
    pub evidence: Option<String>,
    pub confidence: Option<String>,
    pub last_report_at: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frontier {
    pub upward: bool,
    pub at: Address,
    pub route: Option<String>,
    pub gap: Option<Gap>,
    pub profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Alias {
    pub mirror: Address,
    pub original: Address,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub nodes: Vec<Node>,
    pub frontiers: Vec<Frontier>,
    pub aliases: Vec<Alias>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceWorkflow {
    pub workspace: u32,
    pub tasks: serde_json::Value,
    pub runner: (bool, bool),
    /// Tasks the holder's budget gate deferred, with their reasons. An older holder leaves it out
    /// and an older mirror ignores it, so the workflow version stays the same.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub budget_waits: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum GraphHopMsg {
    GraphWorkflowRequest {
        request_id: u64,
        instance: String,
        workspace: u32,
    },
    GraphWorkflowResult {
        request_id: u64,
        instance: String,
        result: Result<WorkspaceWorkflow, Gap>,
    },
    GraphHopHello {
        instance: String,
        version: u32,
    },
    GraphHopRequest {
        request_id: u64,
        instance: String,
        depth: u8,
        query: Query,
    },
    GraphHopResult {
        request_id: u64,
        instance: String,
        result: Result<Piece, Gap>,
    },
}

impl GraphHopMsg {
    /// Both endpoints enforce the byte limit before parsing or writing a graph frame.
    pub fn decode(frame: &[u8]) -> Option<Self> {
        if frame.len() > MAX_BYTES {
            return None;
        }
        let msg: Self = serde_json::from_slice(frame).ok()?;
        if let Self::GraphHopResult {
            result: Ok(piece), ..
        } = &msg
            && piece.nodes.len() + piece.aliases.len() + piece.frontiers.len() > MAX_NODES
        {
            return None;
        }
        Some(msg)
    }
    pub fn encode(&self) -> Result<Vec<u8>, Gap> {
        if let Self::GraphHopResult {
            result: Ok(piece), ..
        } = self
            && piece.nodes.len() + piece.aliases.len() + piece.frontiers.len() > MAX_NODES
        {
            return Err(Gap::Limit);
        }
        struct Bounded(Vec<u8>);
        impl std::io::Write for Bounded {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if bytes.len() > MAX_BYTES - self.0.len() {
                    return Err(std::io::Error::other("graph frame limit"));
                }
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Bounded(Vec::new());
        serde_json::to_writer(&mut out, self).map_err(|_| Gap::Limit)?;
        Ok(out.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_queries_round_trip_and_reject_oversized_frames() {
        let msg = GraphHopMsg::GraphHopRequest {
            request_id: 3,
            instance: "host-b".into(),
            depth: 1,
            query: Query::ParentOfRemote {
                child: 7,
                full_tree: false,
            },
        };
        assert_eq!(GraphHopMsg::decode(&msg.encode().unwrap()), Some(msg));
        assert!(GraphHopMsg::decode(&vec![b' '; MAX_BYTES + 1]).is_none());
    }

    /// A holder without the budget wait field still decodes, and a result without waits has the
    /// same wire shape as before.
    #[test]
    fn a_workflow_result_decodes_without_budget_waits() {
        let old = br#"{"event":"graph_workflow_result","request_id":4,"instance":"host-b","result":{"Ok":{"workspace":2,"tasks":[],"runner":[true,false]}}}"#;
        let msg = GraphHopMsg::decode(old).expect("old holder result");
        let GraphHopMsg::GraphWorkflowResult {
            result: Ok(data), ..
        } = &msg
        else {
            panic!("workflow result");
        };
        assert!(data.budget_waits.is_null());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&msg.encode().unwrap()).unwrap(),
            serde_json::from_slice::<serde_json::Value>(old).unwrap()
        );
    }

    /// Workflow reads use the workflow event names. A frame with the old dag names is not a
    /// graph-hop message, so the receiver drops it like any unknown frame.
    #[test]
    fn workflow_reads_use_the_workflow_names_and_old_dag_frames_do_not_decode() {
        let msg = GraphHopMsg::GraphWorkflowRequest {
            request_id: 4,
            instance: "host-b".into(),
            workspace: 2,
        };
        let bytes = msg.encode().unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(wire["event"], "graph_workflow_request");
        assert_eq!(GraphHopMsg::decode(&bytes), Some(msg));
        let result = GraphHopMsg::GraphWorkflowResult {
            request_id: 4,
            instance: "host-b".into(),
            result: Err(Gap::Gone),
        };
        let wire: serde_json::Value = serde_json::from_slice(&result.encode().unwrap()).unwrap();
        assert_eq!(wire["event"], "graph_workflow_result");
        for old in [
            br#"{"event":"graph_dag_request","request_id":4,"instance":"host-b","workspace":2}"#
                .as_slice(),
            br#"{"event":"graph_dag_result","request_id":4,"instance":"host-b","result":{"Err":"gone"}}"#
                .as_slice(),
        ] {
            assert!(GraphHopMsg::decode(old).is_none());
        }
        assert_ne!(WORKFLOW_CAPABILITY, CAPABILITY);
    }
}
