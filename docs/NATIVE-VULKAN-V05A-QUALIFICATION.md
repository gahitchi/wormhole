# V04D/V05A integrated qualification

One focused mixed fixture: two closed command lists execute in one queue
submission, matching a split transition across lists. A GPU descriptor
copy after recording selects the correct UAV. A real host wait permits
descriptor overwrite and allocator/list reset, then a second submission
copies the result. The indexed draw fixture executes inside the second
list, reads back all 64 RGBA pixels plus 32 surrounding guard bytes.
Independent expected lowering (13 commands, two batches, 416 readback
bytes) must match exactly. Ten invalid events reject before GPU selection.
A valid mutated vertex shader with wrong depth must produce a readback
mismatch. CI runs on Lavapipe; combined laptop script uses device-only
memory on NVIDIA and retains pending V03D/E/V04C gates.

V04 current boundary: bounded offline recording, explicit state and
lifetime checks, grouped ordered single-queue execution. Live COM objects,
actual root signatures, independent queue synchronization and general
resource lifetime remain integration work. V05 has started; do not
infer a complete raster/texture/mesh pipeline or any title execution.
