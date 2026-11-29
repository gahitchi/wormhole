# Backing attribution experiment

Source-only delta against Apache-2.0 TuxBox commit `6e2c5dab406139014ed3f710151de023519c4265`. Preserve upstream notices and the repository licensing rules; the patch identifies modified files. Wormhole-original code is GPL-3.0-only. No title assets, captured PSOs, game binaries, private shader payloads, SDKs or build artifacts are included. `manifest.json` identifies the exported inputs.

Apply `base.patch` then `0010-backing-attribution.patch` in the upstream tree. The budget crate lives alongside `engine/` at `crates/wormhole-budget`. Patch 0010 adds allocation attribution only; counts represent cumulative tile mappings rather than measured physical RAM or proof of shader use. This is not a binary qualification or gameplay receipt.
