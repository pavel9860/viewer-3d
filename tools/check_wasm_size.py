"""Size budget of the WASM modules: python3 -I tools/check_wasm_size.py NAME=FILE... (NAME as in tools/wasm_budgets.tsv).

Exit 1 when a file is larger than its budget, or a name has no budget. To raise a budget on purpose, build, then edit its row in
tools/wasm_budgets.tsv in the same commit as the change that needs the room: recorded = the new size, budget = recorded * 1.1
(rounded up), and say why in the commit message. `--table` prints the rows for the sizes given.
"""
import math
import os
import sys

BUDGETS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wasm_budgets.tsv")


def read_budgets(path=BUDGETS):
    rows = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            name, src, recorded, budget = line.rstrip("\n").split("\t")
            rows[name] = (src, int(recorded), int(budget))
    return rows


def main(argv):
    table = "--table" in argv
    args = [a for a in argv if a != "--table"]
    budgets = read_budgets()
    bad = 0
    for arg in args:
        name, _, path = arg.partition("=")
        size = os.path.getsize(path)
        if table:
            print(f"{name}\t{budgets.get(name, ('?',))[0]}\t{size}\t{math.ceil(size * 1.1)}")
            continue
        if name not in budgets:
            print(f"FAIL {name}: no budget in tools/wasm_budgets.tsv")
            bad += 1
            continue
        _, recorded, budget = budgets[name]
        ok = size <= budget
        bad += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {size} bytes, budget {budget} ({100 * size / budget:.1f} %), recorded {recorded} ({size - recorded:+d})")
    if bad:
        print("a WASM module outgrew its budget: remove what grew it, or raise the budget on purpose (see the README, 'WASM size budgets')")
    return 1 if bad or not args else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
