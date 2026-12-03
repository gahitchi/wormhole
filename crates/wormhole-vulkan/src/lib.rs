// SPDX-License-Identifier: GPL-3.0-only
//! Backend-neutral foundation. The wire ABI is a test contract, not the Xbox ABI.
extern crate self as wormhole_vulkan;
mod gpu;
mod recycle_gpu;
pub mod host;
pub mod provider;
mod persistent;
mod raytrace;
mod programs;
mod retail_compute;
pub mod containers;
pub mod rootsig;
mod presentation;
pub mod memory;
pub mod suballoc;
pub mod placement;
pub mod recycle;
pub mod shader;
pub mod runtime;
pub mod heap_bridge;
pub mod descriptor;
pub mod retail_descriptor;
pub mod retail_vk_descriptor;
pub mod commands;
pub mod texture;
pub mod xg;
mod retail_format;
pub type Result<T> = std::result::Result<T, String>;
