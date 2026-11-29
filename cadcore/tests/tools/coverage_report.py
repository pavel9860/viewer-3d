#!/usr/bin/env python3
"""Line coverage of src/ per module, and the code the tests never reach (gcov JSON, no third-party tools).

  coverage_report.py BUILD_DIR SRC_DIR [--functions] [--lines MODULE_OR_FILE] [--json OUT]

BUILD_DIR holds the .gcda files of a -DCADCORE_COVERAGE=ON build after running the tests
(tests/tools/coverage.sh does both). Output: per module executable lines, covered lines, percent;
--functions lists every function with zero calls (dead-code candidates: no test, no corpus file and
no other function reaches it); --lines lists the uncovered line ranges of a module or file.
A line or function the tests never reach is not necessarily dead: it is either untested or unreachable,
and only reading the code tells which. Functions with zero calls whose name is also never mentioned in
another place of src/ are marked UNREFERENCED (dead code).
"""
import argparse
import collections
import glob
import json
import os
import re
import subprocess
import sys


def gcov_records(build):
    gcdas = glob.glob(os.path.join(build, "**", "*.gcda"), recursive=True)
    for gcda in gcdas:
        res = subprocess.run(["gcov", "--json-format", "--stdout", "--demangled-names", gcda], capture_output=True, text=True, cwd=os.path.dirname(gcda))
        for line in res.stdout.splitlines():
            line = line.strip()
            if line.startswith("{"):
                yield json.loads(line)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("build")
    ap.add_argument("src")
    ap.add_argument("--functions", action="store_true")
    ap.add_argument("--lines")
    ap.add_argument("--json")
    args = ap.parse_args()
    src = os.path.realpath(args.src)
    lines = collections.defaultdict(dict)   # file -> line -> count
    funcs = collections.defaultdict(dict)   # file -> (name, start line) -> count
    for rec in gcov_records(args.build):
        cwd = rec.get("current_working_directory", "")
        for f in rec.get("files", []):
            path = os.path.realpath(os.path.join(cwd, f["file"]))
            if not path.startswith(src + os.sep):
                continue
            rel = os.path.relpath(path, src)
            for l in f.get("lines", []):
                lines[rel][l["line_number"]] = lines[rel].get(l["line_number"], 0) + l["count"]
            for fn in f.get("functions", []):
                key = (fn["demangled_name"], fn["start_line"])
                funcs[rel][key] = funcs[rel].get(key, 0) + fn["execution_count"]
    modules = collections.defaultdict(lambda: [0, 0])
    for rel, ls in lines.items():
        mod = os.path.dirname(rel) or "."
        modules[mod][0] += len(ls)
        modules[mod][1] += sum(1 for c in ls.values() if c > 0)
    total = [sum(m[0] for m in modules.values()), sum(m[1] for m in modules.values())]
    print(f"{'module':28s} {'lines':>8s} {'covered':>8s} {'percent':>8s}")
    for mod, (n, c) in sorted(modules.items()):
        print(f"{mod:28s} {n:8d} {c:8d} {100.0 * c / max(n, 1):7.1f}%")
    print(f"{'TOTAL':28s} {total[0]:8d} {total[1]:8d} {100.0 * total[1] / max(total[0], 1):7.1f}%")
    if args.functions:
        text = {}
        for d, _, names in os.walk(src):
            for n in names:
                if n.endswith((".cpp", ".hpp")):
                    text[os.path.join(d, n)] = open(os.path.join(d, n), encoding="utf-8", errors="replace").read()
        everything = "\n".join(text.values())
        print("\nfunctions never called:")
        for rel in sorted(funcs):
            for (name, start), count in sorted(funcs[rel].items(), key=lambda kv: kv[0][1]):
                if count:
                    continue
                bare = re.split(r"[(<]", name.split("::")[-1] if "(" not in name.split("::")[-1] else name.split("(")[0].split("::")[-1])[0]
                mentions = len(re.findall(r"\b" + re.escape(bare) + r"\b", everything)) if bare and re.match(r"\w+$", bare) else 99
                print(f"  {rel}:{start}  {name}" + ("   UNREFERENCED" if mentions <= 1 else ""))
    if args.lines:
        print(f"\nuncovered line ranges in {args.lines}:")
        for rel in sorted(lines):
            if not (rel == args.lines or rel.startswith(args.lines.rstrip("/") + "/")):
                continue
            miss = sorted(n for n, c in lines[rel].items() if c == 0)
            ranges, start, prev = [], None, None
            for n in miss:
                if start is None:
                    start = prev = n
                elif n <= prev + 2:  # blank/brace lines between executable ones do not break a range
                    prev = n
                else:
                    ranges.append((start, prev))
                    start = prev = n
            if start is not None:
                ranges.append((start, prev))
            print(f"  {rel}: " + ", ".join(f"{a}" if a == b else f"{a}-{b}" for a, b in ranges))
    if args.json:
        json.dump({"modules": {m: {"lines": n, "covered": c} for m, (n, c) in modules.items()},
                   "files": {rel: {"lines": len(ls), "covered": sum(1 for c in ls.values() if c)} for rel, ls in lines.items()}},
                  open(args.json, "w"), indent=1, sort_keys=True)


if __name__ == "__main__":
    sys.exit(main())
