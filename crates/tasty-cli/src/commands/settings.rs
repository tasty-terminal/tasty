//! Global terminal input rules, remote-transfer storage settings and settings document files.
//! Settings are instance-wide; no focused surface or workspace is required.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum SettingsCommands {
    /// List application-specific Shift+Enter rules.
    ///
    /// Output: JSON object; the rules are in `rules`.
    GetInputRules,
    /// Set an application's Shift+Enter encoding (true = LF, false = platform default).
    ///
    /// Output: JSON object; the result is in `changed`.
    SetInputRule {
        /// Application name matched by the rule.
        #[arg(long)]
        app: String,
        /// Encode Shift+Enter as LF (true) or use the platform default (false).
        #[arg(long, action = clap::ArgAction::Set)]
        shift_enter_newline: bool,
    },
    /// Remove an application's input rule.
    ///
    /// Output: JSON object; the result is in `changed`.
    RemoveInputRule {
        /// Application name matched by the rule.
        #[arg(long)]
        app: String,
    },
    /// Seed an absent rule once, preserving later user edits and deletion.
    ///
    /// Output: JSON object; the result is in `changed`.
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
    ///
    /// Output: JSON object; the folder is in `dir` and the size cap in `max_mb`.
    GetRemoteTransfer,
    /// Set the remote-transfer storage folder and/or size cap. At least one
    /// must be given.
    ///
    /// Output: JSON object; the saved values are in `remote_transfer`.
    SetRemoteTransfer {
        /// Storage folder path (empty string = default `~/.tasty/transfers/`).
        #[arg(long)]
        dir: Option<String>,
        /// Maximum folder size in MiB.
        #[arg(long)]
        max_mb: Option<u64>,
    },
    /// Export the current settings to a settings document file (TOML).
    ///
    /// Output: JSON object; the file path is in `path`.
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
    ///
    /// Output: JSON object; the imported sections are in `sections`, the dropped
    /// values in `dropped` and the settings that need a restart in
    /// `restart_required`.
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
    ///
    /// Output: JSON object; the recovery record is in `recovery`.
    ImportRecovery,
}
