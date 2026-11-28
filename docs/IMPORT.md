# Source import

Historical source audit reference: TuxBox commit 4907e11072230a2b6256c969dbd00b6180289df6. This is not a declaration that the local integrated checkout is identical.

1. Select the accepted local revision and record its upstream ancestor, toolchain and local modifications.
2. Review tracked files and every commit intended for publication. Preserve existing Git history privately; do not push unreviewed history.
3. Audit licenses, attribution, evidence files, binary blobs, game-specific material and secrets.
4. Import reviewed source with original notices and exact provenance; if history cannot be cleared, use a reviewed source snapshot instead.
5. Apply audited changes on topic branches and integrate through develop.
6. Verify build and focused regressions before promoting to main.

Keep the upstream remote available for selective imports. Avoid distributing game data, extracted shaders, private receipts, SDK files and raw traces. A gitignore is not a publication security boundary.
