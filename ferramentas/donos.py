#!/usr/bin/env python3
"""donos.py PID: para cada thread presa numa tranca (futex 202), quem a segura, qual biblioteca e a pilha provável."""
import glob, re, struct, sys
P = sys.argv[1]
mapas = []
for l in open(f"/proc/{P}/maps"):
    k = l.split(None, 5); a, b = (int(x, 16) for x in k[0].split("-"))
    mapas.append((a, b, "x" in k[1], k[5].strip().rsplit("/", 1)[-1] if len(k) > 5 else "", int(k[2], 16)))
def onde(e):
    base = None
    for i, (a, b, x, n, o) in enumerate(mapas):
        if a <= e < b:
            j = i
            while j and not n and mapas[j - 1][1] == mapas[j][0]: j -= 1; n = mapas[j][3]
            ini = min((m[0] for m in mapas if m[3] == n and n), default=a)
            return f"{n or 'anon'}+0x{e - ini:x}", x
    return None, False
# Sem permissão de ler a memória (yama), ainda diz a biblioteca de cada tranca.
try: mem = open(f"/proc/{P}/mem", "rb", 0)
except OSError: mem = None
def le(e, n):
    try: mem.seek(e); return mem.read(n)
    except (OSError, ValueError, AttributeError): return b""
def nome(t):
    try: return open(f"/proc/{P}/task/{t}/comm").read().strip()
    except OSError: return "?"
vistos = {}
for d in glob.glob(f"/proc/{P}/task/*"):
    t = d.rsplit("/", 1)[-1]; s = open(d + "/syscall").read().split()
    if s[0] != "202" or s[3] != "0x2": continue
    e = int(s[1], 16); dono = struct.unpack("i", le(e + 8, 4) or b"\0" * 4)[0]
    print(f"TRANCA {onde(e)[0]}: {t} {nome(t)} espera; dono {dono} {nome(dono)}")
    for q in (t, str(dono)): vistos[q] = 1
for t in vistos:
    try: s = open(f"/proc/{P}/task/{t}/syscall").read().split()
    except OSError: continue
    if len(s) < 3: continue
    sp = int(s[-2], 16); m = le(sp, 8192); r = [onde(int(s[-1], 16))[0]]
    for (v,) in struct.iter_unpack("Q", m[: len(m) // 8 * 8]):
        n, x = onde(v)
        if x and n: r.append(n)
    print(f"PILHA {t} {nome(t)}: " + " < ".join(r[:30]))
