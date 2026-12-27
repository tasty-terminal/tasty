//! `tasty tool passkey ...` — Passkey(자격증명) CRUD 의 **clap 선언**.
//!
//! 실행은 [`crate::local::passkey`] 가 한다(로컬 파일, IPC 미경유).

use clap::Subcommand;

#[derive(Subcommand)]
pub enum PasskeyCommands {
    /// Add or replace a passkey. Use either `--path <file>` (reference a file)
    /// or `--inline` (enter a secret).
    ///
    /// Output: text, one line.
    Add {
        /// Unique identifier that profiles reference. Only alphanumerics, '-'
        /// and '_' are allowed.
        #[arg(long)]
        name: String,
        /// path kind: path to an existing key file owned by the user (`-i`).
        /// Mutually exclusive with `--inline`.
        #[arg(long)]
        path: Option<String>,
        /// inline kind: store the secret in a file (0600 on Unix). The value comes
        /// from `--value` or stdin.
        #[arg(long)]
        inline: bool,
        /// Inline value (read from stdin if omitted). Used together with
        /// `--inline`.
        #[arg(long)]
        value: Option<String>,
    },
    /// List saved passkeys (name and kind only; values are never shown).
    ///
    /// Output: table by default; with `--json`, JSON array; each item has its
    /// name in `name`.
    List {
        /// Print as JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Show one passkey's name and kind (the value is never shown).
    ///
    /// Output: text by default, one line per field. With `--json`, JSON object;
    /// the name is in `name`.
    Show {
        /// Passkey name to show.
        #[arg(long)]
        name: String,
        /// Print as JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Remove a passkey (for the inline kind, the managed file is deleted too).
    ///
    /// Output: text, one line.
    Remove {
        /// Passkey name to remove.
        #[arg(long)]
        name: String,
    },
}
