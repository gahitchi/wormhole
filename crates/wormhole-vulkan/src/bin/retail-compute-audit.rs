// SPDX-License-Identifier: GPL-3.0-only
// This command never creates a GPU device, executes a shader or writes an input.
use std::path::Path;
fn main(){
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if args.len()!=2{
        eprintln!("usage: retail-compute-audit ABSOLUTE_PACKAGE ABSOLUTE_BINDING_MANIFEST | --raster ABSOLUTE_RASTER_PACKAGE");
        std::process::exit(2);
    }
    let report=if args[0]=="--raster"{
        wormhole_vulkan::audit_raster_inventory(Path::new(&args[1]))
    }else{
        wormhole_vulkan::audit_compute_inventory(Path::new(&args[0]),Path::new(&args[1]))
    };
    match report{
        Ok(report)=>println!("{}",serde_json::to_string_pretty(&report).expect("serializable inventory")),
        Err(_)=>{
            // Parser errors can include local path details. Keep stdout free
            // of partial reports and stderr free of private paths/assets.
            eprintln!("compute inventory rejected: check package, manifest and exact input identities");
            std::process::exit(1);
        }
    }
}
