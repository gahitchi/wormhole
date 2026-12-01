# V06P — Strict shader-container identity boundary

An independent DXBC part-directory validator now checks exact container
length, version, bounded directory count, extent arithmetic, duplicate
native-program sections and overlapping parts. Observed FSPX v1 section
directory bounds and compute configuration/code extents are checked.
References: pinned TuxBox 6e2c5dab406139014ed3f710151de023519c4265,
runtime/dxbc/src/{container,fspx}.rs. No upstream source copied.

Runtime registry still matches all guest root/VS/PS bytes exactly.
The independent graphics fixture now wraps known binary shader bytes
in a synthetic DXBC WHRD part, with explicit stage marker, and submits
the full container identity. WHRD is not claimed to be a retail format.
Mutating a digest byte (even with valid directory) or damaging the
part offset rejects before pipeline creation. Original independent
SPIR-V compiler receipts and strict hardware float profiles remain.

This is structural ingestion and identity preservation, not generalized
FSSM/XDAT decode or actual root binding derivation. No arbitrary title
shader compilation, no ignored metadata canonicalization. Real container
semantics, stage packing, descriptors and runtime compilation remain open.
