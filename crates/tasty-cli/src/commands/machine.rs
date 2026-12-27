//! `tasty tool machine ...` — 머신 목록의 **clap 선언**.
//!
//! 실행은 [`crate::local::machine`] 이 한다(로컬 파일과 그 머신으로의 접속, 이 Tasty 의 IPC 미경유).

use clap::Subcommand;

#[derive(Subcommand)]
pub enum MachineCommands {
    /// Register a machine under a name: another machine through a saved tasty-attach profile, or this machine itself with `--this`
    ///
    /// Output: text, one line.
    Add {
        /// Name for the machine: 1-64 characters of lowercase letters, digits, '_' and '-'
        name: String,
        /// Name of the tasty-attach profile used to reach the machine
        #[arg(long)]
        profile: Option<String>,
        /// Register this machine itself, so that requests sent to the list can also come here. No profile is used
        #[arg(long, conflicts_with = "profile")]
        this: bool,
    },
    /// Print the registered machines as JSON
    ///
    /// Output: JSON array; each item has its name in `name`.
    List,
    /// Remove a machine from the list. The profile is kept
    ///
    /// Output: text, one line.
    Remove {
        /// Name of the machine to remove
        name: String,
    },
    /// Connect to each machine and print its budget limit and current use as JSON
    ///
    /// Output: JSON array; each item has its name in `name`.
    Status {
        /// Name of one machine to ask (default: every registered machine)
        name: Option<String>,
    },
}
