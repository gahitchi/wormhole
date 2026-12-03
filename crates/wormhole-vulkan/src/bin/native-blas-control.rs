// SPDX-License-Identifier: GPL-3.0-only
fn main(){if let Err(e)=wormhole_vulkan::host::native_blas_control(){eprintln!("V07 NATIVE BLAS FAIL: {e}");std::process::exit(1);}}
