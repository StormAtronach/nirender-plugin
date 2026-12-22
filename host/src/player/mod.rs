//! The player's methods by concern, as further `impl Player` blocks (the struct stays in
//! lib.rs).

mod draws;
mod feed;
mod frame;
mod held;
mod items;
pub(crate) use items::LATE_BEFORE;
mod report;
mod split;
mod tiles;

pub(crate) use draws::ParticleAnswers;
pub(crate) use frame::Viewport;
pub(crate) use held::{HeldGeometry, HeldPlace};
pub(crate) use tiles::{TileLoss, TileRead};
