//! DNS providers implement a normalized snapshot protocol. Only fresh remote
//! records, never browser-supplied metadata, can be passed to a provider.
pub mod accounts;
mod providers;
pub mod records;
pub mod registration;
mod service;
mod transport;
mod types;
mod vault;

pub use providers::{provider, providers};
pub use service::{RecordPage, Report, Service, change, read, start_watch};
pub use transport::Client;
pub use types::*;
