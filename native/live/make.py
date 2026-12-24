"""Builds live.bin, the code that startpatch.rs puts into the game: python make.py  (needs the msvc toolchain of rustc)
live.bin: u32 length of the code, entry, place of `home`, number of unwind entries n, number of fixes m; n * 3 u32 (begin, end, unwind
data); m * u32 (places of u32s that need the address of the code added); the code. All relative to the code."""
import struct, subprocess, os, tempfile, sys
H = os.path.dirname(os.path.abspath(__file__)); T = tempfile.mkdtemp(); exe = os.path.join(T, 'live.exe')
subprocess.check_call(['rustc', '+stable-x86_64-pc-windows-msvc', '--edition', '2021', '-C', 'opt-level=s', '-C', 'panic=abort', '-C', 'link-args=/NODEFAULTLIB /ENTRY:frame /SUBSYSTEM:CONSOLE /MERGE:.rdata=.text /DEBUG:NONE /MANIFEST:NO /OPT:REF', '-o', exe, os.path.join(H, 'blob.rs')])
b = open(exe, 'rb').read(); U = lambda f, o: struct.unpack_from(f, b, o)
pe = U('<I', 0x3c)[0]; o = pe + 24 + U('<H', pe + 20)[0]; n = U('<H', pe + 6)[0]
S = {b[o + 40 * i:o + 40 * i + 8].rstrip(b'\0'): U('<IIII', o + 40 * i + 8) for i in range(n)}
d = lambda i: U('<II', pe + 24 + 112 + 8 * i)
assert set(S) <= {b'.text', b'.pdata'} and d(1)[1] == 0 and d(5)[1] == 0, (S, 'data, imports or relocations')
size, ta, _, to = S[b'.text']; _, pa, _, po = S[b'.pdata']; code = bytearray(b[to:to + size]); ra, rn = d(3)
entries = [[x - ta for x in U('<III', po + ra - pa + i)] for i in range(0, rn, 12)]; fixes = []
for _, _, u in entries:  # handlers and chained entries stand as addresses in the unwind data
    flags, count = code[u] >> 3, code[u + 2]; q = u + 4 + 2 * ((count + 1) & ~1)
    for k in range(3 if flags & 4 else 1 if flags & 3 else 0):
        if q + 4 * k not in fixes:
            fixes.append(q + 4 * k); struct.pack_into('<I', code, q + 4 * k, struct.unpack_from('<I', code, q + 4 * k)[0] - ta)
home = code.index(struct.pack('<Q', 0x1122334455667788))
out = struct.pack('<5I', len(code), U('<I', pe + 24 + 16)[0] - ta, home, len(entries), len(fixes)) + b''.join(struct.pack('<3I', *e) for e in entries) + b''.join(struct.pack('<I', f) for f in fixes) + code
open(os.path.join(H, 'live.bin'), 'wb').write(out); print(len(code), 'bytes of code,', len(entries), 'entries,', len(fixes), 'fixes')
