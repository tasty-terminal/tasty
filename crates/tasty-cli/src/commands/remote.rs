//! 원격 SSH attach 명령. 터널·스트림·재연결은 local::attach에서 처리한다.
//! 로컬 검증용 attach는 debug 빌드의 debug attach 명령으로 분리한다.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum RemoteCommands {
    /// List or revoke SSH peers approved for this app session
    ///
    /// Output: JSON object; the list is in `profiles`.
    OfferTrust {
        /// Remove one saved profile from the session allowlist
        #[arg(long)]
        remove: Option<String>,
    },
    /// Ask an attached peer to list or offer its own resources
    ///
    /// Output: JSON object; a request returns only its number in `run`, and
    /// `--cancel` returns the cancelled number in `cancelled`. Read the peer's
    /// answer with `tasty file-handler result --run <run>`; for a list request
    /// that succeeded, that result has `workspaces` and `terminals` at its top
    /// level.
    RequestOffer {
        /// Holder ID in attach.list
        #[arg(long)]
        client: u32,
        /// Request a workspace by ID
        #[arg(long,conflicts_with_all=["surface","cancel"])]
        workspace: Option<u32>,
        /// Request a terminal by ID
        #[arg(long, conflicts_with = "cancel")]
        surface: Option<u32>,
        /// Cancel an outstanding request by run ID
        #[arg(long)]
        cancel: Option<u64>,
    },
    /// Clear an individual soft marker while preserving its child relationship.
    ///
    /// Output: JSON object; the result is in `released` and the surface ID in
    /// `surface_id`.
    ReleaseMarker {
        /// Local surface ID
        #[arg(long)]
        surface: u32,
        /// Current grant sequence from attach.list
        #[arg(long)]
        granted_seq: u64,
    },
    /// Share local layout editing for one active workspace grant. Terminal input stays exclusive.
    ///
    /// Output: JSON object; the workspace ID is in `workspace_id` and the grant
    /// number in `granted_seq`.
    Control {
        /// Local workspace ID
        #[arg(long)]
        workspace: u32,
        /// Current grant sequence from attach.list
        #[arg(long)]
        granted_seq: u64,
        /// Allow both peers to edit the layout when true
        #[arg(long, required=true, action=clap::ArgAction::Set)]
        shared: bool,
    },
    /// Mark a local workspace as occupied without changing focus or blocking local input.
    ///
    /// Output: JSON object; the workspace ID is in `workspace_id` and the grant
    /// number in `granted_seq`.
    Occupy {
        /// Local workspace ID
        #[arg(long)]
        workspace: u32,
    },
    /// Clear a workspace's soft occupancy marker. This keeps stream attachments intact.
    ///
    /// Output: JSON object; the result is in `released` and the workspace ID in
    /// `workspace_id`.
    Release {
        /// Local workspace ID
        #[arg(long)]
        workspace: u32,
    },
    /// Attach to a remote surface or workspace using a saved profile.
    ///
    /// Use --profile <NAME> to select a saved tasty-attach profile. The profile supplies connection and port discovery settings.
    ///
    /// Output: text, the raw terminal stream or screen contents of the target.
    /// With `--into-gui` and no `--reverse`, JSON object instead; the remote
    /// workspace ID is in `remote_workspace`, and attaching to an existing
    /// workspace prints the final result as a second JSON object. With
    /// `--into-gui --reverse`, the first JSON object has `offering` and the
    /// request number in `run`, with no `remote_workspace`, and the final
    /// result follows as a second JSON object.
    #[command(group(clap::ArgGroup::new("offer_target").args(["surface","workspace"])))]
    Attach {
        /// Target surface id (given explicitly, never inferred from focus).
        /// Mutually exclusive with `--workspace`.
        surface: Option<u32>,
        /// Target workspace id; mirrors every terminal in it as a tree.
        /// Mutually exclusive with the `surface` positional. Non-terminal
        /// surfaces are shown as placeholders.
        #[arg(long)]
        workspace: Option<u32>,
        /// Mirror-dump mode: collect output for N ms after attaching, print the
        /// mirrored screen to stdout, then exit (automated verification without
        /// a GUI). In workspace mode each surface is printed as its own section.
        #[arg(long)]
        dump_after: Option<u64>,
        /// Input to send once right after attaching (escapes decoded: \n \r \t
        /// \xNN). For non-interactive verification.
        #[arg(long)]
        send: Option<String>,
        /// Remote surface id that receives the `--send` input in workspace mode.
        #[arg(long)]
        send_to: Option<u32>,
        /// Raw bridge mode: stdin/stdout passthrough (detach with Ctrl+\).
        #[arg(long)]
        raw: bool,
        /// Saved tasty-attach profile name.
        #[arg(long)]
        #[cfg_attr(debug_assertions, arg(required_unless_present = "target_port"))]
        #[cfg_attr(not(debug_assertions), arg(required = true))]
        profile: Option<String>,
        /// Disable automatic reconnection (by default the session reconnects
        /// with backoff when the connection drops).
        #[arg(long)]
        no_reconnect: bool,
        /// Ask the local GUI to become the client and rebuild the remote
        /// workspace as a mirror, without moving focus. The GUI connects with the
        /// profile and waits for the result. Use --workspace, --new-workspace, or a terminal ID with --reverse.
        #[arg(long)]
        into_gui: bool,
        /// Offer one local workspace or terminal to a saved peer.
        #[arg(long,requires_all=["into_gui","offer_target","profile"],conflicts_with_all=["new_workspace","raw","send","send_to","dump_after"])]
        reverse: bool,
        /// Loopback port of the remote tasty server for `--into-gui` (the port
        /// the GUI connects to).
        #[cfg_attr(debug_assertions, arg(long, requires = "into_gui", conflicts_with_all = ["profile", "new_workspace"]))]
        #[cfg_attr(not(debug_assertions), arg(skip))]
        target_port: Option<u16>,
        /// Connection record file of the remote tasty server for
        /// `--target-port`. If omitted, the record is looked up in the current
        /// user's known Tasty home directories
        #[cfg_attr(debug_assertions, arg(long, requires_all = ["target_port", "into_gui"]))]
        #[cfg_attr(not(debug_assertions), arg(skip))]
        record: Option<String>,
        /// With `--into-gui`, create a workspace on the remote and mirror it.
        /// The reply carries the new remote workspace id. Mutually exclusive
        /// with `--workspace`.
        #[arg(long, requires = "into_gui", conflicts_with_all = ["surface", "workspace"])]
        new_workspace: bool,
        /// Name of the workspace made by `--new-workspace` (remote default if
        /// omitted).
        #[arg(long, requires = "new_workspace", conflicts_with_all = ["surface", "workspace"])]
        name: Option<String>,
        /// Working directory of the workspace made by `--new-workspace`, as a
        /// path on the remote filesystem.
        #[arg(long, requires = "new_workspace", conflicts_with_all = ["surface", "workspace"])]
        cwd: Option<String>,
    },
    /// Check whether a remote tasty instance is alive over SSH.
    ///
    /// Find the remote connection record using `tasty port --record` or the
    /// record file, open an `ssh -L` tunnel, and send a `workspace.overview`
    /// request. A successful response confirms that the instance is reachable. A
    /// connection failure, timeout, invalid response, or error response means the
    /// check failed; it does not by itself show that the server stopped. The
    /// check also fails if the remote publishes only a port number, as older
    /// versions do. Argument names match `remote attach`.
    ///
    /// Output: text, one line.
    Check {
        /// Saved tasty-attach profile name.
        #[arg(long, required = true)]
        profile: Option<String>,
    },
    /// List the workspaces of a remote tasty instance over SSH or a loopback
    /// port.
    ///
    /// Connects to the attach profile and asks the remote for
    /// `workspace.overview`: each workspace is reported with its id, name, pane
    /// count, number of busy surfaces, and whether another client has it
    /// attached. A loopback profile (`127.0.0.1:PORT`, `localhost:PORT` or
    /// `[::1]:PORT`) connects directly to that port without an SSH tunnel; any
    /// other profile connects over SSH. Use this to discover the workspace id
    /// that `remote attach --workspace` expects. Read-only; the local user's
    /// state (focus etc.) is untouched.
    ///
    /// The local IPC method `remote.workspaces` exposes the same capability.
    ///
    /// Output: text by default, one line per workspace with its ID. With
    /// `--json`, JSON array; each item has its ID in `id`.
    Workspaces {
        /// Saved tasty-attach profile name.
        #[arg(long, required = true)]
        profile: Option<String>,
        /// Print a JSON array instead of human-readable text (for scripts and
        /// UI consumers).
        #[arg(long)]
        json: bool,
    },
    /// Create a new workspace on a remote tasty instance over SSH or a loopback
    /// port.
    ///
    /// The write-side counterpart of `remote workspaces`. A loopback profile
    /// (`127.0.0.1:PORT`, `localhost:PORT` or `[::1]:PORT`) connects directly to
    /// that port without an SSH tunnel; any other profile connects over SSH. Pass
    /// the printed id to `tasty remote attach --workspace <id>` to create a
    /// workspace remotely and attach to it in one go. The remote's active
    /// workspace does not change. To also mirror it in the local GUI, use `tasty
    /// remote attach --into-gui --new-workspace`.
    ///
    /// Output: text by default, with the new workspace ID. With `--json`, JSON
    /// object; the workspace ID is in `id`.
    NewWorkspace {
        /// Saved tasty-attach profile name.
        #[arg(long, required = true)]
        profile: Option<String>,
        /// Name of the new workspace (remote default if omitted).
        #[arg(long)]
        name: Option<String>,
        /// Working directory of the new workspace, as a path on the remote
        /// filesystem. The remote checks that it exists and rejects the request
        /// with `cwd does not exist` otherwise.
        #[arg(long)]
        cwd: Option<String>,
        /// Print a JSON object instead of human-readable text (for scripts and
        /// agents).
        #[arg(long)]
        json: bool,
    },
    /// List recent attach attempts refused because they targeted this instance.
    ///
    /// Refusals decided after the endpoint is resolved are listed here: a
    /// saved remote workspace row whose attach profile points at this
    /// instance, and a `remote.attach` to an existing workspace that reaches
    /// this instance through a loopback profile on its own port or over SSH by
    /// host name or LAN IP (that reply is `attaching` and the refusal follows
    /// asynchronously). Each entry carries the attempt number (the `attempt` in
    /// a `remote.attach` reply), the local workspace of the saved row (null for
    /// a manual request), the remote workspace id, the port, and whether it was
    /// decided over SSH. Up to 32 of the newest refusals are kept until the
    /// instance exits. Other connection failures are not listed. Read-only.
    ///
    /// Output: JSON object; the list is in `refusals`.
    Refusals,
    /// Detach a mirror from the local GUI and leave the remote workspace running.
    ///
    /// Does what the mirror card's "Disconnect Workspace" menu item does: the
    /// local mirror workspace, its attach session, and its reconnect attempts
    /// are cleared, while the remote workspace and its processes keep running.
    /// Attach again later with `tasty remote attach --into-gui --workspace
    /// <remote id>`. A saved remote workspace row stays in the list; connect it
    /// again with `tasty remote connect --workspace <local id>`. The reply
    /// carries that remote id. A saved row that has no connection or attempt
    /// to cancel (already disconnected, failed, or not connected yet) still
    /// succeeds with `disconnected: false` and `already_disconnected: true`,
    /// and a notice goes to stderr. Fails with `data.reason`
    /// `workspace_not_found` or `not_a_mirror` if the workspace does not exist
    /// or is neither a saved row nor a mirror with an attach session; an agent
    /// mirror is gone once disconnected. Use `tasty close surface` only when
    /// the remote workspace should close too.
    ///
    /// Output: JSON object; the result is in `disconnected` and the remote
    /// workspace ID in `remote_workspace`.
    Disconnect {
        /// Local id of the mirror workspace (the `[mirror]` entry in
        /// `tasty list workspaces`), not the remote id.
        #[arg(long)]
        workspace: u32,
    },
    /// Connect a saved remote workspace row, including one the user disconnected.
    ///
    /// Clears the user's disconnect on that row, or the block left when another
    /// client was using the workspace, and connects it without moving focus.
    /// Prints the accepted reply, then waits for the final result and prints it
    /// as a second line. An already connected row succeeds at once, and a row
    /// that is connecting joins that attempt. Exits with 1 if the result is not
    /// a success or does not arrive within 90 seconds. Fails at once if the
    /// workspace is not a saved remote workspace row, if its remote workspace
    /// is gone, or if its window is closed.
    ///
    /// Output: two JSON objects: the accepted reply, then the final result with
    /// `state`.
    Connect {
        /// Local id of the saved remote workspace row (its entry in
        /// `tasty list workspaces`), not the remote id.
        #[arg(long)]
        workspace: u32,
    },
    /// Force-detach remote clients that occupy this instance.
    ///
    /// Does what the occupancy border's "Force detach" button and the sidebar's
    /// force-detach confirmation do: the occupancy is released and the server tries
    /// to queue a force-detached notice on the holder's connection. A holder that
    /// handles the notice ends its mirror without reconnecting, and a saved remote
    /// workspace row on that client stays disconnected, even after that client
    /// restarts, until someone connects it explicitly. `--workspace` calls
    /// `attach.force_detach_workspace` and `--surface` calls `attach.force_detach`;
    /// each prints that reply, with `force_detached: false` when nothing held the
    /// target. A surface that belongs to an occupied workspace releases that whole
    /// workspace, and the reply names it in `workspace_id`. `notified: true` means
    /// the notice was put in the holder connection's send queue; it is not a
    /// delivery guarantee, because a failed or timed out earlier write ends the
    /// connection before the notice is written. `notified: false` has three cases:
    /// nothing held the target, so there is no connection to close; the occupancy
    /// was released but its connection was already gone; or the send queue was
    /// full, so the server closes that connection without the notice once any write
    /// in progress ends or reaches its write timeout. A holder that did not get the
    /// notice may reconnect as after any lost connection. `--all` reads
    /// `attach.list`, detaches every occupied workspace, then every surface still
    /// occupied, and prints `{"workspaces": [...], "surfaces": [...]}` with one
    /// reply per call. A target that fails keeps its id and an `error` in its item,
    /// the others are still detached, and the command exits with 1. If the list
    /// cannot be read again after the workspaces, the error goes in `list_error`,
    /// the results so far are printed, and the command exits with 1. The IPC method
    /// `attach.list` lists this instance's occupancies, including surfaces held on
    /// their own; to leave a mirror on this side, use `tasty remote disconnect`.
    ///
    /// Output: JSON object; the result is in `force_detached`. With `--all`, the
    /// replies are in `workspaces` and `surfaces`.
    #[command(group(
        clap::ArgGroup::new("detach_target")
            .required(true)
            .args(["workspace", "surface", "all"])
    ))]
    Detach {
        /// Id of the occupied workspace on this instance.
        #[arg(long)]
        workspace: Option<u32>,
        /// Id of the occupied surface on this instance.
        #[arg(long)]
        surface: Option<u32>,
        /// Detach every occupancy listed by `attach.list`.
        #[arg(long)]
        all: bool,
    },
}

impl RemoteCommands {
    pub(crate) fn gui_opens_tunnel(&self) -> bool {
        matches!(
            self,
            Self::Attach {
                into_gui: true,
                target_port: None,
                ..
            }
        )
    }
}
