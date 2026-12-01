# TuxBox XG layout source

Source: https://github.com/brcly/TuxBox/tree/6e2c5dab406139014ed3f710151de023519c4265/runtime/xg-layout
Upstream license: Apache-2.0. Original root LICENSE and supplementary
TomBox Apache-2.0 license retained. Original source and test comments are
preserved. UPSTREAM.json records original tracked blob identities.
Wormhole modifications: standalone Cargo metadata, replace Windows-only
HRESULT imports in lib.rs, depth.rs and msaa_color.rs with their identical
signed i32 constants. No address equation changes. The upstream workspace
uses Rust 1.95; this subset targets 1.85 and must pass the actual minimum
toolchain CI before that lower MSRV is accepted.
