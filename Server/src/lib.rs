//! ForceCraft server library.
//!
//! The `forcecraft` server binary and the companion proxy/broker binaries all
//! use the same clean-room wire framing from [`protocol`]. Keeping the framing
//! implementation in one library target prevents the proxies from drifting from
//! the server's understanding of the protocol.

pub mod auditchain;
pub mod auditship;
pub mod blobtransfer;
pub mod broker;
pub mod cache;
pub mod charset;
pub mod datetime;
#[path = "../../shared/dvcs.rs"]
pub mod dvcs;
pub mod dvcs_transfer;
pub mod ldap;
pub mod limits;
#[path = "../../shared/linediff.rs"]
pub mod linediff;
pub mod merge;
pub mod protocol;
pub mod proxy;
pub mod relay;
pub mod repl;
pub mod tls_revocation;

/// Write a diagnostic line without panicking when stderr is a closed pipe.
/// Long-running daemons may be started with their original stderr pipe gone;
/// a logging failure must never tear down a connection thread.
#[macro_export]
macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}
