#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only compact XMem saved physical pages; keep guest semantics."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

P = "runtime/xmem/src/physical_pages.rs"
V = "runtime/xmem/src/physical_pages/private_views.rs"
B = "runtime/xmem/src/physical_pages/backing.rs"
S = "runtime/xmem/src/physical_pages/saved_page.rs"

def prepare(engine):
    old={}
    for path in (P,V,B):
        src=engine/path
        if not src.is_file() or src.is_symlink():
            raise ValueError(f"expected regular source {path}")
        old[path]=src.read_bytes().decode()
    if (engine/S).exists() or (engine/S).is_symlink():
        raise ValueError("saved page module already exists")
    old[S]=None
    p=old[P]
    p=replace(p,"mod private_views;\n","mod private_views;\nmod saved_page;\nuse saved_page::SavedPage;\n")
    p=replace(p,"    saved: Vec<u8>,","    saved: SavedPage,")
    p=replace(p,"                    saved: Vec::new(),","                    saved: SavedPage::default(),")
    p=replace(p,"ptr::copy_nonoverlapping(page.saved.as_ptr(), at as *mut u8, PAGE);",
              "page.saved.restore(at as *mut u8);")
    if p.count("page.saved = Vec::new();")!=2:
        raise ValueError("unexpected physical-page reset count")
    p=p.replace("page.saved = Vec::new();","page.saved = SavedPage::default();")
    p=replace(p,'''            if page.saved.is_empty() {
                page.saved
                    .try_reserve_exact(PAGE)
                    .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
                page.saved.resize(PAGE, 0);
            }''',
              '''            let saved = page.saved.dense_mut().map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;''')
    p=replace(p,"                    page.saved.as_mut_ptr().cast(),",
              "                    saved.as_mut_ptr().cast(),")
    p=replace(p,'''                return Err(unsafe { GetLastError() });
            }
        }
        for at in (address..address + bytes).step_by(PAGE) {''',
              '''                return Err(unsafe { GetLastError() });
            }
            page.saved.compact();
        }
        for at in (address..address + bytes).step_by(PAGE) {''')
    p=replace(p,'''            unsafe { ptr::copy_nonoverlapping(src, page.saved.as_mut_ptr().add(within), chunk) };''',
              '''            let saved = match page.saved.dense_mut() {
                Ok(saved) => saved,
                Err(_) => return failure(ERROR_NOT_ENOUGH_MEMORY),
            };
            unsafe { ptr::copy_nonoverlapping(src, saved.as_mut_ptr().add(within), chunk) };''')
    v=replace(old[V],"use super::{PAGE, POOL, Pool, PrivateSpan, shared_pages};",
              "use super::{PAGE, POOL, Pool, PrivateSpan, SavedPage, shared_pages};")
    v=replace(v,"unsafe { ptr::copy_nonoverlapping(page.saved.as_ptr(), dst, PAGE) };","unsafe { page.saved.restore(dst) };")
    v=replace(v,"page.saved = saved;","page.saved = SavedPage::from_dense(saved);")
    if v.count("page.saved = Vec::new();")!=4:
        raise ValueError("unexpected private-view reset count")
    v=v.replace("page.saved = Vec::new();","page.saved = SavedPage::default();")
    b=replace(old[B],"use super::{PAGE, Pool, shared_pages};","use super::{PAGE, Pool, SavedPage, shared_pages};")
    b=replace(b,"unsafe { ptr::copy_nonoverlapping(page.saved.as_ptr(), dst, PAGE) };","unsafe { page.saved.restore(dst) };")
    b=replace(b,"page.saved = Vec::new();","page.saved = SavedPage::default();")
    if "page.saved.len()" not in b or "page.saved.capacity()" not in b:
        raise ValueError("apply XMem accounting first")
    for path,content in ((P,p),(V,v),(B,b)):
        if any(s in content for s in ("page.saved.as_ptr()", "page.saved.as_mut_ptr()", "page.saved = Vec::new()", "saved: Vec<u8>")):
            raise ValueError(f"unported saved-page operation in {path}")
    return old,{P:p,V:v,B:b,S:Path(__file__).with_name("saved_page.rs").read_text()}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine",type=Path)
    parser.add_argument("output",type=Path)
    a=parser.parse_args()
    engine,out=a.engine.resolve(),a.output.resolve()
    if out.exists() or out==engine or engine in out.parents:
        parser.error("output must be fresh and outside the input engine")
    old,new=prepare(engine)
    out.mkdir(mode=0o700,parents=True)
    receipt={}
    for path in new:
        receipt[path]={}
        for folder,value in (("before",old[path]),("after",new[path])):
            receipt[path][folder]=None if value is None else hashlib.sha256(value.encode()).hexdigest()
            if value is not None:
                dest=out/folder/path
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.write_bytes(value.encode())
    (out/"manifest.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("Prepared exact saved-page compaction; input unchanged.")

if __name__=="__main__":
    main()
