//! StageCraft's document model and command engine.
//!
//! Everything that changes a document goes through [`Engine::execute`] with a command
//! name and JSON arguments. The UI, the control channel and MCP all use that one door.

pub mod array;
pub mod asset;
pub mod catalog;
pub mod command;
pub mod commands;
pub mod engine;
pub mod file;
pub mod fixture_type;
pub mod geom;
pub mod lift;
pub mod load;
pub mod model;
pub mod model_file;
pub mod mounting;
pub mod mounts;
pub mod mvr;
pub mod patch;
pub mod power;
pub mod props;
pub mod roof;
pub mod share;
pub mod sheet;
pub mod sketch;
pub mod sling;
pub mod stair;
pub mod units;
pub mod wall;

pub use command::{CmdError, CmdResult, CommandInfo, Kind, Registry, registry};
pub use engine::{Engine, JournalEntry};
pub use model::{Document, Id, Layer, Object, ObjectKind, Placement, Tag};
