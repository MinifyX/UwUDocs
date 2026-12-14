//! The UwUDocs client core: everything an app needs to talk to a UwUDocs server, without UI.
//! The desktop app (GPUI) and the mobile apps (Slint) share it.

#[cfg(feature = "http")]
mod client;
pub mod wire;

#[cfg(feature = "http")]
pub use client::{Client, Document, Error};
