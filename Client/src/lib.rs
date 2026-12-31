//! ForceCraft clean-room client core.
//!
//! The `fcc` binary and the GUI both build on these modules: framing, transport,
//! trust/tickets, password mangling, and one-shot command sessions.

pub mod charset;
pub mod config;
pub mod connection;
pub mod depot;
#[path = "../../shared/dvcs.rs"]
pub mod dvcs;
pub mod dvcs_client;
pub mod file_status;
#[path = "../../shared/linediff.rs"]
pub mod linediff;
pub mod mangle;
mod merge;
pub mod net;
pub mod output;
pub mod protocol;
pub mod query;
pub mod session;
pub mod stream;
pub mod ui;
pub mod utils;
pub mod workspace;

/// Seconds since the Unix epoch, used by protocol follow-ups.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
