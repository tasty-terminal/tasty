//! `tasty surface-meta` subcommand 정의.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum SurfaceMetaCommands {
    /// Set a metadata key-value pair on a surface
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    Set {
        /// Key name
        #[arg(long)]
        key: String,
        /// Value
        #[arg(long)]
        value: String,
        /// Surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
    },
    /// Get a metadata value by key
    ///
    /// Output: JSON object; the value is in `value`.
    Get {
        /// Key name
        #[arg(long)]
        key: String,
        /// Surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
    },
    /// Remove a metadata key
    ///
    /// Output: JSON object; the result is in `ok` and the surface ID in
    /// `surface_id`.
    Unset {
        /// Key name
        #[arg(long)]
        key: String,
        /// Surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
    },
    /// List all metadata for a surface
    ///
    /// Output: JSON object; the keys and values are in `data`.
    List {
        /// Surface ID (default: $TASTY_SURFACE_ID, the calling surface)
        #[arg(long)]
        surface: Option<u32>,
    },
}

// ── Shared argument introspection ──
