use clap::Subcommand;

/// `tasty memory plan ...` subcommands.
#[derive(Subcommand)]
pub enum MemoryPlanCommands {
    /// Create a new plan. `--steps` accepts a JSON array of step objects.
    ///
    /// Output: JSON object; the result is in `ok` and the version in `version`.
    Create {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
        /// Plan title.
        #[arg(long)]
        title: String,
        /// JSON array of steps (e.g. `'[{"id":"a","title":"first"}]'`).
        #[arg(long)]
        steps: Option<String>,
    },
    /// Read full plan JSON.
    ///
    /// Output: JSON object, or `null` when there is none; the plan ID is in `id`
    /// and the steps in `steps`.
    Get {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
    },
    /// List plan ids in a workspace.
    ///
    /// Output: JSON object; the plan IDs are in `plans`.
    List {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
    },
    /// Delete a plan.
    ///
    /// Output: JSON object; the result is in `ok`.
    Delete {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
    },
    /// Append or insert a step.
    ///
    /// Output: JSON object; the result is in `ok` and the version in `version`.
    AddStep {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
        /// JSON object for the step.
        #[arg(long)]
        step: String,
        /// Insert position (0-based). Default: append.
        #[arg(long)]
        position: Option<usize>,
        /// CAS version (must match the current plan version).
        #[arg(long)]
        cas: Option<u64>,
    },
    /// Remove a step (rejected if referenced by `depends_on`).
    ///
    /// Output: JSON object; the result is in `ok` and the version in `version`.
    RemoveStep {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
        /// Step id within the plan.
        #[arg(long)]
        step_id: String,
        /// CAS version (must match the current plan version).
        #[arg(long)]
        cas: Option<u64>,
    },
    /// Update step state and/or notes.
    ///
    /// Output: JSON object; the result is in `ok` and the version in `version`.
    UpdateStep {
        /// Workspace id that owns the plan.
        #[arg(long)]
        workspace: u32,
        /// Plan id.
        #[arg(long)]
        plan_id: String,
        /// Step id within the plan.
        #[arg(long)]
        step_id: String,
        /// One of: pending | in_progress | completed | failed | skipped.
        #[arg(long)]
        state: Option<String>,
        /// Set notes to this value. Use `--clear-notes` instead to remove.
        #[arg(long, conflicts_with = "clear_notes")]
        notes: Option<String>,
        /// Clear the notes field (sets to None).
        #[arg(long)]
        clear_notes: bool,
        /// CAS version (must match the current plan version).
        #[arg(long)]
        cas: Option<u64>,
    },
}
