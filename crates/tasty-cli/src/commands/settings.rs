//! Global terminal input rules, remote-transfer storage settings and settings document files.
//! Settings are instance-wide; no focused surface or workspace is required.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum SettingsCommands {
    /// List application-specific Shift+Enter rules.
    GetInputRules,
    /// Set an application's Shift+Enter encoding (true = LF, false = platform default).
    SetInputRule {
        /// Application name matched by the rule.
        #[arg(long)]
        app: String,
        /// Encode Shift+Enter as LF (true) or use the platform default (false).
        #[arg(long, action = clap::ArgAction::Set)]
        shift_enter_newline: bool,
    },
    /// Remove an application's input rule.
    RemoveInputRule {
        /// Application name matched by the rule.
        #[arg(long)]
        app: String,
    },
    /// Seed an absent rule once, preserving later user edits and deletion.
    InitializeInputRule {
        /// Application name matched by the rule.
        #[arg(long)]
        app: String,
        /// Encode Shift+Enter as LF (true) or use the platform default (false).
        #[arg(long, action = clap::ArgAction::Set)]
        shift_enter_newline: bool,
    },
    /// Show the receive-side storage folder and size cap for remote transfers
    /// (bulk file channel).
    GetRemoteTransfer,
    /// Set the remote-transfer storage folder and/or size cap. At least one
    /// must be given.
    SetRemoteTransfer {
        /// Storage folder path (empty string = default `~/.tasty/transfers/`).
        #[arg(long)]
        dir: Option<String>,
        /// Maximum folder size in MiB.
        #[arg(long)]
        max_mb: Option<u64>,
    },
    /// Export the current settings to a settings document file (TOML).
    Export {
        /// File to write.
        path: String,
        /// Section to export; repeat for several (default: every section).
        #[arg(long = "section", value_name = "NAME")]
        sections: Vec<String>,
        /// Device name to record in the document.
        #[arg(long)]
        device_name: Option<String>,
        /// Replace the file if it already exists.
        #[arg(long)]
        overwrite: bool,
    },
    /// Import a settings document file. Imported sections replace the current values.
    /// Values of plugins not installed here are dropped and reported.
    Import {
        /// Settings document file to read.
        path: String,
        /// Section to import; repeat for several (default: every section this device can use).
        #[arg(long = "section", value_name = "NAME")]
        sections: Vec<String>,
        /// Report what would change without changing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Show whether an interrupted import was undone when this instance started.
    ImportRecovery,
}
