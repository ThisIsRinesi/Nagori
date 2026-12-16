//! Explicit, separate discovery/chapter repository. No default path, activity
//! connection, service or implicit reconciliation. The CLI adapter is separate.
mod backup;
mod model;
mod repository;
mod schema;
mod source;

pub use backup::{RestoreOutcome, restore};
pub use model::*;
pub use repository::{Reader, Writer};
pub use schema::SCHEMA_VERSION;
pub use source::*;

/// Reserved metadata family: one bounded activity-source binding per repository.
pub const SOURCE_WITNESS_FAMILY: &str = "curious-source-witness";
pub(crate) const HISTORY_WITNESS_FAMILY: &str = "curious-history-witness";

pub const MAX_REQUEST_BYTES: usize = 1_048_576;
pub const MAX_PAGE_SIZE: usize = 100;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryError {
    Conflict,
    IdempotencyConflict,
    NotFound,
    ForeignStore,
    IncompatibleSchema,
    BackupDeadline,
    RecoveryRequired,
}
impl std::fmt::Display for RepositoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for RepositoryError {}
#[cfg(test)]
mod tests;
