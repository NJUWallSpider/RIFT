//! The original LP/MILP model, independently checked solutions, and solve state.

pub mod bounds;
pub mod claim;
pub mod controller;
pub mod dependencies;
pub mod display;
pub mod event;
pub mod miplib;
pub mod proof;
pub mod protocol;
pub mod result;
pub mod state;

mod identity;

pub use identity::{ArtifactId, ClaimId, EventId, ModelId, SessionId};

pub const SCHEMA_VERSION: u32 = 3;
