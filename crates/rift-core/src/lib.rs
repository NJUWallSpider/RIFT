//! The original LP/MILP model, independently checked solutions, and solve state.

pub mod bounds;
pub mod claim;
pub mod controller;
pub mod event;
pub mod model;
pub mod mps;
pub mod protocol;
pub mod result;
pub mod solution;
pub mod state;
pub mod verifier;

mod arithmetic;
mod identity;

pub use identity::{ArtifactId, ClaimId, EventId, ModelId, SessionId};

pub const SCHEMA_VERSION: u32 = 1;
