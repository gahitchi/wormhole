# Reuse-first reconciliation — 2026-12-05

Baseline: 525ba069e1cb3604aa8cb7bb5bb6c33e226e08a5. Keep the D3D12 reference backend and the native Vulkan path; do not overwrite either with an older source tree.

## Inventory

The repository has 113 branch tips. GitHub history enumeration returned 1,150 distinct commits reachable from this exact baseline, covering 75 branch tips. The other 38 tips were compared against their merge bases at the changed-file level. This establishes the inventory and identifies candidate files, not full semantic equivalence of every changed line. No branch deleted or force-updated. Current native title pipeline observation branch is already an ancestor.

## Reuse decisions

| Existing work | Disposition | Reason |
| --- | --- | --- |
| TuxBox XG layout / existing reference-provider integration | Retain | Vendored layout and pinned local reference composition already present. Do not copy unavailable upstream source or replace qualified native layout with an older provider. |
| Leonida RDNA2 compiler boundary | Retain | Existing pinned compiler interface and recorded shader ABI; external dependency/provenance closure remains separate. |
| Native allocator, sparse/residency, arena, retirement, queue/timeline | Retain | Existing current runtime has these implementations; compare older performance/fence branches selectively, not a bulk merge. |
| Old depth raster key test, presentation clear fix | Already present | Exact test/fix statements inspected in current files. No redundant import. |
| Live-descriptor PE RPC runner | Import exact blob | Same command-line interface, retains stdout/stderr on timeout, explicit failure gates even with Python optimization, exact selected device check. |
| Live-descriptor GPU regression | Adapt and import | Existing layout/batch API matches; add explicit D2 dimension to new shared view contract only. Keep original synthetic shader. |
| Vendor reference diagnostics | Import exact blob | Current file matches original parent blob; distinguishes debug notifications from actual loader/exception evidence. |
| Static sampler branch (124 divergent commits) | Review selectively, no whole merge | Older provider has materially different internal entry points and exact package/ABI assumptions. Existing current engine already contains newer typed compute, raster, sampler and image implementations. Missing audit/guest fixtures are candidates, not automatically compatible. |
| Old shared-fence, texture, capacity, metadata and local-observer branches | Do not overwrite current | Changed-file comparisons complete; branch-specific fixture/receipt and remaining semantic reconciliation not complete. Old pinned title runners cannot qualify new binaries. |
| Public bootstrap main | No source merge | Comparison reports no changed files relative to common ancestor. |

Imported files retain their original license notices and source branch identity. New CI reuses the original timeout regression and four-class Vulkan dispatch; classifier regression checks bounded and deduplicated diagnostics. Latest physical receipt is a sanitized user-reported control, not a retail gameplay result.

## Launch priorities

1. Reconcile the unresolved guest resource allocation flag contract with existing authorized reference implementations; native split backing has passed the full-size RTX 4050 control. Do not infer guest heap reservation from the sum of Vulkan allocations.
2. Selectively port only proven compatible serialized-pipeline / descriptor / runtime implementations from accessible sources, with exact comparisons and tests. Preserve current shader compiler and memory ownership semantics.
3. Requalify the exact integrated binary and then perform a bounded title observation. First executable retail draw and successful presentation are separate gates.

Upstream TuxBox access was previously restricted; no new upstream content acquired, no circumvention and no claim that its full source was reaudited. Existing source-audit records and authorized local interfaces are the available reference. The full 113-tip inventory is complete; line-by-line semantic reconciliation of every divergent file and external source is not. Gameplay remains unverified.

## Existing reference allocation fixture reuse

Adapt the independent slot-25 allocation fixture from 52c651e0d2cc64998900ebfdcc9c0f33c60bde59; keep its hidden-out ABI and guard checks. The new read-only reference consumer uses the already reviewed retail factory profile, tests the exact rejected request before the broader flag matrix, records actual returned extents or explicit rejection, and never creates a resource. The local runner requires an explicitly selected and hash-pinned authorized provider, uses a disposable UMU/Proton prefix and retains partial observations. No upstream source is downloaded. The comparison cannot establish arbitrary flag semantics, storage descriptor correctness or game execution. A successful metadata row is evidence for subsequent resource reconciliation, not permission to blindly return the size from the native allocation path.

## Reference depth allocation query reconciliation

The user-reported local reference comparison completed all 35 rows with exit 0. See the sanitized receipt at qualification/rtx4050-integration/ec1fc760-reference-depth-allocation.json. Both ordinary format-19 depth and flags 0x80300006 at 2560x1440 returned 31,457,280 bytes / 65,536 alignment. All 32 small matrix rows returned 65,536 bytes / 65,536 alignment. Reuse the existing native ordinary depth requirements path for the observed typeless single-sample flag family, with the existing shape/alignment validator. This is a query-only normalization of a temporary copy, not resource creation admission; no literal returned allocation size or new heap mapping is hardcoded. Other dimensions and device-specific extents need qualification. The existing attachment creation predicate is unchanged. The portable flag test and existing physical guest candidate now cover the new query family; the guest control requires that the exact combined resource still rejects creation until its actual storage/attachment execution contract is connected. Do not equate reference metadata with verified console storage semantics.

### Full observed depth query family

The second reference comparison completed 128/128 requests at 2560x1440. Each of four typeless formats returned its ordinary depth allocation extent for all 32 combinations of modifier groups 0x00300000, 0x00800000, 0x04000000 and 0x80000000 with low flags 2 or 6. The query policy now admits this Cartesian family, preserving the existing shape validator and physical requirements path. Partial groups and unknown bits remain rejected. The previously rejected 0x04800002 is included. This does not establish creation or storage semantics, nor general device-independent footprints. See qualification/rtx4050-integration/3a649444-reference-depth-matrix.json.
