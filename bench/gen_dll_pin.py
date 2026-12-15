#!/usr/bin/env python3
"""Generate the deterministic dll100 payload and its 32 MiB prefix.

The payload follows the chunk-size schedule of the original system-ELF
payload.  Chunk contents come from a fixed integer-only parse replay seeded
from a fixed byte table, so every platform produces the same bytes.
"""

import bisect
import hashlib
import sys

TOTAL = 104_857_600
PREFIX = 33_554_432

# Byte histogram of the original dll100 payload; entries sum to 65536.
BYTE_WEIGHTS = [14037, 1285, 832, 385, 435, 507, 269, 273, 596, 176, 267, 175, 194, 215, 204, 1227, 507, 200, 208, 94, 120, 138, 87, 96, 246, 71, 104, 83, 85, 82, 65, 285, 923, 68, 68, 64, 941, 145, 65, 62, 234, 163, 82, 80, 106, 144, 264, 149, 217, 596, 101, 78, 78, 185, 55, 47, 161, 178, 79, 110, 80, 182, 51, 56, 283, 446, 97, 127, 538, 338, 85, 89, 2885, 448, 62, 61, 734, 234, 73, 72, 189, 60, 82, 122, 167, 168, 68, 64, 131, 49, 49, 85, 167, 175, 55, 250, 136, 400, 143, 299, 304, 682, 470, 192, 223, 425, 44, 84, 322, 204, 434, 450, 301, 65, 462, 432, 736, 388, 122, 92, 160, 118, 63, 52, 100, 84, 64, 58, 259, 108, 51, 453, 398, 488, 99, 48, 135, 1482, 36, 1167, 139, 686, 62, 54, 213, 34, 34, 33, 115, 84, 34, 35, 85, 34, 31, 36, 85, 53, 31, 35, 118, 31, 30, 33, 43, 41, 35, 33, 86, 30, 30, 30, 43, 42, 32, 42, 89, 35, 32, 31, 62, 65, 130, 47, 119, 61, 138, 60, 75, 89, 100, 106, 474, 161, 110, 215, 161, 59, 138, 193, 148, 146, 53, 49, 720, 35, 46, 49, 137, 70, 137, 55, 53, 37, 47, 43, 112, 73, 55, 95, 42, 33, 54, 74, 139, 49, 57, 43, 51, 102, 53, 65, 742, 266, 51, 163, 136, 64, 60, 102, 127, 67, 83, 92, 71, 64, 183, 123, 171, 109, 152, 144, 124, 135, 269, 3100]

# One entry per ELF chunk in file order; values are the chunk length and the
# index of its unique content group.
CHUNKS = [
    (1736976, 0), (160208, 1), (138920, 2), (1311720, 3), (1736976, 0),
    (1736976, 0), (1736976, 0), (1736976, 0), (1736976, 0), (1213640, 4),
    (180048, 5), (115040, 6), (114688, 7), (247960, 8), (203000, 9),
    (1444144, 10), (792232, 11), (717944, 12), (846768, 13), (718016, 14),
    (713728, 15), (1444144, 10), (760480, 16), (117288, 17), (108408, 18),
    (2110424, 19), (1736976, 0), (145672, 20), (123456, 21), (1736976, 0),
    (1736976, 0), (1736976, 0), (1736976, 0), (123696, 22), (1736976, 0),
    (1736976, 0), (1736976, 0), (1736976, 0), (1736976, 0), (190968, 23),
    (1736976, 0), (134072, 24), (370200, 25), (1736976, 0), (428880, 26),
    (33075360, 27), (862368, 28), (1273336, 29), (1736976, 0), (267008, 30),
    (143856, 31), (297104, 32), (199880, 33), (1736976, 0), (271352, 34),
    (199040, 35), (279600, 36), (1736976, 0), (413824, 37), (171384, 38),
    (172592, 39), (1736976, 0), (1736976, 0), (723832, 40), (131176, 41),
    (112160, 42), (1736976, 0), (104512, 43), (190280, 44), (190280, 44),
    (190280, 44), (8925208, 45),
]

UNIQ_SIZES = [1736976, 160208, 138920, 1311720, 1213640, 180048, 115040,
              114688, 247960, 203000, 1444144, 792232, 717944, 846768,
              718016, 713728, 760480, 117288, 108408, 2110424, 145672,
              123456, 123696, 190968, 134072, 370200, 428880, 33075360,
              862368, 1273336, 267008, 143856, 297104, 199880, 271352,
              199040, 279600, 413824, 171384, 172592, 723832, 131176,
              112160, 104512, 190280, 8925208]

LL_BASE = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18,
           20, 22, 24, 28, 32, 40, 48, 64, 128, 256, 512, 1024, 2048, 4096,
           8192, 16384, 32768, 65536]
LL_BITS = [0] * 16 + [1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12,
                       13, 14, 15, 16]
ML_BASE = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
           21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 37,
           39, 41, 43, 47, 51, 59, 67, 83, 99, 131, 259, 515, 1027, 2051,
           4099, 8195, 16387, 32771, 65539]
ML_BITS = [0] * 32 + [1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12,
                       13, 14, 15, 16]
LL_HIST = [1662813, 1769472, 901681, 319806, 120545, 70227, 27838, 17074,
           11444, 8408, 6384, 5306, 3902, 3374, 2814, 2553, 3551, 2732,
           2134, 1741, 2164, 1513, 1524, 869, 636, 330, 330, 72, 45, 23,
           11, 7, 0, 0, 0, 0]
ML_HIST = [1209156, 486385, 450049, 501246, 463571, 228306, 182541,
           135879, 205332, 75776, 95640, 98981, 154344, 53747, 31560,
           33873, 32155, 58010, 17591, 30472, 44735, 18415, 10345, 10668,
           12055, 28497, 13429, 12607, 12572, 10631, 8758, 10250, 13974,
           14932, 16431, 13537, 17468, 20581, 26256, 20169, 23160, 12741,
           12878, 14186, 4668, 1936, 529, 194, 62, 27, 12, 4, 2]
OF_HIST = [1584170, 306731, 40783, 87457, 140267, 182751, 214748, 185771,
           173484, 164993, 155641, 146476, 143703, 137400, 133451, 128291,
           132774, 148195, 155325, 169758, 172278, 132687, 91155, 18122,
           3311, 1601, 0, 0, 0, 0, 0, 0]

MASK64 = (1 << 64) - 1


class Rng:
    __slots__ = ("state",)

    def __init__(self, seed):
        self.state = seed & MASK64

    def next(self):
        self.state = (self.state + 0x9E3779B97F4A7C15) & MASK64
        z = self.state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        return z ^ (z >> 31)

    def below(self, bound):
        return (self.next() * bound) >> 64


def literal_table():
    total = sum(BYTE_WEIGHTS)
    acc = 0
    table = bytearray(65536)
    prev = 0
    for byte, weight in enumerate(BYTE_WEIGHTS):
        acc += weight
        end = (acc * 65536) // total
        for index in range(prev, end):
            table[index] = byte
        prev = end
    for index in range(prev, 65536):
        table[index] = 255
    return bytes(table)


def literal_bytes(count):
    table = literal_table()
    rng = Rng(0x123456)
    out = bytearray()
    while len(out) < count:
        x = rng.next()
        out.append(table[x & 0xFFFF])
        out.append(table[(x >> 16) & 0xFFFF])
        out.append(table[(x >> 32) & 0xFFFF])
        out.append(table[(x >> 48) & 0xFFFF])
    return out[:count]


def cumulative(hist):
    total = 0
    result = []
    for value in hist:
        total += value
        result.append(total)
    return result, total


def parse_replay(size, lit):
    rng = Rng(0x2468)
    below = rng.below
    ll_cum, ll_total = cumulative(LL_HIST)
    ml_cum, ml_total = cumulative(ML_HIST)
    of_cum, of_total = cumulative(OF_HIST)
    lit_len = len(lit)
    lit_pos = 0
    out = bytearray()
    h0, h1, h2 = 1, 4, 8
    while len(out) < size:
        lc = bisect.bisect_right(ll_cum, below(ll_total))
        ll = LL_BASE[lc] + (below(1 << LL_BITS[lc]) if LL_BITS[lc] else 0)
        mc = bisect.bisect_right(ml_cum, below(ml_total))
        ml = ML_BASE[mc] + (below(1 << ML_BITS[mc]) if ML_BITS[mc] else 0)
        oc = bisect.bisect_right(of_cum, below(of_total))
        offset = 1 if oc == 0 else (1 << oc) + below(1 << oc)
        index = offset - 1 + (1 if ll == 0 else 0)
        slot = index & 3
        if slot == 3:
            slot = 0
        if offset <= 3:
            actual = (h0, h1, h2)[slot] - (1 if index == 3 else 0)
        else:
            actual = offset - 3
        keep = index == 0
        rotate = index >= 2
        new_h2 = h1 if rotate else h2
        new_h1 = h1 if keep else h0
        new_h0 = h0 if keep else actual
        h0, h1, h2 = new_h0, new_h1, new_h2
        if actual <= 0 or actual > len(out):
            actual = 1 + below(len(out)) if out else 0
        copy_ll = min(ll, size - len(out))
        if lit_pos + copy_ll <= lit_len:
            out += lit[lit_pos:lit_pos + copy_ll]
            lit_pos += copy_ll
        else:
            first = lit_len - lit_pos
            out += lit[lit_pos:]
            out += lit[:copy_ll - first]
            lit_pos = copy_ll - first
        if len(out) >= size:
            break
        if actual == 0:
            continue
        copy_ml = min(ml, size - len(out))
        start = len(out) - actual
        if start + copy_ml <= len(out):
            out += out[start:start + copy_ml]
        else:
            segment = out[start:]
            repeats = (copy_ml + len(segment) - 1) // len(segment)
            out += (segment * repeats)[:copy_ml]
    return out


def build():
    uniq_size = sum(UNIQ_SIZES)
    unique = parse_replay(uniq_size, literal_bytes(8 * 1024 * 1024))
    assert len(unique) == uniq_size
    # The leading 2 MB of the replay is denser than the original first ELF
    # chunk.  Rotating the aggregate puts the chunk at the target low-level
    # ratio while keeping the same multiset and chunk schedule.
    rotation = 2_000_000
    unique = unique[rotation:] + unique[:rotation]
    group_start = []
    pos = 0
    for length in UNIQ_SIZES:
        group_start.append(pos)
        pos += length
    out = bytearray(TOTAL)
    offset = 0
    for length, group in CHUNKS:
        start = group_start[group]
        out[offset:offset + length] = unique[start:start + length]
        offset += length
    assert offset == TOTAL
    return bytes(out)


def main(argv):
    if len(argv) != 2:
        raise SystemExit("usage: gen_dll_pin.py OUT_RAW")
    out = build()
    path = argv[1]
    with open(path, "wb") as stream:
        stream.write(out)
    prefix = out[:PREFIX]
    with open(path + ".32", "wb") as stream:
        stream.write(prefix)
    print(f"dll100 {len(out)} {hashlib.sha256(out).hexdigest()}")
    print(f"dll32 {len(prefix)} {hashlib.sha256(prefix).hexdigest()}")


if __name__ == "__main__":
    main(sys.argv)
