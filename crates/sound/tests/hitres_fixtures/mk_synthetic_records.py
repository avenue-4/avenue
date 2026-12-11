#!/usr/bin/env python3
"""Writes synthetic_records.txt: binary / XML / odd records for the
property-set serializers ("<type hex> <instance hex> <bytes hex>" per
line), read by
tests/hitres_roundtrip.rs. Deterministic (fixed seed). Avoids the cases where
the original reads uninitialized memory (an 8-bit string whose second byte
is 0) or would need ~200000-byte records.

usage: python3 -I mk_synthetic_records.py > synthetic_records.txt
"""
import random
import struct

random.seed(4821)
T_TRK, T_XML, T_BIN = 0x0B9EB87E, 0xEBFEE345, 0xEBFEE349
BOOL, U32, F32, STR, S32 = 0xCBA908E1, 0xEB61E4F7, 0xABC78708, 0x0B8BEA18, 0x0C264712
MAGIC = 0x2BEA4862
out = []


def rec(t, b):
    out.append((t, 0x9000 + len(out), b))


def narrow(s):
    assert len(s) < 2 or s[1] != 0
    return struct.pack('<I', len(s)) + s


def wide(units):
    return struct.pack('<I', len(units) | 0x1000_0000) + b''.join(struct.pack('<H', u) for u in units)


def ent(tid, key, payload=b''):
    return struct.pack('<II', tid, key) + payload


def body(entries, magic=MAGIC, ver=1, count=None):
    if count is None:
        count = len(entries)
    return struct.pack('<IHI', magic, ver, count) + b''.join(entries)


strings = [
    narrow(b''), narrow(b'a'), narrow(b'ab'), narrow(b'Track'), narrow(b'a<b&c "x"'),
    narrow(b'A\x01\x7f\xe9\xff'), narrow(b'aA\x00b\x00'), narrow(bytes(range(1, 256)) * 4 + b'xyz'),
    wide([]), wide([0x41]), wide([0x68, 0x69]), wide([0x41, 0, 0x42]), wide([0xe9, 0x7ff, 0x800, 0x20ac, 0xffff, 0x3042]),
    wide([0xd800, 0xdc00]), wide([0xd83d, 0xde00, 0x41]), wide([0xdbff]), wide([0xdfff, 0xd800]),
    wide([0x7f, 0x80, 0x7a] * 200),
]
floats = [0x3f800000, 0x7fc00000, 0xffc00000, 0x80000000, 0x7f800000, 0xff800000, 0x00000001, 0x3e2aaaab, 0xc7c34fd8]
full = []
for k, s in enumerate(strings):
    full.append(ent(STR, 0xFF000000 | k, s))
for k, v in enumerate([0, 1, 2, 0xff, 0x80]):
    full.append(ent(BOOL, 0x100 + k, bytes([v])))
for k, v in enumerate([0, 1, 0x7fffffff, 0x80000000, 0xffffffff, 0xab903a1b]):
    full.append(ent(U32, 0x200 + k, struct.pack('<I', v)))
for k, v in enumerate(floats):
    full.append(ent(F32, 0x300 + k, struct.pack('<I', v)))

# every type, in each property-set type (the serializer ignores the type)
for t in (T_BIN, T_XML, T_TRK):
    rec(t, body(full))
rec(T_BIN, body(full, ver=0))
# the same key written twice with the same type: the second value wins
rec(T_BIN, body([ent(U32, 5, struct.pack('<I', 1)), ent(U32, 5, struct.pack('<I', 2))]))
# AnySint32 / unknown types are skipped without reading a value
rec(T_BIN, body([ent(S32, 1), ent(U32, 2, struct.pack('<I', 7))]))
rec(T_BIN, body([ent(S32, 1, struct.pack('<I', 9)), ent(U32, 2, struct.pack('<I', 7))]))
rec(T_BIN, body([ent(0x12345678, 3), ent(BOOL, 4, b'\x01')]))
# magics, versions, counts
for m in (0xCBE750E0, 0x2BEA4863, 0, 0x3c3f786d):
    rec(T_BIN, body(full[:4], magic=m))
for v in (2, 0x100, 0xffff):
    rec(T_BIN, body(full[:4], ver=v))
rec(T_BIN, body(full[:6], count=9))
rec(T_BIN, body(full[:6], count=3))
rec(T_BIN, body([], count=0))
rec(T_BIN, body(full[:3]) + b'\x01\x02\x03')
# strings the reader rejects or reads the legacy way
for pre in (struct.pack('<I', 200001), struct.pack('<I', 0x00ffffff), struct.pack('<I', 200000) + b'xy',
            struct.pack('<I', 50) + b'abc', struct.pack('<I', 0x1000_0005) + b'a\x00b\x00',
            struct.pack('<I', 0x01000003) + b'abcdef', struct.pack('<I', 0x20000002),
            struct.pack('<I', 0xff000001) + b'zz', struct.pack('<I', 0x11000000) + b'q'):
    rec(T_BIN, body([ent(U32, 1, struct.pack('<I', 7)), ent(STR, 2, pre)], count=3) + ent(U32, 3, struct.pack('<I', 8)))
# a string prefix cut by the end of the record
rec(T_BIN, body([ent(STR, 2, b'\x05\x00')]))
# every truncation of a record with each kind of value
sample = body([ent(BOOL, 1, b'\x01'), ent(U32, 2, b'\x11\x22\x33\x44'), ent(F32, 3, b'\x00\x00\x80\x3f'),
               ent(STR, 4, narrow(b'abc')), ent(STR, 5, wide([0x41, 0xe9]))])
for n in range(len(sample) + 1):
    rec(T_BIN, sample[:n])
# random entries
for _ in range(60):
    es = []
    for _ in range(random.randint(0, 6)):
        r = random.random()
        key = random.choice([random.getrandbits(32), random.randint(0, 20)])
        if r < 0.2:
            es.append(ent(BOOL, key, bytes([random.choice([0, 1, 2, 0xff])])))
        elif r < 0.45:
            es.append(ent(U32, key, struct.pack('<I', random.getrandbits(32))))
        elif r < 0.6:
            es.append(ent(F32, key, struct.pack('<I', random.choice(floats + [random.getrandbits(32)]))))
        elif r < 0.9:
            es.append(ent(STR, key, random.choice(strings)))
        else:
            es.append(ent(S32, key))
    # distinct keys keep the dump free of reused images
    seen, uniq = set(), []
    for e in es:
        k = struct.unpack_from('<I', e, 4)[0]
        if k not in seen:
            seen.add(k)
            uniq.append(e)
    rec(random.choice((T_BIN, T_XML)), body(uniq))
# XML-looking and odd records (no XML parser in the game: XML always fails)
xmlrec = (b'<?xml version="1.0"?>\n<cGZPropertySetUint32>\n'
          b'   <AnyUint32 key="0x00000001" type="0xeb61e4f7">7</AnyUint32>\n</cGZPropertySetUint32>\n')
for b in (b'', b'<', b'<?x', xmlrec, b'\x00\x00\x00\x00', struct.pack('<I', MAGIC), struct.pack('<I', MAGIC) + b'\x01',
          struct.pack('<IH', MAGIC, 1), struct.pack('<IHI', MAGIC, 1, 0), struct.pack('<IHI', 0xCBE750E0, 1, 0),
          b'TKDT,2,,0x1,0x2,3,4,5,6,7,8,9,ETKD'):
    for t in (T_BIN, T_XML, T_TRK):
        rec(t, b)
for t, inst, b in out:
    print('%08x %08x %s' % (t, inst, b.hex()))
