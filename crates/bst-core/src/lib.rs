//! Shared types for BSTweaker Reborn.
//!
//! Mirrors `BST.VirtualMachines` of BSTweaker 6.9.2 (see `re/docs/01-architecture.md`).

pub mod emulator;
pub mod vm;

pub use emulator::Emulator;
pub use vm::{AdbState, DevicePropertyKey, DevicePropertyState, SharedFolder, VmCreateParam};
