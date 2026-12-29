use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable machine-readable error codes.
///
/// The numeric ranges are part of the public contract:
/// - `TF-E1xxx` input / validation
/// - `TF-E2xxx` capability
/// - `TF-E3xxx` execution
/// - `TF-E4xxx` storage / replay
/// - `TF-E5xxx` internal
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    /// Bad CLI usage or missing argument.
    Usage,
    /// Scenario failed schema or semantic validation.
    Validation,
    /// A referenced scenario or run does not exist.
    NotFound,
    /// The selected runtime adapter does not support a required capability.
    UnsupportedCapability,
    /// The test command or scenario exceeded its timeout.
    Timeout,
    /// Spawning or supervising a test process failed.
    Process,
    /// Filesystem or serialization failure.
    Io,
    /// Replay did not reproduce the recorded event sequence.
    ReplayMismatch,
    /// An invariant of the engine itself was violated.
    Internal,
}

impl ErrorCode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::Usage => "TF-E1001",
            ErrorCode::Validation => "TF-E1002",
            ErrorCode::NotFound => "TF-E1003",
            ErrorCode::UnsupportedCapability => "TF-E2001",
            ErrorCode::Timeout => "TF-E3001",
            ErrorCode::Process => "TF-E3002",
            ErrorCode::Io => "TF-E4001",
            ErrorCode::ReplayMismatch => "TF-E4002",
            ErrorCode::Internal => "TF-E5001",
        }
    }

    /// Process exit code associated with this error class.
    ///
    /// Exit code `1` is reserved for "tests ran and something failed".
    pub const fn exit_code(&self) -> i32 {
        match self {
            ErrorCode::Usage | ErrorCode::Validation | ErrorCode::NotFound => 2,
            ErrorCode::UnsupportedCapability => 3,
            ErrorCode::Timeout => 4,
            ErrorCode::Process
            | ErrorCode::Io
            | ErrorCode::ReplayMismatch
            | ErrorCode::Internal => 5,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error)]
#[error("[{code}] {message}")]
pub struct TimeFaultError {
    pub code: ErrorCode,
    pub message: String,
    /// Optional JSON-pointer-like location inside a scenario document.
    pub path: Option<String>,
}

impl TimeFaultError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: None,
        }
    }

    pub fn at(code: ErrorCode, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: Some(path.into()),
        }
    }

    pub fn validation(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::at(ErrorCode::Validation, path, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::UnsupportedCapability, message)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Io, message)
    }

    pub fn exit_code(&self) -> i32 {
        self.code.exit_code()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "code": self.code.as_str(),
            "message": self.message,
            "path": self.path,
        })
    }
}

pub type Result<T> = std::result::Result<T, TimeFaultError>;
