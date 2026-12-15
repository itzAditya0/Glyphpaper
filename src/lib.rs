//! Glyphpaper's renderer and media, shared by the menu-bar app (main.rs) and the screen
//! saver (saver.rs, linked into Glyphpaper.saver as a static library).
#![deny(unsafe_code)]

pub mod atlas;
pub mod gpu;
pub mod look;
pub mod media;
pub mod platform;
pub mod saver;
pub mod store;
