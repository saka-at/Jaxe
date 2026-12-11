//! Shared plumbing for every ViCity crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`switches`]: the switches' names, `VICITY_<NAME>` and the older `JAXE_<NAME>`.
//! * [`renamed`]: the names from before the rename to ViCity, and taking over what an install or a player's
//!   folder still has under them.

pub mod config;
pub mod i18n;
pub mod logging;
pub mod pad;
pub mod policy;
pub mod renamed;
pub mod switches;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};
