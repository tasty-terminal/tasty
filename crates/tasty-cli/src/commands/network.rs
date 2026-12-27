//! `tasty tool network ...` — 네트워크 노드의 **clap 선언**.
//!
//! 역할과 라벨, 소속, 그래프 조회는 단발 IPC 다. `configure` 와 `labels refresh` 는
//! [`crate::local::network`] 가 호스트에 일을 시작시키고 끝날 때까지 진행 상태를 읽는다.

use clap::{Subcommand, ValueEnum};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NetworkRoleArg {
    Master,
    Hub,
    Leaf,
}

impl NetworkRoleArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Hub => "hub",
            Self::Leaf => "leaf",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NetworkSwitchArg {
    On,
    Off,
}

#[derive(Subcommand)]
pub enum NetworkCommands {
    /// Print this machine's network role, or set it when a role is given
    ///
    /// Output: JSON object; the role is in `role`.
    Role {
        /// Role to set: `master` starts configures, keeps the graph and picks the machine for each network task, `hub` has machines below it, `leaf` only answers
        #[arg(value_enum)]
        role: Option<NetworkRoleArg>,
    },
    /// Print this machine's labels, or replace them with `set`
    ///
    /// Output: JSON object; the list is in `labels`.
    Labels {
        #[command(subcommand)]
        command: Option<NetworkLabelsCommands>,
    },
    /// Master only: send a configure request to every machine on the machine list, wait for the answers and store the graph. Prints the result as JSON
    ///
    /// Output: JSON object; the state is in `state` and the configure ID in
    /// `config_id`.
    Configure {
        /// Seconds to wait for the answers (default: 10)
        #[arg(long)]
        timeout: Option<u64>,
        /// Size limit of one configure answer in bytes, from 65536 to 1048576 (default: 1048576). A configure with an answer over the limit fails
        #[arg(long)]
        max_response: Option<u64>,
        /// Configure again only what is below this node: the device ID of a connected node, as shown by `tool network show`
        #[arg(long)]
        under: Option<String>,
    },
    /// Print this machine's membership as JSON: the master of its network, the node above it and its depth. `null` when it belongs to no network. `leave` drops it
    ///
    /// Output: JSON object; the membership is in `membership`, `null` when there
    /// is none.
    Membership {
        #[command(subcommand)]
        command: Option<NetworkMembershipCommands>,
    },
    /// Print the device IDs of the masters this machine refuses to join, or change them with `add` and `remove`
    ///
    /// Output: JSON object; the list is in `reject_masters`.
    Reject {
        #[command(subcommand)]
        command: Option<NetworkRejectCommands>,
    },
    /// Print whether this machine declines new work from its network, or turn that `on` or `off`. While it is on, the master gives this machine nothing new, whichever master it is. Work it already took runs to its end, and the machine stays in the network. Always off when Tasty starts. To refuse one master for good, use `reject`
    ///
    /// Output: JSON object; the state is in `decline_new`.
    DeclineNew {
        /// `on` declines new work, `off` takes it again. The state is printed when left out
        #[arg(value_enum)]
        state: Option<NetworkSwitchArg>,
    },
    /// Print what this node still has to send up as JSON: each item with how often and when it was carried in a pull answer, and when the node above last pulled. On a master, also the items it received. A handed-over submission shows its `name` and `request_key` instead of its definition and inputs. A record of a local run is shortened in the same way. `run-local` takes a submission off the list and runs it on this machine
    ///
    /// Output: JSON object; the list is in `items`. The origin and number that
    /// name a submission are in `origin` and `seq`.
    Pending {
        #[command(subcommand)]
        command: Option<NetworkPendingCommands>,
    },
    /// Print the workflows this machine handed over to the network as JSON, with the last answer of the master. With an item, also ask the master for its state and result. The answer comes with later pulls, so run the command again after `expected_at_ms`
    ///
    /// Output: JSON object; the list is in `items`. With an item, the object is
    /// that submission itself.
    HandedOver {
        /// Number (`seq`) of the item, as shown by `tool network handed-over`
        item: Option<u64>,
    },
    /// Send the record of a finished run that `tool network pending run-local` started up to the master, which then shows it as a finished run. A workflow with `"local": true` is refused
    ///
    /// Output: JSON object; the run ID is in `run_id`.
    RecordAdd {
        /// ID of the finished workflow run on this machine
        run: String,
    },
    /// Master only: print the device IDs left out of every configure, or change them with `add` and `remove`
    ///
    /// Output: JSON object; the list is in `exclude`.
    Exclude {
        #[command(subcommand)]
        command: Option<NetworkExcludeCommands>,
    },
    /// Master only: print the stored graph as JSON
    ///
    /// Output: JSON object; the list is in `nodes`.
    Show {
        /// Print the map of the last configure that failed
        #[arg(long)]
        failed: bool,
    },
}

#[derive(Subcommand)]
pub enum NetworkPendingCommands {
    /// Take a submission that was never sent up off the list and run it on this machine. It then never goes to a network. The workflow was not written for this machine, so it may be refused or fail. A submission that was already sent up, or that came from a node below, is refused
    ///
    /// Output: JSON object; the origin and number that name a submission are in
    /// `origin` and `seq`.
    RunLocal {
        /// Number (`seq`) of the submission, as shown by `tool network pending`
        item: u64,
        /// Device ID of the node the item came from (`origin`). This machine when left out
        #[arg(long)]
        origin: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum NetworkExcludeCommands {
    /// Print the exclude list
    ///
    /// Output: JSON object; the list is in `exclude`.
    List,
    /// Add a device ID to the exclude list. No configure request goes to that machine, and nothing below it is explored through it
    ///
    /// Output: JSON object; the list is in `exclude`.
    Add {
        /// Device ID, as shown by `tool network show`
        device_id: String,
    },
    /// Remove a device ID from the exclude list
    ///
    /// Output: JSON object; the list is in `exclude`.
    Remove {
        /// Device ID to remove
        device_id: String,
    },
}

#[derive(Subcommand)]
pub enum NetworkMembershipCommands {
    /// Leave the network this machine belongs to: drop the membership and release the nodes below it. The master learns it on its next pull. Prints the result as JSON
    ///
    /// Output: JSON object; the result is in `left`.
    Leave,
}

#[derive(Subcommand)]
pub enum NetworkRejectCommands {
    /// Print the reject list
    ///
    /// Output: JSON object; the list is in `reject_masters`.
    List,
    /// Add the device ID of a master to the reject list. This machine answers its configure requests with a refusal, and leaves its network when it belongs to it
    ///
    /// Output: JSON object; the list is in `reject_masters`.
    Add {
        /// Device ID of the master, as shown by `tool network membership`
        device_id: String,
    },
    /// Remove a device ID from the reject list. The machine joins again on the next configure of that master
    ///
    /// Output: JSON object; the list is in `reject_masters`.
    Remove {
        /// Device ID to remove
        device_id: String,
    },
}

#[derive(Subcommand)]
pub enum NetworkLabelsCommands {
    /// Replace this machine's labels with the given ones. No label clears them
    ///
    /// Output: JSON object; the list is in `labels`.
    Set {
        /// Labels: lowercase letters, digits, '_', '-' and '.', 1-64 characters each
        labels: Vec<String>,
    },
    /// Master only: ask the nodes for their labels again and write them on the graph. Prints the result as JSON
    ///
    /// Output: JSON object; the state is in `state`.
    Refresh {
        /// Device ID of the node to ask. Every connected node when left out
        node: Option<String>,
    },
}
