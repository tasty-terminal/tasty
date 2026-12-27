//! `tasty telemetry ...` subcommand 정의 — Telemetry + Anomaly + Cap.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum TelemetryCommands {
    /// Record several events in one call — they share one timestamp, so their
    /// order is preserved. Use this instead of a loop of `record` when the
    /// ordering between the events matters.
    ///
    /// Output: JSON object; the number recorded is in `recorded` and the storage
    /// keys in `keys`.
    RecordBatch {
        /// Events as a JSON array; each element takes the same fields as
        /// `record` (`metric`, `value`, `op`, `tags`, ...).
        #[arg(long)]
        events: String,
    },
    /// Record a single metric event.
    ///
    /// Output: JSON object; the storage key is in `key`.
    Record {
        /// Metric name (lowercase `[a-z][a-z0-9_]*`, max 64).
        #[arg(long)]
        metric: String,
        /// Numeric value.
        #[arg(long)]
        value: f64,
        /// Operation: set | inc | dec. Default: inc.
        #[arg(long, default_value = "inc")]
        op: String,
        /// Agent id (defaults to the caller — the session agent id, else TASTY_AGENT_ID, else `_host`).
        #[arg(long)]
        agent: Option<String>,
        /// Workspace id binding (defaults to active workspace).
        #[arg(long)]
        workspace_id: Option<u32>,
        /// Tags as JSON object (e.g. `{"model":"opus","src":"shell"}`).
        #[arg(long)]
        tags: Option<String>,
    },
    /// Aggregate summary across events. Filters: metric, agent, workspace_id, since/until.
    ///
    /// Output: JSON object; the list is in `entries`.
    Summary {
        /// Only aggregate this metric (omitted = every metric).
        #[arg(long)]
        metric: Option<String>,
        /// Only aggregate events recorded by this agent id.
        #[arg(long)]
        agent: Option<String>,
        /// Only aggregate events bound to this workspace id.
        #[arg(long)]
        workspace_id: Option<u32>,
        /// Lower bound on unix ms (inclusive).
        #[arg(long)]
        since: Option<u64>,
        /// Upper bound on unix ms (exclusive).
        #[arg(long)]
        until: Option<u64>,
    },
    /// Window-bucketed timeseries. `--metric` is required.
    ///
    /// Output: JSON object; the list is in `buckets`.
    Timeseries {
        /// Metric name to bucket (required).
        #[arg(long)]
        metric: String,
        /// Only include events recorded by this agent id.
        #[arg(long)]
        agent: Option<String>,
        /// Only include events bound to this workspace id.
        #[arg(long)]
        workspace_id: Option<u32>,
        /// Window size: 1m | 1h | 1d. Default: 1m.
        #[arg(long, default_value = "1m")]
        window: String,
        /// Lower bound on unix ms (inclusive).
        #[arg(long)]
        since: Option<u64>,
        /// Upper bound on unix ms (exclusive).
        #[arg(long)]
        until: Option<u64>,
    },
    /// Top-N agents or workspaces by sum.
    ///
    /// Output: JSON object; the list is in `entries`.
    Top {
        /// Grouping: agent | workspace.
        #[arg(long, default_value = "agent")]
        by: String,
        /// Maximum entries. Default: 10.
        #[arg(long, default_value_t = 10)]
        limit: u64,
        /// Only rank this metric (omitted = every metric).
        #[arg(long)]
        metric: Option<String>,
        /// Only include events recorded by this agent id.
        #[arg(long)]
        agent: Option<String>,
        /// Only include events bound to this workspace id.
        #[arg(long)]
        workspace_id: Option<u32>,
        /// Lower bound on unix ms (inclusive).
        #[arg(long)]
        since: Option<u64>,
        /// Upper bound on unix ms (exclusive).
        #[arg(long)]
        until: Option<u64>,
    },
    /// Cost caps — threshold-based actions (stop/pause/approval/notify).
    Cap {
        #[command(subcommand)]
        command: TelemetryCapCommands,
    },
    /// Anomaly records — detected unusual patterns (call burst, etc.).
    Anomaly {
        #[command(subcommand)]
        command: TelemetryAnomalyCommands,
    },
    /// Aggregate session summary (metrics + approvals + anomalies).
    ///
    /// Output: JSON object; the summary is in `summary`, as Markdown text by
    /// default or as JSON with `--format json`.
    SessionSummary {
        /// Restrict to a single workspace (defaults to all).
        #[arg(long)]
        workspace_id: Option<u32>,
        /// Lower bound on event ts (unix ms, inclusive).
        #[arg(long)]
        since: Option<u64>,
        /// Upper bound on event ts (unix ms, exclusive).
        #[arg(long)]
        until: Option<u64>,
        /// Output format: markdown | json (default: markdown).
        #[arg(long, default_value = "markdown")]
        format: String,
        /// Number of top entries for ipc_calls (default: 10).
        #[arg(long)]
        top_n: Option<u32>,
    },
}

#[derive(Subcommand)]
pub enum TelemetryAnomalyCommands {
    /// List persisted anomaly records. Optional filters.
    ///
    /// Output: JSON object; the list is in `entries`.
    List {
        /// Only list anomalies attributed to this agent id.
        #[arg(long)]
        agent: Option<String>,
        /// Kind filter: call_burst | slow_loop | rss_surge.
        #[arg(long)]
        kind: Option<String>,
        /// Lower bound on detection time (unix ms, inclusive).
        #[arg(long)]
        since: Option<u64>,
        /// Upper bound on detection time (unix ms, exclusive).
        #[arg(long)]
        until: Option<u64>,
    },
}

#[derive(Subcommand)]
pub enum TelemetryCapCommands {
    /// Define a new cap. Prints the generated cap id.
    ///
    /// Output: JSON object; the cap ID is in `id`.
    Set {
        /// Agent id this cap applies to (required — no caller default).
        #[arg(long)]
        agent: String,
        /// Metric name being capped.
        #[arg(long)]
        metric: String,
        /// Threshold (positive number; sum across the window triggers the action).
        #[arg(long)]
        threshold: f64,
        /// Window: total | 1h | 1d.
        #[arg(long, default_value = "total")]
        window: String,
        /// Action: stop | pause | require_approval | notify.
        #[arg(long, default_value = "notify")]
        action: String,
    },
    /// List caps. Optional `--agent` filter.
    ///
    /// Output: JSON object; the list is in `entries` and each item has its ID in
    /// `id`.
    List {
        /// Only list caps that apply to this agent id.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Remove a cap by id.
    ///
    /// Output: JSON object; the result is in `removed` and the cap ID in `id`.
    Remove {
        /// Cap id, as printed by `cap set` or `cap list`.
        #[arg(long)]
        id: String,
    },
    /// Show current cumulative value vs threshold for caps. Optional `--agent` filter.
    ///
    /// Output: JSON object; the list is in `entries`.
    Status {
        /// Only report caps that apply to this agent id.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Reset the triggered state for matching caps. Provide `--id` or `--agent`.
    ///
    /// Output: JSON object; the cap IDs that were reset are in `reset_ids`.
    Reset {
        /// Reset just this cap id.
        #[arg(long)]
        id: Option<String>,
        /// Reset every cap that applies to this agent id.
        #[arg(long)]
        agent: Option<String>,
    },
}
