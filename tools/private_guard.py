"""Keeps private names out of the public repository (denylist checked by git hooks).

The names live in `.private-names` next to the main checkout's `.git` (git-ignored, never committed): one
name per line, `#` starts a comment. A hit is the whole name, not a part of a longer word. Local paths and
CAD sample files are refused as well.

    python3 -I tools/private_guard.py install              turn the hooks on for this clone and its worktrees
    python3 -I tools/private_guard.py update DIR...        add the file and folder names under DIR to the list
    python3 -I tools/private_guard.py tree [REV]           check every file of a revision
    python3 -I tools/private_guard.py range OLD..NEW       check what the commits of a range add
    (pre-commit, commit-msg FILE and pre-push are called by .githooks)

Reports say where a hit is, not which name it is, so logs do not spread it. Exit status: 0 clean, 1 hits,
2 the check could not run.
"""
import os
import re
import subprocess
import sys

LOCAL_PATH = re.compile(r"/(?:home|Users)/\w+/|/run/media/\w")
CAD_FILE = re.compile(r"\.(?:catpart|catproduct|catdrawing|cgr|3dxml|stp|step|igs|iges|sldprt|sldasm|ipt|iam)$", re.I)
ZERO = re.compile(r"^0+$")


class CannotCheck(Exception):
    """The check could not run: callers must refuse, not pass."""


def git(*args):
    p = subprocess.run(["git", *args], capture_output=True)
    if p.returncode:
        raise CannotCheck("git %s failed: %s" % (args[0], p.stderr.decode("utf-8", "replace").strip()))
    return p.stdout.decode("utf-8", "replace")


def list_path():
    common = git("rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    return os.path.join(os.path.dirname(common), ".private-names")


def load_names(path):
    if not os.path.exists(path):
        raise CannotCheck("no .private-names next to the main checkout's .git (see tools/private_guard.py)")
    with open(path, encoding="utf-8") as f:
        lines = (line.split("#", 1)[0].strip() for line in f)
        return sorted({n for n in lines if n}, key=len, reverse=True)


def name_pattern(names):
    if not names:
        return re.compile(r"(?!)")  # matches nothing
    return re.compile(r"(?<![A-Za-z0-9])(?:%s)(?![A-Za-z0-9])" % "|".join(map(re.escape, names)), re.I)


def check_text(text, where, pattern):
    for n, line in enumerate(text.splitlines(), 1):
        if pattern.search(line):
            yield "%s:%d: private name" % (where, n)
        if LOCAL_PATH.search(line):
            yield "%s:%d: local path" % (where, n)


def check_file_name(path, pattern):
    # a hit's path is itself the private name, so it is not printed
    if pattern.search(path):
        yield "a file name holds a private name"
    if CAD_FILE.search(path):
        yield "a CAD sample file (*%s)" % os.path.splitext(path)[1]


def check_diff(diff, label, pattern):
    """Added lines and added file names of a unified diff (-U0)."""
    path, line, in_hunk = "", 0, False
    for row in diff.splitlines():
        if row.startswith("diff --git "):
            in_hunk = False
        elif not in_hunk and row.startswith("+++ "):
            path = row[4:].strip('"')
            path = path[2:] if path.startswith("b/") else ""
            if path:
                yield from ("%s%s" % (label, h) for h in check_file_name(path, pattern))
        elif row.startswith("Binary files ") and " and b/" in row:
            name = row.split(" and b/", 1)[1].removesuffix(" differ")
            yield from ("%s%s" % (label, h) for h in check_file_name(name, pattern))
        elif row.startswith("@@"):
            in_hunk = True
            line = int(re.search(r"\+(\d+)", row).group(1))
        elif in_hunk and row.startswith("+"):
            shown = "(file)" if pattern.search(path) else path
            for hit in check_text(row[1:], shown, pattern):
                yield "%s%s:%d: %s" % (label, shown, line, hit.rsplit(": ", 1)[1])
            line += 1


DIFF = ("-U0", "--no-color", "--no-ext-diff", "--no-renames")


def check_commits(revs, pattern):
    for c in git("rev-list", "--reverse", *revs).split():
        label = c[:9] + " "
        yield from check_text(git("log", "-1", "--format=%B", c), label + "message", pattern)
        # a merge adds the lines that neither parent has
        merge = len(git("rev-list", "--parents", "-n1", c).split()) > 2
        if merge:
            first = git("diff", *DIFF, c + "^1", c)
            second = set(r for r in git("diff", *DIFF, c + "^2", c).splitlines() if r.startswith("+"))
            rows = [r for r in first.splitlines() if not r.startswith("+") or r.startswith("+++") or r in second]
            yield from check_diff("\n".join(rows), label, pattern)
        else:
            yield from check_diff(git("show", "--format=", *DIFF, c), label, pattern)


def check_tree(rev, pattern):
    for path in git("ls-tree", "-r", "-z", "--name-only", rev).split("\0"):
        if path:
            yield from check_file_name(path, pattern)
    rows = subprocess.run(["git", "grep", "-nIz", "", rev], capture_output=True).stdout.decode("utf-8", "replace")
    for row in rows.splitlines():
        parts = row.split("\0", 2)
        if len(parts) == 3:
            shown = "(file)" if pattern.search(parts[0]) else parts[0]
            for hit in check_text(parts[2], shown, pattern):
                yield "%s:%s: %s" % (shown, parts[1], hit.rsplit(": ", 1)[1])


def pushed_ranges(lines):
    """New commits of each pushed ref that the remote does not have yet (pre-push protocol on stdin)."""
    for row in lines:
        parts = row.split()
        if len(parts) == 4 and not ZERO.match(parts[1]):
            yield [parts[1], "--not", "--remotes"] if ZERO.match(parts[3]) else [parts[1], "^" + parts[3], "--not", "--remotes"]


def update(dirs, path):
    """Adds distinctive names (a digit, '_' or space besides letters, 5+ characters) not already public in HEAD."""
    found = set()
    for d in dirs:
        for _, sub, files in os.walk(d, followlinks=True):
            for n in sub + files:
                stem = n if n in sub else re.sub(r"\.[A-Za-z][A-Za-z0-9]{1,10}$", "", n)
                if len(stem) >= 5 and re.search(r"[A-Za-z]", stem) and re.search(r"[0-9_ ]", stem):
                    found.add(stem)
    old = set(load_names(path)) if os.path.exists(path) else set()
    public = subprocess.run(["git", "grep", "-hI", "", "HEAD"], capture_output=True).stdout.decode("utf-8", "replace")
    new = sorted(n for n in found - old if not name_pattern([n]).search(public))
    with open(path, "a", encoding="utf-8") as f:
        f.writelines(n + "\n" for n in new)
    os.chmod(path, 0o600)
    print("%d names added" % len(new))


def install():
    main = os.path.dirname(list_path())
    # absolute, so worktrees on branches without .githooks are guarded too
    git("config", "core.hooksPath", os.path.join(main, ".githooks"))
    print("hooks on")


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    cmd, args = argv[0], argv[1:]
    if cmd == "install":
        install()
        return 0
    if cmd == "update":
        update(args, list_path())
        return 0
    pattern = name_pattern(load_names(list_path()))
    if cmd == "pre-commit":
        hits = list(check_diff(git("diff", "--cached", *DIFF), "", pattern))
    elif cmd == "commit-msg":
        with open(args[0], encoding="utf-8", errors="replace") as f:
            hits = list(check_text("".join(r for r in f if not r.startswith("#")), "commit message", pattern))
    elif cmd == "pre-push":
        hits = [h for r in pushed_ranges(sys.stdin.read().splitlines()) for h in check_commits(r, pattern)]
    elif cmd == "range":
        hits = list(check_commits(args, pattern))
    elif cmd == "tree":
        hits = list(check_tree(args[0] if args else "HEAD", pattern))
    else:
        print(__doc__)
        return 2
    for h in hits[:50]:
        print("private-guard: " + h, file=sys.stderr)
    if hits:
        print("private-guard: %d hit(s); refused. Use neutral names." % len(hits), file=sys.stderr)
    return 1 if hits else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CannotCheck as e:
        print("private-guard: cannot check: %s" % e, file=sys.stderr)
        sys.exit(2)
