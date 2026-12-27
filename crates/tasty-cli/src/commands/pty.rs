//! `tasty pty` subcommand — headless PTY primitive (docs/features/headless-pty/index.md#내부-동작-headless-valid).
//!
//! 에이전트가 **Surface 없이** 백그라운드에서 굴리는 1 회성 PTY 를 다룬다. 자식
//! 터미널 *surface* 를 만드는 `tasty terminal`(docs/features/child-terminal/index.md) 과는 **별개 네임스페이스** 다 —
//! 이쪽은 GUI 에 아무것도 노출하지 않고, pty id 로만 조작한다(포커스 독립).

use clap::Subcommand;

#[derive(Subcommand)]
pub enum PtyCommands {
    /// Spawn a headless PTY (no Surface/tab). Returns a pty id.
    ///
    /// With a command, it runs immediately in the PTY's shell; without one, a
    /// bare shell is started and you drive it with `pty write`.
    ///
    /// Output: JSON object; the PTY ID is in `pty_id`.
    Spawn {
        /// Working directory for the PTY.
        #[arg(long)]
        cwd: Option<String>,
        /// End the process if no `pty read`, `write`, `send-key`, or `state` call arrives for this many seconds. Without it a running PTY is never ended for idleness.
        #[arg(long = "idle-timeout", value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
        idle_timeout: Option<u64>,
        /// Command tokens to run on spawn (e.g. `pty spawn -- echo hi`).
        #[arg(trailing_var_arg = true)]
        command: Vec<String>,
    },
    /// Write input to a running headless PTY (sent as-is; include a newline to submit).
    ///
    /// To press a key such as enter or ctrl+c by name, use `pty send-key`.
    ///
    /// Output: JSON object; the number of bytes written is in `written`.
    Write {
        /// Target pty id.
        #[arg(long)]
        id: u32,
        /// Text to send to the PTY's stdin.
        text: String,
    },
    /// Send one key to a running headless PTY by name (enter, up, ctrl+c, etc.).
    ///
    /// Takes the same key names as `send key`. An unknown name is refused and
    /// nothing is sent.
    ///
    /// Output: JSON object; the result is in `sent` and the PTY ID in `pty_id`.
    SendKey {
        /// Target pty id.
        #[arg(long)]
        id: u32,
        /// Key name: enter, tab, escape (esc), backspace, up, down, left, right,
        /// home, end, pageup, pagedown, delete, insert, f1 to f12. Combinations:
        /// ctrl+ with a letter, `[`, `\` or `]`, alt+ with one character.
        key: String,
    },
    /// Read the current screen text of a headless PTY.
    ///
    /// Output: JSON object; the text is in `text`.
    Read {
        /// Target pty id.
        #[arg(long)]
        id: u32,
        /// Last N lines of content (default: full visible screen). Trailing blank
        /// rows are skipped and the shortfall is filled from scrollback, so N means
        /// "the last N lines actually printed", not "the bottom N grid rows". The
        /// ceiling is the content, not the grid. On the alternate screen (a
        /// full-screen TUI) the fill comes from the primary buffer's scrollback and
        /// arrives with no marker, so a large N can prepend earlier shell output
        /// above the TUI's own screen.
        #[arg(long)]
        lines: Option<usize>,
        /// Include dim (ghost-suggestion, e.g. Claude Code autocomplete overlay) cells.
        /// Default excludes them so unsubmitted UI suggestions aren't mistaken for
        /// real buffer content.
        #[arg(long)]
        show_dim: bool,
    },
    /// Read a headless PTY's exit state now. Returns immediately; it does not wait for the process to exit.
    ///
    /// The reply is `exited: false` while the process runs, or `exited: true` with
    /// `exit_code` and `success` after it ends. To wait, call this again. `wait` is
    /// the older name of this command and behaves the same.
    ///
    /// Output: JSON object with `exited`; once the process has ended, `exit_code`
    /// and `success` too.
    #[command(visible_alias = "wait")]
    State {
        /// Target pty id.
        #[arg(long)]
        id: u32,
    },
    /// Kill a headless PTY's process and remove its entry from the list.
    ///
    /// Output: JSON object; the result is in `killed` and the PTY ID in `pty_id`.
    Kill {
        /// Target pty id.
        #[arg(long)]
        id: u32,
    },
    /// List all registered headless PTYs, including exited entries, regardless of focus.
    ///
    /// Output: JSON object; the list is in `ptys` and each item has its PTY ID in
    /// `pty_id`.
    List,
    /// Promote a headless PTY into a real Surface/tab under a pane. The same
    /// process/scrollback is moved (state preserved) and the pty id leaves the
    /// headless list.
    ///
    /// Output: JSON object; the surface ID is in `surface_id`, the tab ID in
    /// `tab_id` and the pane ID in `pane_id`.
    AttachSurface {
        /// Target pty id to promote.
        #[arg(long = "pty", visible_alias = "pty-id")]
        pty_id: u32,
        /// Pane to attach the promoted terminal to (new background tab).
        #[arg(long = "pane", visible_alias = "pane-id")]
        pane_id: u32,
    },
}
