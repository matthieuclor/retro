mod emulator;
#[cfg(target_arch = "wasm32")]
mod exports;
mod input;

pub use emulator::{Emulator, Status};
pub use input::controller;
