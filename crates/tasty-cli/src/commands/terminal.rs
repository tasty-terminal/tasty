//! `tasty terminal` subcommand — child-terminal 관리. docs/features/child-terminal/index.md 참조.
//! 에이전트가 자식 터미널을 spawn/tell/kill 하는 범용 명령.
//!
//! codex/claude 플러그인 CLI 와 달리 특정 에이전트 바이너리에 묶이지 않는다 —
//! `--command` 로 임의 명령을 띄운다. spawn 성공 시 자식은 soft 점유로 표시된다.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum TerminalCommands {
    /// Spawn a child terminal in a workspace and run a command in it.
    ///
    /// The child is registered under the parent surface and marked with a soft
    /// occupancy (green border). Returns immediately — completion (idle /
    /// needs_input / exited) is reported via an agent hook wired to
    /// `terminal set-state`, not by blocking here.
    ///
    /// Output: JSON object; the child's surface ID is in `child_surface_id` and
    /// the child index in `child_index`.
    Spawn {
        /// Parent surface ID (defaults to caller's TASTY_SURFACE_ID)
        #[arg(long)]
        surface: Option<u32>,
        /// Parent that is not a surface in this Tasty, as a provider-neutral key
        /// (1-256 bytes, no whitespace). Plugin commands such as `codex spawn` build
        /// this key themselves; use it only when you manage the key directly.
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Target workspace (ID or name)
        #[arg(long)]
        workspace: String,
        /// Target pane ID (defaults to the first pane in the workspace)
        #[arg(long)]
        pane: Option<u32>,
        /// Working directory for the child terminal
        #[arg(long)]
        cwd: Option<String>,
        /// Command to run in the child terminal (sent as-is, submitted with Enter)
        #[arg(long)]
        command: String,
        /// Role label attached to the child (used by broadcast --role)
        #[arg(long)]
        role: Option<String>,
        /// Display nickname shown on the tab
        #[arg(long)]
        nickname: Option<String>,
    },
    /// Send a message to a child terminal (preserves line breaks, submits at end).
    ///
    /// Returns immediately.
    ///
    /// Output: JSON object; the result is in `sent` and the surface ID in
    /// `surface_id`.
    Tell {
        /// Message text to send. Newlines are preserved; submitted automatically.
        text: String,
        /// Target surface ID (defaults to caller's TASTY_SURFACE_ID)
        #[arg(long)]
        surface: Option<u32>,
    },
    /// List children of the specified parent surface.
    ///
    /// Output: table by default, one row per child under its surface ID. With
    /// `--format json`, JSON object; the list is in `children` and each item has
    /// its surface ID in `surface_id` and its child index in `index`.
    Children {
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Format: table | json. Default: table (parent ID table).
        #[arg(long, default_value = "table", value_parser = ["table", "json"])]
        format: String,
    },
    /// Show the child tree around a surface: its ancestors and every descendant.
    ///
    /// With `--full-tree`, show everything under the root, including siblings. A
    /// parent that is not a surface, such as a Codex thread, is one row and is not
    /// followed further. Negotiated attach connections can extend the tree across
    /// machines. JSON reports unreachable links in `gaps` and locally omitted
    /// parent links in `diagnostics`. A child whose parent has closed appears as a root.
    ///
    /// Output: table by default, one row per node under its ID. With `--format
    /// json`, JSON object; the list is in `nodes` and each item has its ID in
    /// `id`.
    Tree {
        /// Base surface ID (defaults to caller's TASTY_SURFACE_ID)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key to use as the base instead of a surface
        /// (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Show the whole tree under the root, including siblings
        #[arg(long)]
        full_tree: bool,
        /// Format: table | json. Default: table (parent ID table).
        #[arg(long, default_value = "table", value_parser = ["table", "json"])]
        format: String,
    },
    /// Return the parent surface id for a given child surface.
    ///
    /// Output: JSON object; the parent's surface ID is in `parent_surface_id`.
    Parent {
        /// Child surface ID to look up the parent of
        #[arg(long)]
        surface: u32,
    },
    /// Return a single child's status: idle, needs_input, active, or exited.
    ///
    /// Unlike `set-state` (which agent hooks call to report idle/needs_input),
    /// this reads the current status — cross-checked against live surfaces, so
    /// a closed child reports `exited` instead of stale `active`.
    ///
    /// Output: JSON object; the state is in `state` and the surface ID in
    /// `surface_id`.
    State {
        /// Child surface ID to query
        #[arg(long)]
        surface: u32,
    },
    /// Kill a child terminal by child index (closes the tab, releases occupancy).
    ///
    /// Output: JSON object; the child's surface ID is in `killed_surface_id` and
    /// the child index in `child_index`.
    Kill {
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Child index to kill (the number in `terminal children`, not a surface ID)
        #[arg(long)]
        child: u32,
    },
    /// Respawn a child terminal (replace PTY and/or re-run a command).
    ///
    /// Output: JSON object; the child's surface ID is in `child_surface_id` and
    /// the child index in `child_index`.
    Respawn {
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Child index to respawn (the number in `terminal children`, not a surface ID)
        #[arg(long)]
        child: u32,
        /// Override working directory (replaces the PTY at a new cwd)
        #[arg(long)]
        cwd: Option<String>,
        /// Command to re-run after respawn
        #[arg(long)]
        command: Option<String>,
        /// Replace the role label of the child
        #[arg(long)]
        role: Option<String>,
        /// Replace the display nickname of the child
        #[arg(long)]
        nickname: Option<String>,
    },
    /// List, restrict or clear workspace IDs for new children of a surface
    ///
    /// Output: JSON object; the workspace IDs are in `workspaces`.
    SpawnTargets {
        /// Parent surface ID
        #[arg(long)]
        surface: u32,
        /// Allowed workspace IDs, comma separated
        #[arg(long, value_delimiter = ',', conflicts_with = "clear")]
        workspaces: Vec<u32>,
        /// Remove the restriction
        #[arg(long)]
        clear: bool,
    },
    /// Set or clear the nickname of a running child without restarting it.
    ///
    /// Changes only the nickname that `terminal children` shows; the child's
    /// terminal, command, and state stay as they are. Pass `--clear` to remove the
    /// nickname. The reply carries the parent, child index, child surface ID, and
    /// the new nickname (null when cleared). For a child in a remote mirror
    /// workspace, only this instance's record changes.
    ///
    /// Output: JSON object; the child's surface ID is in `child_surface_id` and
    /// the child index in `child_index`.
    #[command(group(
        clap::ArgGroup::new("nickname_change")
            .required(true)
            .args(["nickname", "clear"])
    ))]
    SetNickname {
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Child index to rename (the number in `terminal children`, not a surface ID)
        #[arg(long)]
        child: u32,
        /// New nickname (1-256 bytes, no control characters)
        #[arg(long)]
        nickname: Option<String>,
        /// Remove the nickname instead of setting one
        #[arg(long)]
        clear: bool,
    },
    /// Broadcast text to all children of a parent surface.
    ///
    /// Output: JSON object; the number of children reached is in `sent_count` and
    /// their list in `children`.
    Broadcast {
        /// Text to broadcast (sent as-is)
        text: String,
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Only send to children with this role label
        #[arg(long)]
        role: Option<String>,
    },
    /// Set a child's idle/needs_input/active state (called by agent hooks).
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    SetState {
        /// Child surface ID
        #[arg(long)]
        surface: u32,
        /// New state: idle, needs_input, or active
        #[arg(long)]
        state: String,
    },
    /// Register an already-existing surface as a child (soft occupancy), without
    /// spawning a new tab. Fails if the target is already a registered child of
    /// some parent (release it first) or is hard-occupied (remote attach).
    ///
    /// Output: JSON object; the child's surface ID is in `child_surface_id` and
    /// the child index in `child_index`.
    Adopt {
        /// Parent surface ID (defaults to caller's TASTY_SURFACE_ID)
        #[arg(long)]
        surface: Option<u32>,
        /// Existing surface ID to adopt as a child
        #[arg(long)]
        target: u32,
        /// Working directory to record for the child
        #[arg(long)]
        cwd: Option<String>,
        /// Role label attached to the child (used by broadcast --role)
        #[arg(long)]
        role: Option<String>,
        /// Display nickname shown on the tab
        #[arg(long)]
        nickname: Option<String>,
    },
    /// Release a child terminal from the registry (drops the parent/child
    /// relationship and soft occupancy) without closing its surface.
    ///
    /// Output: JSON object; the child's surface ID is in `released_surface_id`
    /// and the child index in `child_index`.
    Release {
        /// Parent surface ID (defaults to the single known parent)
        #[arg(long)]
        surface: Option<u32>,
        /// External parent key instead of a parent surface (see `spawn --parent-external`)
        #[arg(long, conflicts_with = "surface")]
        parent_external: Option<String>,
        /// Workspace (ID or name) holding the children; needed with --parent-external
        /// when several windows are open
        #[arg(long, requires = "parent_external")]
        workspace: Option<String>,
        /// Child index to release (the number in `terminal children`, not a surface ID)
        #[arg(long)]
        child: u32,
    },
}
