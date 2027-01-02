//! `tasty agent ...` subcommand 정의.

use clap::{Args, Subcommand, ValueEnum};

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

// 실행에 줄 입력 값. 실행을 만드는 명령이 함께 쓴다.
#[derive(Args, Debug, Default)]
pub struct RunInputs {
    /// An input as `NAME=VALUE`; the value is sent as a string. Repeat for more
    /// inputs.
    #[arg(long = "input", value_name = "NAME=VALUE", value_parser = parse_text_input)]
    pub inputs: Vec<(String, String)>,
    /// An input as `NAME=JSON`, for values that are not strings (numbers,
    /// booleans, lists, objects). Repeat for more inputs.
    #[arg(long = "input-json", value_name = "NAME=JSON", value_parser = parse_json_input)]
    pub json_inputs: Vec<(String, serde_json::Value)>,
    /// An input as `NAME=PATH`; the text of the file is sent as a string. The
    /// file is read when the command runs and must be UTF-8. Repeat for more
    /// inputs.
    #[arg(long = "input-file", value_name = "NAME=PATH", value_parser = parse_text_input)]
    pub file_inputs: Vec<(String, String)>,
    /// An input of type pool_element as `NAME=POOL`: the task that reads it
    /// takes a free element of that pool when it runs. Repeat for more inputs.
    #[arg(long = "input-pool", value_name = "NAME=POOL", value_parser = parse_text_input)]
    pub pool_inputs: Vec<(String, String)>,
    /// An input of type pool_element as `NAME=POOL/ELEMENT`: an element a
    /// terminal took with `pool-acquire`. The task that reads it becomes its
    /// owner. Repeat for more inputs.
    #[arg(long = "input-element", value_name = "NAME=POOL/ELEMENT", value_parser = parse_element_input)]
    pub element_inputs: Vec<(String, serde_json::Value)>,
    /// Accept the run even while Tasty keeps its data only in memory. The run
    /// is then lost when Tasty exits.
    #[arg(long, default_value_t = false)]
    pub best_effort: bool,
}

#[derive(Args, Debug, Default)]
pub struct QuestionOptions {
    /// Bind a role to a local agent session. Repeat for more roles.
    #[arg(long, value_name = "ROLE=PROVIDER:SURFACE", value_parser = parse_answerer, conflicts_with = "dry_run")]
    pub answerer: Vec<(String, serde_json::Value)>,
    /// Hand unanswered questions to the user after this many milliseconds (default 600000).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..), conflicts_with = "dry_run")]
    pub answer_handoff_ms: Option<u64>,
}

fn parse_answerer(arg: &str) -> Result<(String, serde_json::Value), String> {
    let (role, session) = split_input(arg)?;
    let (provider, surface) = session
        .split_once(':')
        .filter(|(name, _)| !name.is_empty())
        .ok_or("expected ROLE=PROVIDER:SURFACE")?;
    let surface_id = surface
        .parse::<u32>()
        .map_err(|_| "expected a numeric surface ID")?;
    Ok((
        role.to_owned(),
        serde_json::json!({"provider":provider,"surface_id":surface_id}),
    ))
}

// task 실행이 가질 수 있는 상태.
const TASK_RUN_STATES: [&str; 6] = [
    "ready",
    "running",
    "succeeded",
    "failed",
    "cancelled",
    "unknown",
];

#[derive(Subcommand)]
pub enum AgentCommands {
    /// Run one task: a saved task definition, or a command given here.
    ///
    /// The task becomes a workflow run with one job and one task, both named
    /// `task`, so it is listed, retried and deleted like any other run. The
    /// answer names the run and, once the task has started, the id of the task
    /// run that `task-get` and `task-await` take. When the task is handed over
    /// to the network, the answer has `handed_over` instead of a run and a
    /// notice goes to stderr.
    ///
    /// Start the task runner explicitly with `task-run --action start`;
    /// host startup does not start it for you.
    /// Without a runner, ready tasks remain queued and task-await can time out.
    ///
    /// Output: JSON object; the workflow run ID is in `run_id` and the task run
    /// ID in `task_run`. `task_run` is null while the task run is not created
    /// yet; read it later with `workflow-get --id <run_id>`. The ID of the saved
    /// task definition is in `task_id`, which a later `task-create --task` takes.
    /// When the work is handed over to the network, `handed_over` takes the place
    /// of the run.
    TaskCreate {
        /// Id of a saved task definition. Its current version runs.
        #[arg(long, conflicts_with_all = ["name", "command", "metadata", "local", "labels"], required_unless_present = "command")]
        task: Option<String>,
        /// Display name.
        #[arg(long, required_unless_present = "task")]
        name: Option<String>,
        /// TaskCommand as JSON (e.g. `{"kind":"run","command":["cargo","build"]}`).
        /// Accepts inline JSON or `@path/to/file.json`.
        #[arg(long)]
        command: Option<String>,
        /// Metadata JSON (free-form, attached to the task).
        #[arg(long)]
        metadata: Option<String>,
        /// Run the task on this machine. Without it the task is a network task:
        /// on a machine that is not a network master it is handed over instead
        /// of running here.
        #[arg(long)]
        local: bool,
        /// Label that the machine running the task must have. Repeat to require
        /// more labels.
        #[arg(long = "label", value_name = "LABEL", conflicts_with = "local")]
        labels: Vec<String>,
        #[command(flatten)]
        run: RunInputs,
    },
    /// List the task runs on this host.
    ///
    /// Output: text by default, one line per task run with its ID. With `--json`,
    /// JSON object; the list is in `tasks` and each item has its task run ID in
    /// `run_id`.
    TaskList {
        /// Show only these states (comma-separated). With several states, every
        /// task run in any of them is shown (`--state ready,running,unknown` =
        /// task runs that have not finished yet).
        #[arg(long = "state", value_delimiter = ',', value_parser = TASK_RUN_STATES)]
        state: Vec<String>,
        /// Print the IPC response as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// List the questions that tasks on this host are waiting to have answered.
    ///
    /// Output: text by default; for each question, one line with its task run ID,
    /// then the question, its choices and how to answer it. With `--json`, JSON
    /// object; the list is in `questions` and each item has its task run ID in
    /// `run_id`.
    TaskQuestions {
        /// Show only the questions of tasks in this workspace.
        #[arg(long)]
        workspace: Option<u32>,
        /// Print the IPC response as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Fetch a single task run.
    ///
    /// Output: text by default, one line per field. With `--json`, JSON object.
    TaskGet {
        /// Task run id.
        #[arg(long)]
        id: String,
        /// Print the IPC response as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Wait for a task run to reach a terminal state (blocking). Check the reply's `outcome`: exit status 0 does not mean the task succeeded.
    ///
    /// Without `--timeout-ms` it waits up to 10 minutes (provisional default);
    /// `--timeout-ms 0` waits indefinitely. The reply's `outcome` is `terminal`
    /// (with `state`, for example succeeded or failed), `timed_out`, or `not_found`.
    /// All three exit with status 0, so read `outcome` first and then `state`.
    /// The root `--response-timeout-ms` only bounds how long the CLI waits for the
    /// server's reply; it is not the task's timeout.
    ///
    /// Output: JSON object; the outcome is in `outcome`. `state` is present only when
    /// `outcome` is `terminal`.
    TaskAwait {
        /// Task run id to wait on.
        #[arg(long)]
        id: String,
        /// Give up waiting after this many milliseconds. `0` = wait indefinitely.
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
    /// Cancel a task run. A workflow run that waits for it goes on as its
    /// definition says.
    ///
    /// Output: JSON object; the run ID is in `run_id`.
    TaskCancel {
        /// Task run id to cancel.
        #[arg(long)]
        id: String,
    },
    /// Retry the task of a workflow run that this task run belongs to, together
    /// with every task after it.
    ///
    /// Output: JSON object; the run ID is in `run_id`.
    TaskRetry {
        /// Task run id to retry.
        #[arg(long)]
        id: String,
    },
    /// List the workflow runs on this host, including the runs that a workflow
    /// call or `task-create` made.
    ///
    /// Output: JSON object; the list is in `workflows` and each item has its run
    /// ID in `run_id`.
    WorkflowList {
        /// Also include the inputs of each run, the results of its jobs and the
        /// task runs its tasks started (`task_runs`).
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
    /// Tasks written in the definition are saved as task definitions first, and
    /// the run uses the version each task has at that moment. The whole run is
    /// then validated and stored in one atomic write; a definition that fails
    /// validation starts nothing. Root jobs open right after the run is stored.
    ///
    /// A workflow without `"local": true` that is submitted on a machine that is
    /// not a network master is handed over instead: no run is made here, the
    /// answer has `handed_over`, and a notice goes to stderr with exit status 0.
    ///
    /// Output: JSON object; the run ID is in `run_id`. When the work is handed
    /// over to the network, `handed_over` takes the place of the run. With
    /// `--dry-run`, no run is made and the answer of `agent.workflow_validate`
    /// is printed as is: a JSON object with `valid`, `warnings` and `jobs`, and
    /// no `run_id`.
    WorkflowSubmit {
        /// Validate the workflow without running it.
        #[arg(long)]
        dry_run: bool,
        /// Workflow JSON file, or `-` to read standard input.
        file: String,
        /// Request key sent with the submission. Sending the same key again
        /// returns the first answer instead of a second run, and the run keeps
        /// the key so `workflow-list --request-key` finds it later. Omitted =
        /// a new key for this call.
        #[arg(long)]
        request_key: Option<String>,
        #[command(flatten)]
        questions: QuestionOptions,
        #[command(flatten)]
        run: RunInputs,
    },
    /// Run a saved workflow definition. Works like `workflow-submit` with the
    /// file that `workflow-def-save` stored.
    ///
    /// Output: JSON object; the run ID is in `run_id`. When the work is handed
    /// over to the network, `handed_over` takes the place of the run. With
    /// `--dry-run`, no run is made and the answer of `agent.workflow_validate`
    /// is printed as is: a JSON object with `valid`, `warnings` and `jobs`, and
    /// no `run_id`.
    WorkflowRun {
        /// Validate the workflow without running it.
        #[arg(long)]
        dry_run: bool,
        /// Saved definition as `NAME` or `NAME@VERSION`. Without a version the
        /// most recently saved one runs.
        definition: String,
        /// Request key sent with the submission, as in `workflow-submit`.
        #[arg(long)]
        request_key: Option<String>,
        #[command(flatten)]
        questions: QuestionOptions,
        #[command(flatten)]
        run: RunInputs,
    },
    /// Save a workflow definition file under a name and version so it can be
    /// run later with `workflow-run`. Definitions are kept as files in the
    /// `workflows` folder of the Tasty data directory; saving the same name
    /// and version again replaces it. Tasks written in the definition are
    /// saved as task definitions, and the saved definition names them by id.
    ///
    /// Output: JSON object; the name is in `name` and the file path in `path`.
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
    ///
    /// Output: JSON object; the list is in `definitions` and each item has its
    /// name in `name`.
    WorkflowDefList,
    /// Delete a saved workflow definition.
    ///
    /// Output: JSON object; the result is in `deleted`.
    WorkflowDefDelete {
        /// Saved definition as `NAME@VERSION`, or `NAME` together with `--all`.
        definition: String,
        /// Delete every saved version of the name.
        #[arg(long, default_value_t = false)]
        all: bool,
    },
    /// Save a task definition file so workflow definitions can name it by id.
    /// Task definitions are kept as files in the `tasks` folder of the Tasty
    /// data directory. Saving different content under the same id adds a
    /// version, and the version saved last is the one a workflow uses.
    ///
    /// Output: JSON object; the task ID is in `id` and the version in `version`.
    TaskDefSave {
        /// Task JSON file, or `-` to read standard input.
        file: String,
        /// Id to save under (lowercase letters, digits, `_`, `-`). Omitted =
        /// an id made from the content.
        #[arg(long)]
        id: Option<String>,
    },
    /// List the saved task definitions with their versions.
    ///
    /// Output: JSON object; the list is in `tasks` and each item has its ID in
    /// `id`.
    TaskDefList,
    /// Print a saved task definition.
    ///
    /// Output: JSON object, the definition itself.
    TaskDefGet {
        /// Saved task as `ID`, or `ID@VERSION` for a version other than the
        /// current one.
        task: String,
    },
    /// Delete a saved task definition with all its versions. Refused while a
    /// saved workflow definition or a workflow run on this host uses the task.
    /// With no host running, only the saved workflow definitions are checked.
    ///
    /// Output: JSON object; the result is in `deleted`.
    TaskDefDelete {
        /// Id of the saved task.
        task: String,
    },
    /// Delete a finished workflow run as a whole, together with the runs it
    /// called and the task runs of its tasks.
    ///
    /// Output: JSON object; the result is in `deleted` and the run ID in
    /// `run_id`.
    WorkflowDelete {
        /// Run id from `workflow-list`.
        run_id: String,
        /// Report what would be deleted. Nothing is deleted.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Cancel a workflow run, or one task of it. With a task id only that task
    /// is cancelled and the run goes on as its definition says.
    ///
    /// Output: JSON object; the run ID is in `run_id`.
    WorkflowCancel {
        /// Run id from `workflow-list`.
        run_id: String,
        /// Id of the task in the run, as `workflow-get` lists it. Omitted = the
        /// whole run is cancelled.
        slot: Option<String>,
    },
    /// Retry a workflow run from one task: that task and every task after it
    /// run again, and earlier tasks stay as they are. Refused while a later
    /// task is still running.
    ///
    /// Output: JSON object; the run ID is in `run_id`.
    WorkflowRetry {
        /// Run id from `workflow-list`.
        run_id: String,
        /// Id of the task in the run, as `workflow-get` lists it.
        slot: String,
        /// A value the retried tasks read in place of the output of an earlier
        /// task that succeeded, as `TASK=JSON`. Omitted = the recorded output.
        /// Repeat for more tasks.
        #[arg(long = "output", value_name = "TASK=JSON", value_parser = parse_json_input)]
        outputs: Vec<(String, serde_json::Value)>,
    },
    /// Output one workflow run as parent ID tables of its jobs and tasks, as
    /// JSON or as Graphviz dot.
    ///
    /// Output: table by default, with the run ID and the jobs and tasks by ID.
    /// With `--format json`, JSON object; the run is in `workflow`. With
    /// `--format dot`, Graphviz text.
    WorkflowGet {
        /// Run id from `workflow-list`.
        #[arg(long)]
        id: String,
        /// Format: table | json | dot. Default: table (parent ID table). The table lists every edge source as a parent; use json or dot to see edge kinds.
        #[arg(long, default_value = "table", value_parser = ["table", "json", "dot"])]
        format: String,
    },
    /// Output a workflow run's report: for each task, the automatic part projected
    /// from its stored state and the custom notes of every attempt. Standard output
    /// and error are left out unless `--include-raw` is given.
    ///
    /// Output: JSON object; the run is in `workflow` and the task reports in
    /// `tasks`.
    WorkflowReport {
        /// Run id from `workflow-list`.
        run_id: String,
        /// Only this task: its id in the run, as `workflow-get` lists it.
        #[arg(long)]
        task: Option<String>,
        /// Only this attempt of `--task`. An attempt closed by a retry shows the
        /// automatic part saved once at that retry.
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
    /// Start, stop, or inspect the task runner of this host. There is one runner for
    /// every workspace. Starting it twice is idempotent.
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
    ///
    /// Output: text, one line.
    TaskRun {
        /// start | stop | status. Default: status.
        #[arg(long, value_enum, default_value_t = TaskRunAction::Status)]
        action: TaskRunAction,
    },
    /// Manually report a task's terminal result (succeeded | failed).
    /// For signalling completion of external/manual tasks that the runner
    /// thread did not dispatch.
    ///
    /// Output: JSON object.
    TaskSetResult {
        /// Task run id whose result is being reported.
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
    ///
    /// Output: JSON object; the result is in `accepted`.
    TaskSubmit {
        /// Task run id the instruction named.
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
    /// Hand an open task question to the user with a reason.
    ///
    /// Output: JSON object with `id`, `wait_id` and `handed_over`.
    TaskHandoff {
        /// Task run ID.
        #[arg(long)]
        id: String,
        /// Wait ID shown by `task-get`.
        #[arg(long)]
        wait_id: String,
        /// Why the user should answer.
        #[arg(long)]
        reason: String,
    },
    /// Answer a task's open input wait. A `human_input` task finishes with the
    /// answer as its output. `task-get` shows the open wait, its id and the choices.
    /// A wait takes one answer; a second one is rejected with the recorded answer.
    ///
    /// Output: JSON object; the input wait ID is in `wait_id`.
    TaskAnswer {
        /// Task run id.
        #[arg(long)]
        id: String,
        /// Use the wait id exactly as shown by `task-get` or `task-questions`. Answers to other waits are rejected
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
    /// attempt with `--id`, `--attempt-id` and `--token` from its instruction
    /// instead, ends its turn, and gets the answer as its next prompt.
    ///
    /// Output: JSON object; the input wait ID is in `wait_id`. With `--wait`, the
    /// answer as JSON on one line.
    TaskAwaitInput {
        /// Input address (`TASTY_TASK_INPUT` value). Omitted = read it from the environment.
        #[arg(long, conflicts_with_all = ["id", "attempt_id", "token"])]
        address: Option<String>,
        /// Task run id the instruction named (agent tasks only).
        #[arg(long, requires_all = ["attempt_id", "token"])]
        id: Option<String>,
        /// Attempt id the instruction named (agent tasks only).
        #[arg(long, requires_all = ["id", "token"])]
        attempt_id: Option<String>,
        /// Attempt token the instruction named (agent tasks only).
        #[arg(long, requires_all = ["id", "attempt_id"])]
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
    /// Create a barrier that closes after N signals.
    ///
    /// Expiry is checked on the next barrier-signal, barrier-state, or
    /// barrier-list call, not by a timer.
    /// A timed-out barrier rejects signals and remains until barrier-delete.
    ///
    /// Output: JSON object; the state is in `state` and the name in `name`.
    BarrierCreate {
        /// Barrier name (unique on this host).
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
    ///
    /// Output: JSON object; the state is in `state` and the name in `name`.
    BarrierSignal {
        /// Barrier name to signal.
        #[arg(long)]
        name: String,
    },
    /// Read a barrier's current state (older name of barrier-state). Returns immediately; it does not wait.
    ///
    /// Output: JSON object; the state is in `state` and the name in `name`.
    BarrierAwait {
        /// Barrier name to poll.
        #[arg(long)]
        name: String,
    },
    /// Read a barrier's current state. Returns immediately; it does not wait for the barrier to close.
    ///
    /// Output: JSON object; the state is in `state` and the name in `name`.
    BarrierState {
        /// Barrier name to read.
        #[arg(long)]
        name: String,
    },
    /// List all barriers of this host.
    ///
    /// Output: JSON object; the list is in `barriers` and each item has its name
    /// in `name`.
    BarrierList,
    /// Delete a barrier (no-op if missing).
    ///
    /// Output: JSON object; the result is in `deleted`.
    BarrierDelete {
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
    ///
    /// Output: JSON object; the reservation ID is in `id` and the state in
    /// `state`.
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
    ///
    /// Output: JSON object; the reservation ID is in `id` and the state in
    /// `state`.
    BudgetGet {
        /// Reservation id, as printed by `budget-reserve`.
        #[arg(long)]
        id: String,
    },
    /// Return a budget reservation. An id that is already returned does nothing.
    ///
    /// Output: JSON object; the result is in `released`.
    BudgetRelease {
        /// Reservation id, as printed by `budget-reserve`.
        #[arg(long)]
        id: String,
    },
    /// Show this machine's budget, what is in use and every waiting or granted entry.
    ///
    /// Output: JSON object; the list is in `entries` and each item has its ID in
    /// `id`.
    BudgetList,
    /// Set this machine's budget (the `agent.budget_*` settings).
    ///
    /// Each axis is set on its own; an axis without a value has no limit,
    /// which is the default. Values round down to millicores and MiB.
    ///
    /// Output: JSON object; the new budget is in `budget`.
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
    ///
    /// Output: JSON object; the name is in `name` and the file path in `path`.
    PoolDefSave {
        /// Pool definition JSON file, or `-` for standard input.
        file: String,
        /// Pool name. Defaults to the `name` in the definition.
        #[arg(long)]
        name: Option<String>,
    },
    /// List the pool definitions stored on this machine.
    ///
    /// Output: JSON object; the list is in `definitions` and each item has its
    /// name in `name`.
    PoolDefList,
    /// Delete a stored pool definition.
    ///
    /// Output: JSON object; the result is in `deleted`.
    PoolDefDelete {
        /// Pool name, as printed by `pool-def-list`.
        pool: String,
    },
    /// Show pools: their elements, who holds each one and since when, and how many requests wait.
    ///
    /// Output: JSON object; the list is in `pools` and each item has its name in
    /// `name`.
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
    ///
    /// Output: JSON object; the element is in `element` and the element ID in
    /// `element.id`.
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
    ///
    /// Output: JSON object; the result is in `released`.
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
    ///
    /// Output: JSON object; the result is in `cleared`.
    PoolClearFault {
        /// Pool the elements belong to.
        #[arg(long)]
        pool: String,
        /// Element id, as printed by `pool-list`. Omit to clear every mark in the pool.
        #[arg(long)]
        element: Option<String>,
    },
    /// Combine the outputs of finished task runs into one value (first_success | all | merge_json | concat_text | custom:<cmd>).
    ///
    /// Each input is the output shown by `task-get` in `output`, or `null` if no output was recorded.
    /// A successful `run` returns its exit code unless postprocessing sets a different output.
    /// For exit code 0, `task-get` shows the string `"0"` and this command uses the number `0`.
    /// For two such runs, `--inputs <A>,<B> --strategy all` gives `[0,0]` in `value`.
    /// To read stdout and stderr, use `workflow-report --include-raw` and look under
    /// each task's `auto` entry for `raw.stdout.text` and `raw.stderr.text`.
    ///
    /// Output: JSON object with `value` and `warnings`. Check `warnings` before using `value`.
    /// The command can exit with code 0 even when there are warnings.
    TaskReduce {
        /// At least one task run ID is required. List IDs in order, separated by commas.
        #[arg(long, value_delimiter = ',')]
        inputs: Vec<String>,
        /// Strategy: `first_success` | `all` | `merge_json` | `concat_text` | `custom:<command>`.
        #[arg(long)]
        strategy: String,
        /// JSON Pointer (RFC 6901) to read from each input's `output` before combining values.
        ///
        /// The root is the `output` value shown by `task-get`. The task record and raw streams are outside it.
        /// Use this option for JSON objects or arrays from a `custom` task or a postprocessed `run`.
        /// For example, `/verdict` selects `"pass"` from `{"verdict":"pass"}`.
        /// A normal `run` returns an exit code, so `/stdout/text` is missing.
        /// A missing path adds an entry to `warnings` and substitutes `null` for that input.
        /// Processing continues and `all` exits with code 0.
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
    ///
    /// Output: JSON object; the rate limit ID is in `id`.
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
    ///
    /// Output: JSON object; the list is in `rate_limits` and each item has its ID
    /// in `id`.
    RateLimitList,
    /// Remove a rate limit bucket by id.
    ///
    /// Output: JSON object; the result is in `ok`.
    RateLimitRemove {
        /// Bucket id, as reported by `rate-limit-list`.
        #[arg(long)]
        id: String,
    },
    /// Inspect rate limit state, optionally filtered by agent and/or metric.
    ///
    /// Output: JSON object; the list is in `rate_limits` and each item has its ID
    /// in `id`.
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
    ///
    /// Output: none.
    Append {
        /// Report address (`TASTY_TASK_REPORT` value or the one in an agent instruction).
        #[arg(long)]
        address: Option<String>,
        /// The note. Plain text; one call is one entry.
        text: String,
    },
    /// Print how to write report notes.
    ///
    /// Output: text.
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
