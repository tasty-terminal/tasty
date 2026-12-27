use clap::Subcommand;

/// `tasty memory cache ...` subcommands.
#[derive(Subcommand)]
pub enum MemoryCacheCommands {
    /// Store a value with required TTL (seconds).
    ///
    /// Output: JSON object; the result is in `ok` and the version in `version`.
    Put {
        /// Workspace id that owns the cache entry.
        #[arg(long)]
        workspace: u32,
        /// Cache key.
        #[arg(long)]
        key: String,
        /// Value. Treated as JSON if it parses, otherwise plain text. `@path` reads from file.
        #[arg(long)]
        value: Option<String>,
        /// Base64-encoded binary payload.
        #[arg(long)]
        value_b64: Option<String>,
        /// Force content type.
        #[arg(long)]
        content_type: Option<String>,
        /// TTL in seconds (required, > 0).
        #[arg(long)]
        ttl: u64,
    },
    /// Read a cached entry (returns null if missing/expired).
    ///
    /// Output: JSON object, or `null` when there is none; the value is in
    /// `value`.
    Get {
        /// Workspace id that owns the cache entry.
        #[arg(long)]
        workspace: u32,
        /// Cache key.
        #[arg(long)]
        key: String,
    },
    /// Remove a single cached entry (idempotent).
    ///
    /// Output: JSON object; the result is in `ok`.
    Invalidate {
        /// Workspace id that owns the cache entry.
        #[arg(long)]
        workspace: u32,
        /// Cache key.
        #[arg(long)]
        key: String,
    },
    /// Remove all cached entries in the workspace.
    ///
    /// Output: JSON object; the number of entries removed is in `removed`.
    Clear {
        /// Workspace id that owns the cache entry.
        #[arg(long)]
        workspace: u32,
    },
    /// List cached keys in the workspace.
    ///
    /// Output: JSON object; the keys are in `keys`.
    List {
        /// Workspace id that owns the cache entry.
        #[arg(long)]
        workspace: u32,
    },
}
