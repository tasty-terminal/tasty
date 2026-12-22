//! `tasty agent ...` subcommand 정의.

use clap::{Subcommand, ValueEnum};

/// `agent task-run` action.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum TaskRunAction {
    Start,
    Stop,
    Status,
}

impl TaskRunAction {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskRunAction::Start => "start",
            TaskRunAction::Stop => "stop",
            TaskRunAction::Status => "status",
        }
    }
}

#[derive(Subcommand)]
pub enum AgentCommands {
    /// Create a task in a workspace without starting it.
    ///
    /// Start the workspace runner explicitly with `task-run --action start`;
    /// host startup does not start it for you.
    /// Without a runner, ready tasks remain queued and task-await can time out.
    TaskCreate {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Display name.
        #[arg(long)]
        name: String,
        /// TaskCommand as JSON (e.g. `{"kind":"run","command":["cargo","build"]}`).
        /// `workspace_id` is auto-filled from `--workspace` if omitted; if present
        /// and different, `--workspace` wins and a warning is returned.
        /// Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        command: String,
        /// Comma-separated dependency task IDs.
        #[arg(long, value_delimiter = ',')]
        depends_on: Vec<String>,
        /// On-failure policy: abort | continue_downstream | fallback:<task_id> (default: abort).
        /// Which task you set this on matters: abort/continue_downstream must be
        /// set on the dependent (downstream) task; fallback must be set on the
        /// task that may itself fail (upstream) — setting fallback on a
        /// downstream task has no effect on skip cascades from a failed dependency.
        #[arg(long, default_value = "abort")]
        on_failure: String,
        /// Metadata JSON (free-form, attached to the task).
        #[arg(long)]
        metadata: Option<String>,
        /// Keep this fallback candidate waiting until a later task-create links
        /// it with --on-failure fallback:<this-id>. This prevents the runner from
        /// executing it between the two calls. It remains waiting if no main task
        /// ever references it.
        #[arg(long, default_value_t = false)]
        reserved_for_fallback: bool,
    },
    /// Submit a typed (contract_version 2) task graph in one call.
    ///
    /// The whole graph is validated first: ids, references, input bindings,
    /// types, mappings, fallbacks and cycles. A graph that fails validation
    /// stores nothing; the error names the task and a JSON pointer into the
    /// submitted graph. A valid graph is stored and activated together, so no
    /// task of it runs before every task exists. Run and agent commands without
    /// a `workspace_id`, including inline fallback commands, get `--workspace`.
    /// Other command kinds have no such field and are sent unchanged.
    TaskGraphSubmit {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Graph JSON (`{"contract_version":2,"types":{..},"tasks":[..]}`).
        /// Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        graph: String,
        /// Validate only. Nothing is stored or run.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// List tasks in a workspace.
    TaskList {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Filter by state (comma-separated: waiting,ready,running,succeeded,failed,cancelled,skipped,unknown).
        /// With several states, every task matching any of them is returned
        /// (`--state waiting,ready,running` = tasks that have not finished yet).
        #[arg(long = "state", value_delimiter = ',')]
        state: Vec<String>,
        /// Print the IPC response as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Fetch a single task.
    TaskGet {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id.
        #[arg(long)]
        id: String,
        /// Print the IPC response as JSON instead of text, including
        /// `typed_result.raw` and `input_snapshot`.
        #[arg(long)]
        json: bool,
    },
    /// Wait for a task to reach a terminal state (blocking). Check the reply's `outcome`: exit status 0 does not mean the task succeeded.
    ///
    /// Without `--timeout-ms` it waits up to 10 minutes (provisional default);
    /// `--timeout-ms 0` waits indefinitely. The reply's `outcome` is `terminal`
    /// (with `state`, for example succeeded or failed), `timed_out`, or `not_found`.
    /// All three exit with status 0, so read `outcome` first and then `state`.
    /// The root `--response-timeout-ms` only bounds how long the CLI waits for the
    /// server's reply; it is not the task's timeout.
    TaskAwait {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id to wait on.
        #[arg(long)]
        id: String,
        /// Give up waiting after this many milliseconds. `0` = wait indefinitely.
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
    /// Cancel a task. Downstream is cascaded according to on_failure.
    TaskCancel {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id to cancel.
        #[arg(long)]
        id: String,
    },
    /// Retry a Failed/Cancelled/Skipped/Unknown task.
    TaskRetry {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id to retry.
        #[arg(long)]
        id: String,
        /// Also reset downstream Skipped/Failed tasks back to Waiting. Refused for typed
        /// (contract_version 2) tasks.
        #[arg(long, default_value_t = false)]
        reset_downstream: bool,
    },
    /// Output the task DAG as a parent ID table, JSON or Graphviz dot.
    TaskGraph {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Format: table | json | dot. Default: table (parent ID table). The table lists every edge source as a parent; use json or dot to see edge kinds.
        #[arg(long, default_value = "table")]
        format: String,
    },
    /// List the workflows of the registered tasks, in three kinds. The tasks of a stored
    /// workflow run (`workflow-submit`) form one `run` entry. Of the rest, tasks tagged
    /// with the same `metadata.workflow` string form one `keyed` group, and the
    /// remaining tasks form `connected` groups by weak connectivity (`depends_on` /
    /// `Fallback.task` / `Reduce.inputs` / `metadata.fallback_of` / v2 `bindings` / v2
    /// `transitions`). Only runs are stored; the other two are derived. Omit
    /// `--workspace` to scan every live workspace.
    WorkflowList {
        /// Restrict to one workspace. Omitted = every live workspace.
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
        /// Also include each workflow's task id list (`task_ids`).
        #[arg(long, default_value_t = false)]
        include_tasks: bool,
        /// List only the workflow runs submitted with this request key
        /// (`workflow-submit --request-key`).
        #[arg(long)]
        request_key: Option<String>,
    },
    /// Submit a stored workflow run: jobs, each one task graph, that open when
    /// the jobs they need have finished and their start condition holds.
    ///
    /// The whole run is validated first and stored in one atomic write; a run
    /// that fails validation stores nothing. Root jobs open right after the
    /// run is stored. Run and agent commands without a `workspace_id` get
    /// `--workspace`, as in `task-graph-submit`.
    WorkflowSubmit {
        /// Validate without storing or executing the workflow.
        #[arg(long)]
        dry_run: bool,
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Workflow JSON file, or `-` to read standard input.
        file: String,
        /// Request key sent with the submission. Sending the same key again
        /// returns the first answer instead of a second run, and the run keeps
        /// the key so `workflow-list --request-key` finds it later. Omitted =
        /// a new key for this call.
        #[arg(long)]
        request_key: Option<String>,
        /// A workflow input as `NAME=VALUE`; the value is sent as a string.
        /// Repeat for more inputs. The workflow declares its inputs under
        /// `inputs` and tasks read them with a `from_input` binding.
        #[arg(long = "input", value_name = "NAME=VALUE", value_parser = parse_text_input)]
        inputs: Vec<(String, String)>,
        /// A workflow input as `NAME=JSON`, for values that are not strings
        /// (numbers, booleans, lists, objects). Repeat for more inputs.
        #[arg(long = "input-json", value_name = "NAME=JSON", value_parser = parse_json_input)]
        json_inputs: Vec<(String, serde_json::Value)>,
        /// A workflow input as `NAME=PATH`; the text of the file is sent as a
        /// string. The file is read when the command runs and must be UTF-8.
        /// Repeat for more inputs.
        #[arg(long = "input-file", value_name = "NAME=PATH", value_parser = parse_text_input)]
        file_inputs: Vec<(String, String)>,
        /// A workflow input of type pool_element as `NAME=POOL`: the task that
        /// reads it takes a free element of that pool when it runs. Repeat for
        /// more inputs.
        #[arg(long = "input-pool", value_name = "NAME=POOL", value_parser = parse_text_input)]
        pool_inputs: Vec<(String, String)>,
        /// A workflow input of type pool_element as `NAME=POOL/ELEMENT`: an
        /// element a terminal took with `pool-acquire`. The task that reads it
        /// becomes its owner. Repeat for more inputs.
        #[arg(long = "input-element", value_name = "NAME=POOL/ELEMENT", value_parser = parse_element_input)]
        element_inputs: Vec<(String, serde_json::Value)>,
        /// Run only this task, one the workflow declares under `tasks`. Its
        /// input fields are filled from `--input`, `--input-file` and
        /// `--input-json`; the jobs of the workflow do not run.
        #[arg(long, value_name = "NAME")]
        task: Option<String>,
    },
    /// Run a saved workflow definition. Works like `workflow-submit` with the
    /// file that `workflow-def-save` stored.
    WorkflowRun {
        /// Validate without storing or executing the workflow.
        #[arg(long)]
        dry_run: bool,
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Saved definition as `NAME` or `NAME@VERSION`. Without a version the
        /// most recently saved one runs.
        definition: String,
        /// Request key sent with the submission, as in `workflow-submit`.
        #[arg(long)]
        request_key: Option<String>,
        /// A workflow input as `NAME=VALUE`; the value is sent as a string.
        /// Repeat for more inputs.
        #[arg(long = "input", value_name = "NAME=VALUE", value_parser = parse_text_input)]
        inputs: Vec<(String, String)>,
        /// A workflow input as `NAME=JSON`, for values that are not strings.
        /// Repeat for more inputs.
        #[arg(long = "input-json", value_name = "NAME=JSON", value_parser = parse_json_input)]
        json_inputs: Vec<(String, serde_json::Value)>,
        /// A workflow input as `NAME=PATH`; the text of the file is sent as a
        /// string. The file is read when the command runs and must be UTF-8.
        /// Repeat for more inputs.
        #[arg(long = "input-file", value_name = "NAME=PATH", value_parser = parse_text_input)]
        file_inputs: Vec<(String, String)>,
        /// A workflow input of type pool_element as `NAME=POOL`: the task that
        /// reads it takes a free element of that pool when it runs. Repeat for
        /// more inputs.
        #[arg(long = "input-pool", value_name = "NAME=POOL", value_parser = parse_text_input)]
        pool_inputs: Vec<(String, String)>,
        /// A workflow input of type pool_element as `NAME=POOL/ELEMENT`: an
        /// element a terminal took with `pool-acquire`. The task that reads it
        /// becomes its owner. Repeat for more inputs.
        #[arg(long = "input-element", value_name = "NAME=POOL/ELEMENT", value_parser = parse_element_input)]
        element_inputs: Vec<(String, serde_json::Value)>,
        /// Run only this task, one the definition declares under `tasks`.
        #[arg(long, value_name = "NAME")]
        task: Option<String>,
    },
    /// Save a workflow definition file under a name and version so it can be
    /// run later with `workflow-run`. Definitions are kept as files in the
    /// `workflows` folder of the Tasty data directory; saving the same name
    /// and version again replaces it.
    WorkflowDefSave {
        /// Workflow JSON file, or `-` to read standard input.
        file: String,
        /// Name to save under (lowercase letters, digits, `_`, `-`). Omitted =
        /// the `name` of the definition.
        #[arg(long)]
        name: Option<String>,
        /// Version to save as. Omitted = the `version` of the definition, or
        /// `1` when it has none.
        #[arg(long = "version")]
        save_version: Option<String>,
    },
    /// List the saved workflow definitions with their versions and files.
    WorkflowDefList,
    /// Delete a saved workflow definition.
    WorkflowDefDelete {
        /// Saved definition as `NAME@VERSION`, or `NAME` together with `--all`.
        definition: String,
        /// Delete every saved version of the name.
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    /// Delete a finished workflow run as a whole: its tasks, job records and
    /// run record. Tasks of a run cannot be deleted one by one.
    WorkflowDelete {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Run id (`w-<ms>-<seq>`, or the workflow id `w:<run id>`).
        run_id: String,
        /// Report what would be deleted. Nothing is deleted.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Output one workflow (as listed by `workflow-list`) as a parent ID table, JSON or Graphviz dot —
    /// the same node/edge shape as `task-graph`, restricted to that workflow. For a stored run
    /// (`w:<run id>`) the table output starts with a table of its jobs.
    WorkflowGet {
        /// Workflow id from `workflow-list` (`m:<metadata.workflow>` or `c:<root task id>`),
        /// or a stored run `w:<run id>`, whose answer adds the job layer (`run`).
        #[arg(long)]
        id: String,
        /// Restrict the lookup to one workspace. Explicit ids are user-chosen,
        /// so two workspaces can carry the same one; pass this to disambiguate.
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
        /// Format: table | json | dot. Default: table (parent ID table). The table lists every edge source as a parent; use json or dot to see edge kinds.
        #[arg(long, default_value = "table")]
        format: String,
    },
    /// Output a workflow's report: for each task, the automatic part projected from its
    /// stored state and the custom notes of every attempt. Standard output and
    /// error are left out unless `--include-raw` is given.
    WorkflowReport {
        /// Workflow id from `workflow-list` (`m:<metadata.workflow>` or `c:<root task id>`).
        workflow: String,
        /// Restrict the lookup to one workspace. Omitted = every live workspace.
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: Option<u32>,
        /// Only this task.
        #[arg(long)]
        task: Option<String>,
        /// Only this attempt of `--task`. An attempt closed by a retry shows the
        /// automatic part saved once at that retry (null for an attempt closed before
        /// this was saved).
        #[arg(long, requires = "task")]
        attempt: Option<u32>,
        /// Include the stored standard output and error.
        #[arg(long, default_value_t = false)]
        include_raw: bool,
    },
    /// Write custom notes to the report of the task attempt you are running.
    Report {
        #[command(subcommand)]
        command: ReportCommands,
    },
    /// Start, stop, or inspect a workspace runner. Starting it twice is idempotent.
    /// The host restores saved state at startup but leaves runners stopped.
    ///
    /// Stopping a runner stops completion checks, not its dispatched processes.
    /// Their tasks remain Running. The exception is a running postprocess: it is
    /// ended and recorded as cancelled, and its task fails when the runner starts
    /// again. Starting again restores handles and checks whether processes are
    /// alive or have a saved exit result.
    ///
    /// Stop returns at once. After it, the runner sends no Ready task it has not
    /// sent yet. A dispatch, poll, or postprocess cleanup already in progress can
    /// keep the runner alive, so there is no upper bound on how long it takes to
    /// end. Until it ends, the runner state reads stopping and start does not
    /// begin a new runner. Check with the status action until it reads stopped.
    TaskRun {
        /// Workspace id whose runner is being controlled (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// start | stop | status. Default: status.
        #[arg(long, value_enum, default_value_t = TaskRunAction::Status)]
        action: TaskRunAction,
    },
    /// Manually report a task's terminal result (succeeded | failed).
    /// For signalling completion of external/manual tasks that the runner
    /// thread did not dispatch.
    TaskSetResult {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id whose result is being reported.
        #[arg(long)]
        id: String,
        /// Terminal state: `succeeded` | `failed`.
        #[arg(long)]
        state: String,
        /// Optional output JSON. Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        output: Option<String>,
        /// Optional error message (recommended for state=failed).
        #[arg(long)]
        error: Option<String>,
        /// Optional process exit code.
        #[arg(long)]
        exit_code: Option<i32>,
        /// Optional attempt id of a typed task run; a report for another attempt is rejected.
        #[arg(long)]
        attempt_id: Option<String>,
    },
    /// Submit the structured result of an agent task's current attempt. The value is
    /// checked against the task's output type now and becomes the result when the
    /// agent's turn ends; a successful submission does not finish the task. The same
    /// value may be submitted again; a different value for the same attempt is rejected.
    TaskSubmit {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Agent task id.
        #[arg(long)]
        id: String,
        /// Attempt id the instruction named; a submission for another attempt is rejected.
        #[arg(long)]
        attempt_id: String,
        /// Attempt token the instruction named; a submission with another token is rejected.
        #[arg(long)]
        token: String,
        /// Result JSON. Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        output: String,
    },
    /// Answer a task's open input wait. A `human_input` task finishes with the
    /// answer as its output. `task-get` shows the open wait, its id and the choices.
    /// A wait takes one answer; a second one is rejected with the recorded answer.
    TaskAnswer {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id.
        #[arg(long)]
        id: String,
        /// Wait id shown by `task-get` (`<attempt>.<n>`); an answer to another wait is rejected.
        #[arg(long)]
        wait_id: String,
        /// Key of the chosen choice, for a wait that lists choices.
        #[arg(long, conflicts_with_all = ["answer", "text"])]
        choice: Option<String>,
        /// Comment recorded with the choice.
        #[arg(long, requires = "choice")]
        comment: Option<String>,
        /// Answer JSON, for a wait without choices. Accepts inline JSON or `@path/to/file.json`.
        #[arg(long, conflicts_with = "text")]
        answer: Option<String>,
        /// Answer as plain text (a JSON string), for a wait without choices.
        #[arg(long)]
        text: Option<String>,
    },
    /// Open an input wait from inside a running task and, with `--wait`, block until
    /// someone answers it. The task runner gives a `run` task the address in
    /// `TASTY_TASK_INPUT`. With `--wait` the answer is written to standard output as
    /// JSON and the exit code is 0; if the wait closes without an answer the reason is
    /// written to standard error and the exit code is 3. An agent task names its
    /// attempt with `--workspace`, `--id`, `--attempt-id` and `--token` from its
    /// instruction instead, ends its turn, and gets the answer as its next prompt.
    TaskAwaitInput {
        /// Input address (`TASTY_TASK_INPUT` value). Omitted = read it from the environment.
        #[arg(long, conflicts_with_all = ["workspace_id", "id", "attempt_id", "token"])]
        address: Option<String>,
        /// Workspace id of the agent task (agent tasks only).
        #[arg(long = "workspace", visible_alias = "workspace-id", requires_all = ["id", "attempt_id", "token"])]
        workspace_id: Option<u32>,
        /// Agent task id (agent tasks only).
        #[arg(long, requires_all = ["workspace_id", "attempt_id", "token"])]
        id: Option<String>,
        /// Attempt id the instruction named (agent tasks only).
        #[arg(long, requires_all = ["workspace_id", "id", "token"])]
        attempt_id: Option<String>,
        /// Attempt token the instruction named (agent tasks only).
        #[arg(long, requires_all = ["workspace_id", "id", "attempt_id"])]
        token: Option<String>,
        /// What the answerer is asked.
        #[arg(long)]
        prompt: String,
        /// A choice the answer must be one of, as `KEY` or `KEY=LABEL`. Repeat for each choice;
        /// without any the wait takes a free-form answer.
        #[arg(long = "choice")]
        choices: Vec<String>,
        /// Fail the task with `input_timeout` when no answer arrives within this many milliseconds.
        #[arg(long)]
        timeout_ms: Option<u64>,
        /// Block until the wait closes (`run` tasks; an agent task gets the answer as a prompt).
        #[arg(long, default_value_t = false, conflicts_with = "id")]
        wait: bool,
    },
    /// Delete a task. Rejected by default if other tasks still reference it
    /// (depends_on / on_failure.fallback.task / reduce.inputs) — the
    /// referencing task IDs are returned. `Running` tasks are always
    /// rejected regardless of `--cascade`/`--force` (cancel first).
    TaskDelete {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Task id to delete.
        #[arg(long)]
        id: String,
        /// Also delete every task that transitively references this one.
        #[arg(long, default_value_t = false)]
        cascade: bool,
        /// Skip the reference check only — state constraints (Running) still apply.
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// Bulk-delete tasks matching state/age filters. At least one of
    /// `--states`/`--older-than-ms` is required. Only tasks that are safe
    /// to delete (not Running, not referenced from outside the matched set)
    /// are actually removed; the rest are reported as retained.
    TaskPurge {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Comma-separated state names (waiting|ready|running|succeeded|failed|cancelled|skipped|unknown).
        #[arg(long, value_delimiter = ',')]
        states: Vec<String>,
        /// Only tasks whose age (created_at, or finished_at for terminal
        /// tasks) exceeds this many milliseconds are candidates.
        #[arg(long)]
        older_than_ms: Option<u64>,
        /// Compute and print the plan without deleting anything.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Create a barrier that closes after N signals.
    ///
    /// Expiry is checked on the next barrier-signal, barrier-state, or
    /// barrier-list call, not by a timer.
    /// A timed-out barrier rejects signals and remains until barrier-delete.
    BarrierCreate {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Barrier name (unique within the workspace).
        #[arg(long)]
        name: String,
        /// Required signal count (must be >= 1).
        #[arg(long)]
        count_required: u32,
        /// Optional timeout in milliseconds, measured from creation time. Omit
        /// for a barrier that waits forever.
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
    /// Signal a barrier (count_signaled++).
    BarrierSignal {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Barrier name to signal.
        #[arg(long)]
        name: String,
    },
    /// Read a barrier's current state (older name of barrier-state). Returns immediately; it does not wait.
    BarrierAwait {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Barrier name to poll.
        #[arg(long)]
        name: String,
    },
    /// Read a barrier's current state. Returns immediately; it does not wait for the barrier to close.
    BarrierState {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Barrier name to read.
        #[arg(long)]
        name: String,
    },
    /// List all barriers in a workspace.
    BarrierList {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
    },
    /// Delete a barrier (no-op if missing).
    BarrierDelete {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Barrier name to delete.
        #[arg(long)]
        name: String,
    },
    /// Reserve CPU and memory from this machine's budget for work outside Tasty.
    ///
    /// Prints the reservation as JSON. Without `--wait` the call returns at
    /// once with `state` waiting or granted. With `--wait` it keeps asking
    /// until the reservation is granted and prints it; a request larger than
    /// the whole budget ends at once with exit code 1. The reservation stays
    /// after the command ends: it belongs to `--owner-pid` (by default the
    /// process that ran this command) or lasts `--ttl-ms`, and
    /// `budget-release` returns it. Without a budget every reservation is
    /// granted at once.
    BudgetReserve {
        /// CPU amount: cores ("2", "0.5") or millicores ("500m").
        #[arg(long)]
        cpu: Option<String>,
        /// Memory amount: an integer with Ki, Mi, Gi or Ti, or plain bytes.
        #[arg(long)]
        memory: Option<String>,
        /// Who holds the reservation, shown by `budget-list`.
        #[arg(long)]
        holder: String,
        /// Process that owns the reservation. When it ends the reservation
        /// is returned. Defaults to the process that ran this command.
        #[arg(long)]
        owner_pid: Option<u32>,
        /// Return the reservation after this many milliseconds.
        #[arg(long)]
        ttl_ms: Option<u64>,
        /// Wait until the reservation is granted.
        #[arg(long)]
        wait: bool,
    },
    /// Show one budget reservation and why it waits.
    BudgetGet {
        /// Reservation id, as printed by `budget-reserve`.
        #[arg(long)]
        id: String,
    },
    /// Return a budget reservation. An id that is already returned does nothing.
    BudgetRelease {
        /// Reservation id, as printed by `budget-reserve`.
        #[arg(long)]
        id: String,
    },
    /// Show this machine's budget, what is in use and every waiting or granted entry.
    BudgetList,
    /// Set this machine's budget (the `agent.budget_*` settings).
    ///
    /// Each axis is set on its own; an axis without a value has no limit,
    /// which is the default. Values round down to millicores and MiB.
    BudgetSet {
        /// CPU budget: cores ("8", "0.5") or millicores ("500m").
        #[arg(long, conflicts_with_all = ["clear_cpu", "clear"])]
        cpu: Option<String>,
        /// Memory budget: an integer with Ki, Mi, Gi or Ti, or plain bytes.
        #[arg(long, conflicts_with_all = ["clear_memory", "clear"])]
        memory: Option<String>,
        /// Remove the CPU budget (no CPU limit).
        #[arg(long, conflicts_with = "clear")]
        clear_cpu: bool,
        /// Remove the memory budget (no memory limit).
        #[arg(long, conflicts_with = "clear")]
        clear_memory: bool,
        /// Remove both axes (no limit).
        #[arg(long)]
        clear: bool,
        /// Set what one session of this kind (a provider such as "claude" or
        /// "codex") takes in the ledger instead of the machine budget. The
        /// values round up; a cleared axis is 0.
        #[arg(long, value_name = "KIND")]
        session: Option<String>,
        /// Define a named limit: how much of NAME can be in use at once on
        /// this machine. A task states what it uses under
        /// `metadata.resources.limits`. Repeatable; given without the other
        /// options.
        #[arg(
            long = "limit",
            value_name = "NAME=AMOUNT",
            value_parser = parse_limit_arg,
            conflicts_with_all = ["cpu", "memory", "clear_cpu", "clear_memory", "clear", "session"]
        )]
        limits: Vec<(String, u32)>,
        /// Remove a named limit. Repeatable.
        #[arg(
            long = "clear-limit",
            value_name = "NAME",
            conflicts_with_all = ["cpu", "memory", "clear_cpu", "clear_memory", "clear", "session"]
        )]
        clear_limits: Vec<String>,
    },
    /// Store a resource pool definition in this machine's pool folder.
    ///
    /// A pool is a set of elements (working folders, ports, devices, anything
    /// a script can name) handed out one at a time. The definition either
    /// lists the elements or names the scripts that create, read, update and
    /// delete them. Nothing is sent to Tasty: it reads the stored file the
    /// next time the pool is used, so editing or copying a file into the
    /// folder works the same.
    PoolDefSave {
        /// Pool definition JSON file, or `-` for standard input.
        file: String,
        /// Pool name. Defaults to the `name` in the definition.
        #[arg(long)]
        name: Option<String>,
    },
    /// List the pool definitions stored on this machine.
    PoolDefList,
    /// Delete a stored pool definition.
    PoolDefDelete {
        /// Pool name, as printed by `pool-def-list`.
        pool: String,
    },
    /// Show pools: their elements, who holds each one and since when, and how many requests wait.
    PoolList {
        /// Show only this pool.
        #[arg(long)]
        pool: Option<String>,
    },
    /// Take one element of a pool for this terminal and print it.
    ///
    /// The element stays with the terminal after this command ends. In a
    /// Tasty terminal it is returned when that terminal closes; outside
    /// Tasty it is returned when the shell that ran this command ends. It is
    /// also returned by `pool-release`, when the time given with `--for`
    /// runs out, or when it is handed to a task (`workflow-run
    /// --input-element`), which then owns it.
    ///
    /// Without `--wait`, a pool with no free element answers at once with
    /// `acquired: false`. When no element was taken the command prints that
    /// answer and exits with a non-zero status.
    PoolAcquire {
        /// Pool to take an element from.
        #[arg(long)]
        pool: String,
        /// Wait until an element is free. Waiting requests are served in arrival order.
        #[arg(long, default_value_t = false)]
        wait: bool,
        /// With `--wait`, give up after this many seconds.
        #[arg(long, value_name = "SECONDS", requires = "wait")]
        timeout: Option<u64>,
        /// Return the element after this many seconds even if the terminal is still open.
        #[arg(long = "for", value_name = "SECONDS")]
        for_secs: Option<u64>,
        /// Tie the element to this process instead of the terminal or the calling shell.
        #[arg(long, value_name = "PID")]
        pid: Option<u32>,
        /// JSON value handed to the pool's scripts as the request input.
        /// Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        input: Option<String>,
    },
    /// Return an element a terminal holds to its pool.
    ///
    /// An element connected to a task goes back when that task ends.
    PoolRelease {
        /// Pool the element belongs to.
        #[arg(long)]
        pool: String,
        /// Element id, as printed by `pool-acquire` and `pool-list`.
        #[arg(long)]
        element: String,
    },
    /// Clear the problem mark on pool elements so they can be handed out again.
    ///
    /// An element is marked when its update or delete script fails, and stays
    /// out of use until the mark is cleared or Tasty restarts.
    PoolClearFault {
        /// Pool the elements belong to.
        #[arg(long)]
        pool: String,
        /// Element id, as printed by `pool-list`. Omit to clear every mark in the pool.
        #[arg(long)]
        element: Option<String>,
    },
    /// Combine results from N tasks into one value (strategies: first_success | all | merge_json | concat_text | custom:<cmd>).
    TaskReduce {
        /// Workspace id (focus-independent — required).
        #[arg(long = "workspace", visible_alias = "workspace-id")]
        workspace_id: u32,
        /// Comma-separated input task IDs (in reduce order).
        #[arg(long, value_delimiter = ',')]
        inputs: Vec<String>,
        /// Strategy: `first_success` | `all` | `merge_json` | `concat_text` | `custom:<command>`.
        #[arg(long)]
        strategy: String,
        /// JSON Pointer (e.g. `/stdout/text`) extracted from each input's `output`
        /// before reducing — recommended when reducing `Run` task results, whose
        /// `output` is `{pid,stdout:{text,...},stderr:{...}}` rather than a plain
        /// value. Inputs missing the path are treated as `null` and reported in
        /// the response's `warnings` (the rest of the reduce still proceeds).
        #[arg(long)]
        extract_path: Option<String>,
    },
    /// Configure a rate limit bucket for (agent, metric) — `limit` tokens per `per_ms` ms.
    ///
    /// One metric is actually spent from: `ipc_calls`. A bucket stored under any
    /// other name is listed by `rate-limit-list` and charged by nothing, so it
    /// throttles nothing.
    ///
    /// The `ipc_calls` bucket is charged one token per IPC call, and a call over
    /// budget comes back as `-32010 throttled` with a Deny in the audit log. Not
    /// every call is charged: a caller with no session token — the plain CLI —
    /// and the host's own calls are exempt, as are `telemetry.*`,
    /// `agent.rate_limit_*` and `system.info`. The last two are what let a
    /// throttled agent read and lift its own limit.
    RateLimitSet {
        /// Agent id.
        #[arg(long)]
        agent: String,
        /// Metric name. `ipc_calls` is the only one anything spends from.
        #[arg(long)]
        metric: String,
        /// Token refill amount per window.
        #[arg(long)]
        limit: u32,
        /// Window length in milliseconds (e.g. `60000` for per-minute).
        #[arg(long)]
        per_ms: u64,
        /// Bucket capacity (defaults to `limit`).
        #[arg(long)]
        burst: Option<u32>,
    },
    /// List all configured rate limit buckets (with current token state).
    RateLimitList,
    /// Remove a rate limit bucket by id.
    RateLimitRemove {
        /// Bucket id, as reported by `rate-limit-list`.
        #[arg(long)]
        id: String,
    },
    /// Inspect rate limit state, optionally filtered by agent and/or metric.
    RateLimitStatus {
        /// Only report buckets belonging to this agent id.
        #[arg(long)]
        agent: Option<String>,
        /// Only report buckets for this metric name.
        #[arg(long)]
        metric: Option<String>,
    },
}

/// `tasty agent report ...`.
#[derive(Subcommand)]
pub enum ReportCommands {
    /// Append one text note to the attempt's report block. Without `--address` the
    /// address comes from `TASTY_TASK_REPORT`, which the task runner gives to the
    /// processes it starts. Notes over the limits are cut or counted, not refused.
    Append {
        /// Report address (`TASTY_TASK_REPORT` value or the one in an agent instruction).
        #[arg(long)]
        address: Option<String>,
        /// The note. Plain text; one call is one entry.
        text: String,
    },
    /// Print how to write report notes.
    Usage,
}

fn split_input(arg: &str) -> Result<(&str, &str), String> {
    match arg.split_once('=') {
        Some((name, value)) if !name.is_empty() => Ok((name, value)),
        _ => Err("expected NAME=VALUE".to_string()),
    }
}

fn parse_text_input(arg: &str) -> Result<(String, String), String> {
    split_input(arg).map(|(n, v)| (n.to_string(), v.to_string()))
}

fn parse_element_input(arg: &str) -> Result<(String, serde_json::Value), String> {
    let (name, value) = split_input(arg)?;
    let (pool, element) = value
        .split_once('/')
        .filter(|(pool, element)| !pool.is_empty() && !element.is_empty())
        .ok_or_else(|| format!("the value of {name} must be POOL/ELEMENT"))?;
    Ok((
        name.to_string(),
        serde_json::json!({"held": {"pool": pool, "id": element}}),
    ))
}

fn parse_json_input(arg: &str) -> Result<(String, serde_json::Value), String> {
    let (name, value) = split_input(arg)?;
    serde_json::from_str(value)
        .map(|v| (name.to_string(), v))
        .map_err(|e| format!("the value of {name} is not JSON: {e}"))
}

/// `--limit NAME=AMOUNT`.
fn parse_limit_arg(s: &str) -> Result<(String, u32), String> {
    let (name, amount) = s
        .split_once('=')
        .ok_or_else(|| "expected NAME=AMOUNT".to_string())?;
    let amount: u32 = amount
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| "AMOUNT must be a whole number above 0".to_string())?;
    if name.is_empty() {
        return Err("NAME is empty".into());
    }
    Ok((name.to_string(), amount))
}
