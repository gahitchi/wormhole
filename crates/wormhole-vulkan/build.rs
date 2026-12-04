// SPDX-License-Identifier: GPL-3.0-only
// Generate Rust definitions from the same table consumed directly by C.
fn main(){
    let path=std::path::Path::new("../../guest/retail-formats.def");
    println!("cargo:rerun-if-changed={}",path.display());
    let source=std::fs::read_to_string(path).expect("canonical format registry");
    let mut all=Vec::new();let mut execution=Vec::new();let mut ids=std::collections::BTreeSet::new();let mut previous=None;
    for line in source.lines().map(str::trim).filter(|l|!l.is_empty()&&!l.starts_with("//")){
        let fields:Vec<_>=line.strip_prefix("WH_FORMAT(").and_then(|l|l.strip_suffix(')')).expect("format row").split(',').map(str::trim).collect();
        assert_eq!(fields.len(),10);
        let id=fields[0].parse::<u32>().unwrap();assert!(ids.insert(id),"duplicate DXGI format");
        assert!(previous.is_none_or(|p|p<id),"format registry must be sorted");previous=Some(id);
        let bytes=fields[2].parse::<u32>().unwrap();assert!(matches!(bytes,1|2|4|8|16));
        assert!((1..=511).contains(&fields[3].parse::<u32>().unwrap()));
        assert!((1..=4).contains(&fields[4].parse::<u32>().unwrap()));
        for field in &fields[5..]{assert!(matches!(*field,"0"|"1"));}
        assert!(fields[5]!="1"||fields[6]=="1");
        let typed=format!("Typed{{dxgi:{},vk:vk::Format::{},bytes:{}}}",fields[0],fields[1],fields[2]);
        let flag=|i:usize|fields[i]=="1";
        all.push(format!("FormatInfo{{typed:{typed},gfx:{},components:{},xg:{},general:{},float_clear:{},xg_storage:{}}}",fields[3],fields[4],flag(6),flag(7),flag(8),flag(9)));
        if flag(5){execution.push(typed);}
    }
    let generated=format!("pub(crate) const ALL_FORMATS:[FormatInfo;{}]=[{}];\npub(crate) const FORMATS:[Typed;{}]=[{}];\n",all.len(),all.join(",\n"),execution.len(),execution.join(",\n"));
    std::fs::write(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("retail_formats.rs"),generated).unwrap();
}
