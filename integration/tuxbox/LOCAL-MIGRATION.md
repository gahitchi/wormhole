# Local runtime consolidation

The migration branch retains Wormhole's CI-qualified modules at a642b0df7eb6ee8f8df2ae7510e30e583cdc5e8. The local migration helper assembles a private engine directory from the three exact source pins observed in the local inventory. It checks commit and tree identity, exact staged provider path set, absence of unstaged/untracked changes, exports tracked committed files and overlays staged provider blobs. It verifies every resulting file against its Git blob and rechecks the input indexes.

Layout: engine uses the launcher checkout as its foundation, replaces runtime with the provider's runtime and all 16 staged provider changes, and replaces tools/shader-compiler with the clean compiler subtree. This preserves the launcher build scripts, root Cargo workspace, examples and tests. The compiler and provider share the same upstream DXBC base, but two local DXBC files differ; rebuilding the combined compiler is therefore a new qualification, not an exact reproduction of the previously accepted compiler binary. Retain the original checkouts and receipts.

The nested engine directory retains the upstream Apache license. Upstream workflows are nested, not activated as Wormhole workflows. The migration helper creates an ignore rule in local Git metadata before exporting and does not commit or push anything. It does not copy installed binaries, untracked data, caches or private receipts. Some upstream tracked files may nevertheless require a publication review. Review source, local modifications, evidence, fixtures, and attribution before importing any part of engine into public history; an ignore rule is not a security boundary.

The launcher patch generator now recognizes the exact launcher blob afa7ad76d117c2c6ea8d52bcf092ce701289f36a as well as the earlier reviewed blob. CI tests the actual launcher pin with synthetic inputs. The local migration helper is syntax-checked in CI, but must be run on the laptop to verify actual source composition. It never applies the optimization patch automatically.

No integrated build or hardware result is asserted.
