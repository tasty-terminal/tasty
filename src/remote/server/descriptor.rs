pub(super) fn descriptor_capabilities() -> Vec<&'static str> {
    // These describe the server protocol, including headless hosts, not its local renderer.
    // The notification sound one is GUI-only: only GUI dispatch turns terminal events into
    // notifications, so a headless server leaves those sounds to the mirror.
    let mut capabilities = vec![
        tasty_ipc::stream::RESIZE_ACK_CAPABILITY,
        tasty_ipc::stream::RESIZE_REDRAW_CAPABILITY,
        tasty_ipc::stream::MESH_EDIT_CAPABILITY,
        tasty_ipc::mesh_input::CAPABILITY,
        tasty_ipc::stream::INPUT_ACK_CAPABILITY,
        tasty_ipc::stream::INPUT_RECEIPT_CAPABILITY,
        tasty_ipc::stream::WORKSPACE_CLOSE_CAPABILITY,
        tasty_ipc::stream::SPLIT_PLACEMENT_CAPABILITY,
        tasty_ipc::stream::FILE_WORKSPACE_CAPABILITY,
        tasty_ipc::stream::INHERIT_CWD_CAPABILITY,
        tasty_ipc::explorer_op::CAPABILITY,
        tasty_ipc::favorites::CAPABILITY,
        tasty_ipc::agent_child::CAPABILITY,
        tasty_ipc::terminal_read::CAPABILITY,
        tasty_ipc::graph_hop::CAPABILITY,
        tasty_ipc::graph_hop::WORKFLOW_CAPABILITY,
        tasty_ipc::file_download::CAPABILITY,
        tasty_ipc::html_transfer::CAPABILITY,
        tasty_ipc::html_transfer::VIEWER_CAPABILITY,
        tasty_ipc::html_transfer::RESOURCE_CAPABILITY,
        tasty_ipc::html_http::CAPABILITY,
        tasty_ipc::html_http::HTTPS_CAPABILITY,
        tasty_ipc::html_http::RELOAD_CAPABILITY,
    ];
    if cfg!(feature = "gui") {
        capabilities.push(tasty_ipc::stream::NOTIFICATION_SOUND_CAPABILITY);
    }
    capabilities
}
