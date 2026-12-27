//! `tasty preset ...` subcommand 정의.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum PresetCommands {
    /// List presets of a given kind.
    ///
    /// Output: JSON object; the names are in `presets`.
    List {
        /// "workspace" | "tab" | "pane"
        #[arg(long)]
        kind: String,
    },
    /// Show a preset's JSON.
    ///
    /// Output: JSON object; the preset itself is in `data`.
    Get {
        /// Preset kind: workspace | tab | pane.
        #[arg(long)]
        kind: String,
        /// Preset name to show.
        #[arg(long)]
        name: String,
    },
    /// Save a preset from a JSON file ("-" reads stdin).
    ///
    /// Output: JSON object; the name is in `name`.
    Save {
        /// Preset kind: workspace | tab | pane.
        #[arg(long)]
        kind: String,
        /// Preset name to write.
        #[arg(long)]
        name: String,
        /// Path to JSON file. "-" reads stdin.
        #[arg(long)]
        file: String,
        /// Allow overwriting existing preset.
        #[arg(long, default_value_t = false)]
        overwrite: bool,
    },
    /// Delete a preset.
    ///
    /// Output: JSON object; the result is in `deleted`.
    Delete {
        /// Preset kind: workspace | tab | pane.
        #[arg(long)]
        kind: String,
        /// Preset name to delete.
        #[arg(long)]
        name: String,
    },
    /// Rename a preset.
    ///
    /// Output: JSON object; the result is in `renamed`.
    Rename {
        /// Preset kind: workspace | tab | pane.
        #[arg(long)]
        kind: String,
        /// Existing preset name.
        #[arg(long)]
        from: String,
        /// New preset name.
        #[arg(long)]
        to: String,
    },
    /// Capture current workspace / tab / pane into a preset.
    ///
    /// Output: JSON object; the name is in `name`.
    Capture {
        /// Preset kind: workspace | tab | pane. Decides what `--source-id` names.
        #[arg(long)]
        kind: String,
        /// Source ID — workspace_id (kind=workspace), tab_id (kind=tab), or pane_id (kind=pane).
        /// Required; CLI is focus-independent.
        #[arg(long)]
        source_id: u32,
        /// Preset name. Omit → auto-generated unique name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Apply a preset. Focus is not changed (focus-independent CLI).
    ///
    /// Output: JSON object; the created item's ID is in `workspace_id`, `tab_id`
    /// or `pane_id`, by kind.
    Apply {
        /// Preset kind: workspace | tab | pane.
        #[arg(long)]
        kind: String,
        /// Preset name to apply.
        #[arg(long)]
        name: String,
        /// For kind=tab: target pane ID.
        #[arg(long)]
        target_pane: Option<u32>,
        /// For kind=pane: target workspace ID.
        #[arg(long)]
        target_workspace: Option<u32>,
    },
}
