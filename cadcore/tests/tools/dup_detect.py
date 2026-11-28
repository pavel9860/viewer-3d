#!/usr/bin/env python3
"""Near-duplicate code detector over C++ sources (own implementation, no third-party code).

Each file is tokenised (comments dropped; identifiers, numbers and strings normalised, so renamed
copies match), and every window of W consecutive tokens is hashed. Windows that occur at two or more
places (not overlapping) are merged into blocks. A block is keyed by the hash of its first window and
the two files, independent of line numbers, so moving code does not make it new.

  dup_detect.py SRC_DIR [--window 60] [--min-tokens 120] [--baseline FILE] [--write] [--check]

  (no flags)  prints every duplicate block: files, line ranges, token count
  --write     records the current blocks in the baseline file
  --check     exits 1 when a block is not in the baseline (a NEW near-duplicate); blocks that
              disappeared are reported as resolved
"""
import argparse
import collections
import hashlib
import os
import re
import sys

KEYWORDS = set("""alignas alignof auto bool break case catch char class const consteval constexpr constinit const_cast
continue decltype default delete do double else enum explicit export extern false float for friend goto if inline int long
mutable namespace new noexcept nullptr operator private protected public register reinterpret_cast return short signed sizeof
static static_assert static_cast struct switch template this throw true try typedef typeid typename union unsigned using virtual
void volatile while""".split())
TOKEN = re.compile(r'''//[^\n]*|/\*.*?\*/|R"\((?:.|\n)*?\)"|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|[A-Za-z_]\w*|\d[\w.']*|->|::|<<|>>|[<>=!+\-*/&|^]=|&&|\|\||\+\+|--|\S''', re.S)


def tokens(path):
    text = open(path, encoding="utf-8", errors="replace").read()
    out = []  # (normalised token, line)
    for m in TOKEN.finditer(text):
        t = m.group(0)
        if t.startswith("//") or t.startswith("/*"):
            continue
        line = text.count("\n", 0, m.start()) + 1
        if t[0] == '"' or t.startswith('R"'):
            t = "STR"
        elif t[0] == "'":
            t = "CHR"
        elif t[0].isdigit():
            t = "NUM"
        elif (t[0].isalpha() or t[0] == "_") and t not in KEYWORDS:
            t = "ID"
        out.append((t, line))
    return out


def blocks(root, window, min_tokens):
    files = {}
    for d, _, names in os.walk(root):
        for n in sorted(names):
            if n.endswith((".cpp", ".hpp", ".h", ".cc")):
                p = os.path.join(d, n)
                files[os.path.relpath(p, root)] = tokens(p)
    where = collections.defaultdict(list)  # window hash -> [(file, index)]
    for f, toks in sorted(files.items()):
        seq = [t for t, _ in toks]
        for i in range(len(seq) - window + 1):
            h = hashlib.blake2b(" ".join(seq[i:i + window]).encode(), digest_size=8).hexdigest()
            where[h].append((f, i))
    # pairs of occurrences, merged along diagonals into maximal blocks
    pairs = collections.defaultdict(list)  # (fileA, fileB, delta) -> [(indexA, hash)]
    for h, occ in where.items():
        if len(occ) < 2 or len(occ) > 8:  # more than 8 copies: boilerplate (reported once as a count)
            continue
        for a in range(len(occ)):
            for b in range(a + 1, len(occ)):
                (fa, ia), (fb, ib) = occ[a], occ[b]
                if fa == fb and abs(ia - ib) < window:
                    continue  # overlapping with itself
                pairs[(fa, fb, ib - ia)].append((ia, h))
    out = []
    for (fa, fb, delta), items in pairs.items():
        items.sort()
        start = prev = items[0][0]
        first_hash = items[0][1]
        for ia, h in items[1:] + [(None, None)]:
            if ia is not None and ia == prev + 1:
                prev = ia
                continue
            length = prev - start + window
            if length >= min_tokens:
                ta, tb = files[fa], files[fb]
                out.append({
                    "key": f"{first_hash} {fa} {fb}",
                    "tokens": length,
                    "a": (fa, ta[start][1], ta[prev + window - 1][1]),
                    "b": (fb, tb[start + delta][1], tb[prev + delta + window - 1][1]),
                })
            if ia is not None:
                start = prev = ia
                first_hash = h
    # drop blocks contained in a longer one of the same two files
    out.sort(key=lambda b: -b["tokens"])
    kept = []
    for b in out:
        if not any(k["a"][0] == b["a"][0] and k["b"][0] == b["b"][0] and k["a"][1] <= b["a"][1] and b["a"][2] <= k["a"][2] and
                   k["b"][1] <= b["b"][1] and b["b"][2] <= k["b"][2] for k in kept):
            kept.append(b)
    kept.sort(key=lambda b: (-b["tokens"], b["key"]))
    return kept


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("src")
    ap.add_argument("--window", type=int, default=60)
    ap.add_argument("--min-tokens", type=int, default=120)
    ap.add_argument("--baseline")
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    found = blocks(args.src, args.window, args.min_tokens)
    for b in found:
        print(f"{b['tokens']:5d} tokens  {b['a'][0]}:{b['a'][1]}-{b['a'][2]}  ~  {b['b'][0]}:{b['b'][1]}-{b['b'][2]}")
    print(f"{len(found)} duplicate blocks (window {args.window}, at least {args.min_tokens} tokens)")
    if args.write:
        with open(args.baseline, "w") as f:
            f.write("# key (first window hash, file A, file B) of the near-duplicate blocks accepted so far; tests/tools/dup_detect.py\n")
            for b in sorted(found, key=lambda b: b["key"]):
                f.write(b["key"] + "\n")
    if args.check:
        known = {l.strip() for l in open(args.baseline) if l.strip() and not l.startswith("#")}
        keys = {b["key"] for b in found}
        new = [b for b in found if b["key"] not in known]
        for b in new:
            print(f"NEW  {b['tokens']} tokens  {b['a'][0]}:{b['a'][1]}-{b['a'][2]}  ~  {b['b'][0]}:{b['b'][1]}-{b['b'][2]}", file=sys.stderr)
        print(f"resolved since the baseline: {len(known - keys)}; new: {len(new)}")
        return 1 if new else 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
