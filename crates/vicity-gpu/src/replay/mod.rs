//! One frame's host D3D12 work captured to files and run again outside the
//! game, to see what it costs the card and to compare it across changes
//! without starting the game.
//!
//! [`record`] hooks the host device's D3D12 objects (`hook`) and keeps what
//! a frame needs; `snap` writes one frame down; `play` (feature `replay`)
//! runs it. `wire` is what a capture holds and how its files are read,
//! `pso` pipeline descriptions, `states` the states and layouts textures
//! are in, `gpu` helpers.
//!
//! Ported from a fork of this layer (GPL-3.0-or-later), its frame recorder
//! and replayer; extended for what this layer sends (enhanced barriers,
//! textures made in a layout, lists made closed, depth bias). Capture is off
//! unless `VICITY_FRAME_CAPTURE` is set: then nothing is hooked, and the only
//! cost is one check at the device's creation and one at each present.
//!
//! A capture holds the game's data (its textures, buffers and shaders). It
//! is written only under the install's `logs\frame-captures` folder, in
//! files named `*.jxcap` (pictures `*.jxcap.png`), which `.gitignore` and the
//! launcher's log bundle leave out.

mod gpu;
mod hook;
#[cfg(feature = "replay")]
pub mod play;
mod pso;
pub mod record;
mod snap;
// What only the replayer reads of it is unused without it.
#[cfg_attr(not(feature = "replay"), allow(dead_code))]
mod states;
pub mod wire;
