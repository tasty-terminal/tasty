//! `tasty approval ...` subcommand 정의 — Approval + Summary.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum ApprovalCommands {
    /// Request approval and print its id.
    ///
    /// Timeout is applied by approval await;
    /// without a waiter, a pending request does not expire on its own.
    ///
    /// Output: JSON object; the approval ID is in `id`.
    Request {
        /// Title shown in the popup / notification.
        #[arg(long)]
        title: String,
        /// Optional body (multi-line description).
        #[arg(long)]
        body: Option<String>,
        /// Comma-separated `key:label[:destructive]` triples (e.g. `approve:Approve,deny:Deny:1`).
        /// Defaults to `approve / deny` if omitted.
        #[arg(long)]
        choices: Option<String>,
        /// Choice key recorded when the request times out. The outcome is
        /// `timed_out` carrying this key, credited to the system — not
        /// `responded`, so `approval history --decision` does not match it.
        #[arg(long)]
        default_choice: Option<String>,
        /// Timeout in milliseconds. Caller may override at `await` time.
        #[arg(long)]
        timeout_ms: Option<u64>,
        /// Severity: info | warn | danger. Default: info.
        #[arg(long)]
        severity: Option<String>,
        /// Workspace id binding (defaults to the workspace of --surface, then the active workspace).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
        /// Surface id binding (optional).
        #[arg(long = "surface", visible_alias = "surface-id")]
        surface_id: Option<u32>,
        /// Free-form JSON metadata (string passed verbatim; must parse).
        /// The kind "capability_elevation" is reserved for host-issued requests and is rejected.
        #[arg(long)]
        metadata: Option<String>,
    },
    /// Submit a response.
    ///
    /// Output: JSON object; the state is in `state` and the approval ID in
    /// `request.id`.
    Respond {
        /// Approval id (`req_...`).
        #[arg(long)]
        id: String,
        /// Choice key (must match one of the request's `choices`).
        #[arg(long)]
        choice: String,
        /// Optional comment.
        #[arg(long)]
        comment: Option<String>,
    },
    /// Cancel a pending approval (terminal).
    ///
    /// Output: JSON object; the state is in `state` and the approval ID in
    /// `request.id`.
    Cancel {
        /// Approval id (`req_...`) to cancel.
        #[arg(long)]
        id: String,
    },
    /// Block until response / timeout / cancel. Prints the outcome as JSON.
    ///
    /// Output: JSON object; the outcome is in `outcome`.
    Await {
        /// Approval id (`req_...`) to wait on.
        #[arg(long)]
        id: String,
        /// Override request's `timeout_ms`. 0 = use request's value (or wait forever).
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
    /// Show a single approval record.
    ///
    /// Output: JSON object, or `null` when there is none; the state is in `state`
    /// and the approval ID in `request.id`.
    Get {
        /// Approval id (`req_...`) to show.
        #[arg(long)]
        id: String,
    },
    /// List approvals. Optional state filter and workspace filter.
    ///
    /// Output: JSON object; the list is in `entries` and each item has its
    /// approval ID in `request.id`.
    List {
        /// Filter by state: pending | responded | timed_out | cancelled | terminal.
        #[arg(long)]
        state: Option<String>,
        /// Filter by workspace id.
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
    },
    /// Set or read the workspace markdown summary (manual write/read only).
    Summary {
        #[command(subcommand)]
        command: ApprovalSummaryCommands,
    },
    /// Persistent history query (sources from memory store).
    ///
    /// Output: JSON object; the list is in `entries` and each item has its
    /// approval ID in `request.id`.
    History {
        /// Only entries with memory `updated_at >= since` (unix ms).
        #[arg(long)]
        since: Option<i64>,
        /// Only entries with memory `updated_at < until` (unix ms).
        #[arg(long)]
        until: Option<i64>,
        /// Filter by workspace id.
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
        /// Filter by requester id (plugin/agent id or "user").
        #[arg(long)]
        requester_id: Option<String>,
        /// Filter by chosen decision key (only matches Responded).
        #[arg(long)]
        decision: Option<String>,
        /// Filter by state: pending | responded | timed_out | cancelled | terminal.
        #[arg(long)]
        state: Option<String>,
        /// Maximum entries returned (after sort, newest-first).
        #[arg(long)]
        limit: Option<u64>,
    },
}

#[derive(Subcommand)]
pub enum ApprovalSummaryCommands {
    /// Overwrite the workspace summary with `content` (or `@file`).
    ///
    /// Output: JSON object; the workspace ID is in `workspace_id`.
    Set {
        /// Workspace whose summary is overwritten (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Inline content, or `@path` to read from a file.
        #[arg(long)]
        content: String,
    },
    /// Print the workspace summary.
    ///
    /// Output: JSON object; the text is in `content`.
    Get {
        /// Workspace whose summary is printed (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
    },
}
