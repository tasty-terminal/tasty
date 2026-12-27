//! `tasty clipboard` subcommand 정의.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum ClipboardCommands {
    /// Write text to the local clipboard.
    ///
    /// Output: JSON object; the result is in `ok`.
    SetText {
        /// Text to write to the clipboard.
        text: String,
    },
}
