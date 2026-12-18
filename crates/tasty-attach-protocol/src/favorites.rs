//! Favorites belong to the machine that serves the workspace. Paths stay in its syntax.
use serde::{Deserialize, Serialize};

pub const CAPABILITY: &str = "ipc.stream.explorer-favorites";
pub const RESULT: &str = "explorer_favorites_result";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub path: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Change {
    List,
    Add(Favorite),
    Remove { path: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Request {
    ExplorerFavorites { change: Change },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Reply {
    ExplorerFavoritesResult {
        result: Result<Vec<Favorite>, String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_spelling_survives_the_wire() {
        let item = Favorite {
            path: r"C:\Users\홍길동".into(),
            label: "문서".into(),
        };
        for change in [
            Change::List,
            Change::Add(item.clone()),
            Change::Remove {
                path: item.path.clone(),
            },
        ] {
            let req = Request::ExplorerFavorites { change };
            assert_eq!(
                req,
                serde_json::from_slice(&serde_json::to_vec(&req).unwrap()).unwrap()
            );
        }
        let reply = Reply::ExplorerFavoritesResult {
            result: Ok(vec![item]),
        };
        assert_eq!(serde_json::to_value(&reply).unwrap()["event"], RESULT);
        assert_eq!(
            reply,
            serde_json::from_slice(&serde_json::to_vec(&reply).unwrap()).unwrap()
        );
    }
}
