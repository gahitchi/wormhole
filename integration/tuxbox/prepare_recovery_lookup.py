#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare a refusal-only secondary shader cache lookup; never relabel the primary cache."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

FILE = "runtime/d3d12/src/device/shader_cache/compile.rs"
HELPER = r'''
// BEGIN WORMHOLE RECOVERY CACHE
fn recovery_ids(value: &str) -> Option<(&str, &str)> {
    let (primary, secondary) = value.split_once(':')?;
    let valid = |id: &str| id.len() == 64 && id.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (valid(primary) && valid(secondary) && primary != secondary)
        .then_some((primary, secondary))
}
#[cfg(test)]
mod recovery_id_tests {
    use super::*;
    #[test]
    fn exact_distinct_fingerprints_only() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert_eq!(recovery_ids(&format!("{a}:{b}")), Some((a.as_str(), b.as_str())));
        for bad in [format!("{a}:{a}"), format!("{a}:../{b}"),
            format!("{a}:{b}:extra"), format!("{a}:{}", b.to_uppercase()), "1:2".into()] {
            assert!(recovery_ids(&bad).is_none());
        }
    }
}
// END WORMHOLE RECOVERY CACHE
'''

LOOKUP = r'''
// Separate immutable, small recovery pack. It is not the worker's cache.
// The launcher must bind the qualified private pack read-only.
fn recovered_translation(primary: &Path, key: &str, stage: Stage) -> Option<Vec<u8>> {
    static PACK: OnceLock<Option<PathBuf>> = OnceLock::new();
    static RECOVERY_NAMES: Names = Names::new();
    let pack = PACK.get_or_init(|| {
        let value = std::env::var("WORMHOLE_RECOVERY_COMPILERS").ok()?;
        let (reference, candidate) = recovery_ids(&value)?;
        if primary.file_name()?.to_str()? != reference { return None; }
        Some(primary.parent()?.parent()?.join("wormhole-recovery").join(candidate))
    }).as_ref()?;
    // Only the pre-materialized exact keys are eligible. No new compilation,
    // reply publication, or mutation of reference refusal markers.
    if !RECOVERY_NAMES.of(pack).contains(&format!("{key}.sha256")) { return None; }
    let bytes = verified_translation(pack, key, stage)?;
    static HITS: AtomicUsize = AtomicUsize::new(0);
    let count = HITS.fetch_add(1, Ordering::Relaxed) + 1;
    if count.is_power_of_two() {
        crate::diagnostics::log(&format!("Wormhole recovery cache hits={count}"));
    }
    Some(bytes)
}
'''

def prepare(source):
    source = replace(source, "fn cached_translation(cache: &Path, key: &str, stage: Stage) -> Option<Vec<u8>> {",
                     HELPER + LOOKUP + "\nfn cached_translation(cache: &Path, key: &str, stage: Stage) -> Option<Vec<u8>> {")
    source = replace(source, '''    let file = cache.join(format!("{key}.cso"));
    let expected = read_digest(&file.with_extension("sha256"))?;''',
                     '''    verified_translation(cache, key, stage)
}

fn verified_translation(cache: &Path, key: &str, stage: Stage) -> Option<Vec<u8>> {
    let file = cache.join(format!("{key}.cso"));
    let expected = read_digest(&file.with_extension("sha256"))?;''')
    source = replace(source, '''        if cached_refusal(cache, key) {
            progress::record(key, Shader::Unsupported);
            return None;
        }''',
                     '''        if cached_refusal(cache, key) {
            if let Some(bytes) = recovered_translation(cache, key, stage) {
                progress::record(key, Shader::Cached);
                return Some(bytes);
            }
            progress::record(key, Shader::Unsupported);
            return None;
        }''')
    return source

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("engine", type=Path)
    p.add_argument("output", type=Path)
    a = p.parse_args()
    engine, out = a.engine.resolve(), a.output.resolve()
    if out.exists() or out == engine or engine in out.parents:
        p.error("output must be fresh and outside the engine")
    old = (engine / FILE).read_text()
    new = prepare(old)
    out.mkdir(parents=True, mode=0o700)
    for folder, source in [("before", old), ("after", new)]:
        path = out / folder / FILE
        path.parent.mkdir(parents=True)
        path.write_text(source)
    (out/"manifest.json").write_text(json.dumps({FILE: {
        "before": hashlib.sha256(old.encode()).hexdigest(),
        "after": hashlib.sha256(new.encode()).hexdigest(),
    }}, indent=2)+"\n")
    print("Prepared exact recovery lookup candidate; engine unchanged.")

if __name__ == "__main__":
    main()
