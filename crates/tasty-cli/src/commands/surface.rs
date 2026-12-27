//! `tasty surface` subcommand 정의 — surface 대상 액션(completion 등).

use clap::Subcommand;

#[derive(Subcommand)]
pub enum SurfaceCommands {
    /// Stop or restart a local surface in its current slot
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    Power {
        /// Target surface ID
        #[arg(long)]
        surface: u32,
        /// Power state
        #[arg(value_parser=["on","off"])]
        state: String,
    },
    /// Report work in progress on a surface
    ///
    /// Output: JSON object; the state is in `busy` and the surface ID in
    /// `surface_id`.
    SetBusy {
        /// Surface ID
        #[arg(long)]
        surface: u32,
        /// Whether work is in progress
        #[arg(long, action = clap::ArgAction::Set)]
        busy: bool,
    },
    /// Open a file in an existing surface using a registered kind
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    OpenFile {
        /// Target surface ID
        #[arg(long)]
        surface: u32,
        /// Registered file surface kind
        #[arg(long)]
        kind: String,
        /// File path
        path: String,
    },
    /// List open files of a registered surface kind across windows
    ///
    /// Output: JSON object; the list is in `entries` and each item has its
    /// surface ID in `surface_id`.
    ListFiles {
        /// Registered file surface kind
        #[arg(long)]
        kind: String,
    },
    /// Signal that a surface has completed its work (or needs input), raising
    /// attention highlight.
    ///
    /// The target surface is always given explicitly with --surface; it is
    /// never inferred from focus.
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    Completion {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
        /// Attention kind: "completion" (default) or "needs_input". Any other
        /// value is treated as "completion".
        #[arg(long)]
        kind: Option<String>,
    },
    /// Print where the cursor sits in a terminal surface, as column and row.
    ///
    /// The target surface is always given explicitly with --surface; it is
    /// never inferred from focus.
    ///
    /// Output: JSON object; the column is in `x` and the row in `y`.
    CursorPosition {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Print whether the program inside a terminal surface has grabbed the
    /// mouse, and at which level.
    ///
    /// Use it before sending mouse sequences or expecting drag selection to
    /// work: when tracking is on, the program consumes mouse input; when it is
    /// off, mouse sequences would land on screen as stray characters. The
    /// target surface is always given explicitly with --surface.
    ///
    /// Output: JSON object; the state is in `terminal_mode`.
    MouseTracking {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Print the process currently in the foreground of a terminal surface.
    ///
    /// Use it to tell whether a shell is idle or is running something. The
    /// target surface is always given explicitly with --surface.
    ///
    /// Output: JSON object; the process name is in `name`, its process ID in
    /// `pid`, and `is_shell` tells whether it is the shell.
    ForegroundProcess {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Print which pane a surface belongs to, and whether it is still in the
    /// tree at all.
    ///
    /// Use it to check that a surface you created or are waiting on has not
    /// been closed. The target surface is always given explicitly with
    /// --surface.
    ///
    /// Output: JSON object; the pane ID is in `pane_id`, and `exists` tells
    /// whether the surface is still there.
    Locate {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Print the script and remote content state of an html surface: what
    /// was detected in the current document, whether scripts may run and
    /// remote content may load, and the notice states.
    ///
    /// Read-only: the query never shows the banner and never counts as the
    /// user viewing the document. The target surface is always given
    /// explicitly with --surface. Not available in a headless build.
    ///
    /// Output: JSON object; the values for `--url` and `--fingerprint` are in
    /// `document.url` and `document.fingerprint`.
    ScriptGate {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Allow the scripts of the document an html surface shows, as the
    /// banner button does, and reload it.
    ///
    /// [file://] Pass the url and fingerprint printed by script-gate so a document
    /// replaced after that query is refused instead of allowed. The result
    /// field is "allowed" or "already_allowed". A refusal names its reason:
    /// document_changed, loading, no_document or no_fingerprint. Focus,
    /// selection and the active tab stay as they are. The target surface is
    /// always given explicitly with --surface. Not available in a headless
    /// build.
    ///
    /// HTTP(S) (fingerprint = null) --url <URL>
    ///
    /// HTTP(S) + --fingerprint <HEX> -> document_changed
    ///
    /// Output: JSON object; the result is in `result` and the surface ID in
    /// `surface_id`.
    ScriptGateAllow {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
        /// Document url from script-gate; refuse if the document differs
        #[arg(long)]
        url: Option<String>,
        /// Document fingerprint from script-gate; refuse if it differs
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Allow remote content (network stylesheets, images, fonts, frames and
    /// scripts) for the document an html surface shows, as the remote notice
    /// button does, and reload it.
    ///
    /// The allowance covers this document only and is separate from the
    /// script allowance. [file://] Pass the url and fingerprint printed by script-gate
    /// so a document replaced after that query is refused instead of allowed.
    /// The result field is "allowed" or "already_allowed". A refusal names
    /// its reason: unsupported_view, globally_allowed, document_changed,
    /// loading, no_document or no_fingerprint. Focus, selection, the active
    /// tab and the notice stay as they are. The target surface is always
    /// given explicitly with --surface. Not available in a headless build.
    ///
    /// HTTP(S) (fingerprint = null) --url <URL>
    ///
    /// HTTP(S) + --fingerprint <HEX> -> document_changed
    ///
    /// Output: JSON object; the result is in `result` and the surface ID in
    /// `surface_id`.
    HtmlRemoteAllow {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
        /// Document url from script-gate; refuse if the document differs
        #[arg(long)]
        url: Option<String>,
        /// Document fingerprint from script-gate; refuse if it differs
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Print the address of the document an html surface shows and whether
    /// it can go back or forward in its history.
    ///
    /// The address is the last committed one: the final address after
    /// redirects, with a #fragment move applied, and the previous document
    /// while a load is in flight or after it failed. Read-only. The target
    /// surface is always given explicitly with --surface. Not available in a
    /// headless build.
    ///
    /// Output: JSON object; the address is in `url`, and `can_go_back` and
    /// `can_go_forward` tell where it can go.
    HtmlNav {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Go back one entry in the history of an html surface.
    ///
    /// The step is applied on the next redraw as a load the host started, so
    /// a script banner waits until the user selects the surface. Nothing
    /// happens when there is nowhere to go; check the result with html-nav.
    /// Focus and selection stay as they are. The target surface is always
    /// given explicitly with --surface. Not available in a headless build.
    ///
    /// Output: JSON object; the result is in `queued` and the surface ID in
    /// `surface_id`.
    HtmlBack {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Go forward one entry in the history of an html surface.
    ///
    /// The step is applied on the next redraw as a load the host started, so
    /// a script banner waits until the user selects the surface. Nothing
    /// happens when there is nowhere to go; check the result with html-nav.
    /// Focus and selection stay as they are. The target surface is always
    /// given explicitly with --surface. Not available in a headless build.
    ///
    /// Output: JSON object; the result is in `queued` and the surface ID in
    /// `surface_id`.
    HtmlForward {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Reload the document an html surface shows.
    ///
    /// The reload is applied on the next redraw as a load the host started, so
    /// a script banner waits until the user selects the surface. Nothing
    /// happens when the surface has no document; check the result with
    /// html-nav. Focus and selection stay as they are. The target surface is
    /// always given explicitly with --surface. Not available in a headless
    /// build.
    ///
    /// Output: JSON object; the result is in `queued` and the surface ID in
    /// `surface_id`.
    HtmlReload {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Restart the shell of a terminal surface in place, keeping the surface,
    /// its tab and its position.
    ///
    /// The target surface is always given explicitly with --surface.
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    RespawnTerminal {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Fire a surface hook by name, as if that event had just happened.
    ///
    /// The target surface is always given explicitly with --surface.
    ///
    /// Output: JSON object; the result is in `fired`.
    FireHook {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
        /// Hook event name to fire (required)
        #[arg(long)]
        event: String,
    },
    /// Inspect or clear the attention highlight of a surface.
    ///
    /// The reverse of `completion`. The other two clear paths (real render
    /// focus and reading the notification) are GUI-local events, so this is
    /// the only way to clear attention on a headless instance.
    Attention {
        #[command(subcommand)]
        command: SurfaceAttentionCommands,
    },
}

#[derive(Subcommand)]
pub enum SurfaceAttentionCommands {
    /// Show the attention kind recorded for a surface: "completion",
    /// "needs_input", or null when the surface has none.
    ///
    /// The target surface is always given explicitly with --surface; it is
    /// never inferred from focus. Allowed while the surface is occupied by a
    /// remote attach session (this is a read-only query).
    ///
    /// Output: JSON object; the attention kind is in `kind`.
    Get {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
    },
    /// Clear the attention highlight of a surface.
    ///
    /// The target surface is always given explicitly with --surface; it is
    /// never inferred from focus. Clearing a surface that has no attention
    /// succeeds and reports "cleared": false. Rejected for a surface that is
    /// hard-occupied by a remote attach session, and for a mirror surface of
    /// a remote workspace: in both cases the attention belongs to the
    /// instance that owns the surface.
    ///
    /// Output: JSON object; the result is in `cleared` and the surface ID in
    /// `surface_id`.
    Clear {
        /// Surface ID (required)
        #[arg(long)]
        surface: u32,
        /// Only clear when the recorded kind matches: "completion" or
        /// "needs_input". Omit to clear regardless of kind. Any other value
        /// is rejected.
        #[arg(long)]
        kind: Option<String>,
    },
}
