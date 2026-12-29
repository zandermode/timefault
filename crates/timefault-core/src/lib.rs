//! Core shared types for TimeFault.
//!
//! TimeFault treats time as a testable dimension. This crate defines the
//! vocabulary shared by every other crate: error codes, capabilities and
//! the capability matrix that adapters must declare honestly.

pub mod capability;
pub mod error;
pub mod version;

pub use capability::{Capability, CapabilityMatrix, CapabilityStatus, ClockDomain};
pub use error::{ErrorCode, Result, TimeFaultError};
pub use version::{SCHEMA_VERSION, TOOL_NAME, VERSION};
