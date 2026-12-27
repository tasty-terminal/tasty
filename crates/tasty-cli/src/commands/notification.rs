use clap::Subcommand;

#[derive(Subcommand)]
pub enum NotificationCommands {
    /// Count unread notifications by level across all windows
    ///
    /// Output: JSON object with the counts in `error`, `warning`, `info` and
    /// `total`.
    Counts {
        /// Filter by source workspace ID, including closed workspaces
        #[arg(long)]
        workspace: Option<u32>,
    },
    /// Mark notifications read
    ///
    /// Output: JSON object; the result is in `read`.
    Read {
        /// Notification ID from list notifications
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<u64>,
        /// Acknowledge every notification in the selected scope
        #[arg(long)]
        all: bool,
        /// Filter by source workspace ID, including closed workspaces
        #[arg(long)]
        workspace: Option<u32>,
    },
}
