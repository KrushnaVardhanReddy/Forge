use crate::Capability;
use thiserror::Error;

/// Errors returned by `brick-core` and `brick-sdk` operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BrickError {
    #[error("permission denied for brick '{brick_id}': missing capability '{capability}'")]
    PermissionDenied {
        brick_id: String,
        capability: Capability,
    },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("already exists: {0}")]
    AlreadyExists(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("invalid UTF-8 boundary at byte offset {offset}")]
    InvalidUtf8Boundary { offset: usize },

    #[error("event loop depth limit exceeded (max depth: {max_depth})")]
    EventLoopLimitExceeded { max_depth: usize },

    #[error("invalid brick manifest: {0}")]
    InvalidManifest(String),

    #[error("internal error: {0}")]
    Internal(String),
}
