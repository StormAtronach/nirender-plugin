//! The player's methods by concern, as further `impl Player` blocks (the struct stays in
//! lib.rs).

mod draws;
mod feed;
mod frame;
mod held;
mod items;
#[cfg(test)]
mod moving_tests;
pub(crate) use items::{LATE_BEFORE, SOFT_DEPTH};
mod report;
mod split;
mod tiles;
mod water_plane;

pub(crate) use draws::ParticleAnswers;
pub(crate) use frame::Viewport;
pub(crate) use held::{HeldGeometry, HeldPlace};
pub(crate) use tiles::{TileCopy, TileLoss, TileRead};
pub(crate) use water_plane::{SplitSlot, WaterPlaneState, SPLIT_FAR};
