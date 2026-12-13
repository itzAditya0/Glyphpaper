//! Everything OS-specific lives under `platform/`. The rest of the crate is portable and
//! `unsafe`-free (`#![deny(unsafe_code)]` in main.rs; only these files opt back in).
//!
//! Each OS module exposes the same plain functions (no trait: one implementation per build).
//! A future `linux.rs` / `windows.rs` would add a `cfg` line here and nothing else changes.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_media;

#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "macos")]
pub use macos_media::*;
