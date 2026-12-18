#[test]
fn the_descriptor_capability_list_decides_whether_to_wait() {
    use crate::transport::descriptor_has_capability;
    let name = tasty_ipc::stream::RESIZE_ACK_CAPABILITY;
    let key = tasty_ipc::stream::DESCRIPTOR_CAPABILITIES;
    let current = serde_json::json!({ "event": "attached_workspace", (key): [name] });
    let older = serde_json::json!({ "event": "attached_workspace" });
    assert!(descriptor_has_capability(&current, name));
    assert!(!descriptor_has_capability(&older, name));
    assert!(!descriptor_has_capability(
        &serde_json::json!({ (key): ["ipc.other"] }),
        name
    ));
}
