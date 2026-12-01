//! Pure, host-free, `wasm32-unknown-unknown`-portable data models and planning
//! engines for OpenLogi's native Workspaces & Window Management feature.
//!
//! Every wire-eligible type in this crate avoids `skip_serializing_if`,
//! `untagged`, `flatten`, and internal serde tags so positional bincode IPC
//! frames remain deterministic.

#![deny(missing_docs)]

pub mod arrange;
pub mod canvas_tools;
pub mod display_map;
pub mod layout;
pub mod legacy_import;
pub mod mcp;
pub mod menu;
pub mod model;
pub mod placement;
pub mod profile;
pub mod recording;
pub mod restore;
pub mod rules;
pub mod shortcut;
pub mod spaces;
pub mod stage_manager;
pub mod studio_map;
pub mod virtual_ws;
pub mod wire;

#[cfg(test)]
mod tests;
