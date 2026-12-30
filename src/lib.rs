//! ok_doa2_converter: Dead or Alive 2 Hardcore (PS2, USA SLUS-20071 or Japan SLPS-25026) for OpenKumite. `pack`
//! writes the pack the engine plays (`pack::convert`); the other modules are doa2conv's, as the user wrote them
//! (rustfmt skips them; their indexing of the disc's data panics on a bad disc, which `pack::convert` turns into an
//! error).

pub mod effects;
pub mod gameplay;
pub mod hud;
pub mod pack;
pub mod sound;
mod storage;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod audio;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod character;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod convert;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod gltf;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod gs;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod ico;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod iso;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod motion;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod psp;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod rom;
#[rustfmt::skip]
#[allow(dead_code, clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
pub mod tex;
