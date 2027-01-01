mod model;
mod view;
use super::*;
fn node(id: &str, depth: u32) -> NetworkNode {
    NetworkNode {
        id: Some(id.into()),
        depth: Some(depth),
        parent: (depth != 0).then(|| "root".into()),
        role: Some(if depth == 0 {
            NetworkRole::Master
        } else {
            NetworkRole::Leaf
        }),
        ..Default::default()
    }
}
