"""Exercise the native provider ABI with the public six-draw depth packet."""
import argparse
import ctypes as C
import json
from pathlib import Path
import struct

parser = argparse.ArgumentParser()
parser.add_argument("library", type=Path)
parser.add_argument("shader_dir", type=Path)
parser.add_argument("packet", type=Path)
args = parser.parse_args()
dll = C.CDLL(str(args.library.resolve()))
u64, size, ptr = C.c_uint64, C.c_size_t, C.c_void_p
dll.wh_native_open_v2.argtypes = [ptr, size, C.c_uint32, C.POINTER(u64)]
dll.wh_native_submit_v2.argtypes = [u64, ptr, size, ptr, size]
dll.wh_native_close_v2.argtypes = [u64]
directory = bytes(args.shader_dir.resolve())
session = u64()
assert dll.wh_native_open_v2(directory, len(directory), 0, C.byref(session)) == 0
try:
    stream = args.packet.read_bytes()
    output = C.create_string_buffer(144)
    assert dll.wh_native_submit_v2(session, stream, len(stream), output, 144) == 0
    guard = struct.pack("<II", 0xDEADBEEF, 0xDEADBEEF)
    colors = [[0xff0000ff, 0xff00ffff], [0xff00ff00, 0xffffff00]]
    depths = [[0.50, 0.75], [0.50, 0.25]]
    color = b"".join(struct.pack("<I", colors[y//2][x//2]) for y in range(4) for x in range(4))
    depth = b"".join(struct.pack("<f", depths[y//2][x//2]) for y in range(4) for x in range(4))
    assert output.raw == guard + color + depth + guard
finally:
    assert dll.wh_native_close_v2(session) == 0
print(json.dumps(dict(scope="public_synthetic_native_provider_abi", draws=6, batches=2, verified_bytes=144)))
