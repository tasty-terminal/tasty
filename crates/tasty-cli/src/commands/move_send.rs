//! `tasty move` / `tasty send` subcommand 정의.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum MoveCommands {
    /// Move a tab to a different position within the same pane
    ///
    /// Output: JSON object; the result is in `moved`.
    Tab {
        /// Pane ID
        #[arg(long)]
        pane: u32,
        /// Source tab index (0-based)
        #[arg(long)]
        from: u64,
        /// Destination tab index (0-based)
        #[arg(long)]
        to: u64,
    },
    /// Move a workspace to a different position
    ///
    /// Prefer `--id`: a workspace ID names the window that owns it, so the command
    /// means the same thing no matter which window is focused. `--from` is an index
    /// inside one window, so it lands on whichever window has focus.
    ///
    /// Output: JSON object; the result is in `moved`.
    Workspace {
        /// Workspace ID to move (preferred; mutually exclusive with --from)
        #[arg(long, conflicts_with = "from")]
        id: Option<u64>,
        /// Source workspace index (0-based, focus-dependent)
        #[arg(long)]
        from: Option<u64>,
        /// Destination workspace index (0-based)
        #[arg(long)]
        to: u64,
    },
}

#[derive(Subcommand)]
pub enum SendCommands {
    /// Send text to a terminal surface
    ///
    /// Output: JSON object; the result is in `sent` and the surface ID in
    /// `surface_id`. With `--wait-idle`, only `sent` is present, plus `reason`
    /// when nothing was sent.
    Text {
        /// Text to send
        text: String,
        /// Target surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
        /// Skip the send when the person is typing, deciding and sending in one
        /// step. Reports "sent": false with "reason": "typing" instead. Checking
        /// with `tasty is-typing` first cannot do this - they may start typing
        /// between the two commands.
        #[arg(long)]
        wait_idle: bool,
    },
    /// Send a key to a terminal surface (enter, tab, escape, up, down, etc.)
    ///
    /// Output: JSON object; the result is in `sent` and the surface ID in
    /// `surface_id`.
    Key {
        /// Key name: enter, tab, escape (esc), backspace, up, down, left, right,
        /// home, end, pageup, pagedown, delete, insert, f1 to f12. Combinations:
        /// ctrl+ with a letter, `[`, `\` or `]`, alt+ with one character. Any
        /// other value is sent as text.
        key: String,
        /// Target surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
    },
    /// Send a message to a surface's queue
    ///
    /// Output: JSON object; the message ID is in `id`.
    Queue {
        /// Target surface ID
        #[arg(long)]
        to: u32,
        /// Message content
        #[arg()]
        content: String,
        /// Sender surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        from: Option<u32>,
    },
}
