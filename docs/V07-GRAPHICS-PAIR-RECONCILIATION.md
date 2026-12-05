# V07 graphics pair reconciliation

Offline review of the private graphics argument and launch audit receipts
(2026-12-05). No proprietary modules or raw metadata are included here.

- 21 blocked graphics pairs: all 21 agree in their complete candidate
  FSSM user-data row sequences across VS and PS.
- Six distinct full-layout profiles; nine pairs consume two physical
  resource records, eight consume three, and four consume four.
- Against the captured logical root declaring one SRV and one CBV,
  four pairs match every consumed resource register exactly; 17 do not.
- The 31 optimized SPIR-V modules validated, but all still directly
  load all 32 user SGPR words and the heap base pair. The optimized
  access inventory is not proof of the semantic read mask.
- Identical stage metadata does not establish a mapping for registers
  absent from the root, nor actual raw descriptor/SGPR source semantics.

The pair materializer requires equality of full user-data rows, independently
decoded used-resource rows, no conflicting physical slots, and exact
logical root resolution in both stages. Volatile slots still require
execution-time synchronization. It does not activate retail draw admission.
