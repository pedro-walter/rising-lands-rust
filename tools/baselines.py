#!/usr/bin/env python3
"""Guard of the committed baselines (P6-10, docs/ORACLE.md): every `*.rec`, `*.hashes`, `*.audio`, `*.pixels` and
`*.saves` under scenarios/.

    python3 -I tools/baselines.py                         check; exit 1 on any difference
    python3 -I tools/baselines.py --add --origin ports    list new baselines (never touches an existing line)

A recording made under the `fixed` rules (a `rules fixed` line in the `.rec`, P6-14) has the origin `fixed`, and only it:
it shows "unchanged", not "as the original". `--add` gives it that origin whatever `--origin` says.

A check fails when
  * a file listed in scenarios/BASELINES is changed or gone, or a baseline is not in the list;
  * a baseline that was there at tag `p6-base`, at the merge base with origin/master (or, on master itself, at
    HEAD and its first parent), or at $BASELINE_REF, is changed or gone now, whatever the list says (but for RERECORDED);
  * one of those commits cannot be read (tag not fetched, shallow clone): what cannot be compared does not pass.
"""
import argparse
import hashlib
import os
import pathlib
import subprocess
import sys

LIST = "scenarios/BASELINES"
SUFFIXES = (".rec", ".hashes", ".audio", ".pixels", ".saves")
TAG = "p6-base"
UPSTREAM = "origin/master"
ORIGINS = ("original", "ports", "unknown", "fixed")
HEADER = "# sha256\tfile\torigin (original, ports, unknown, fixed)\tcommit that last recorded it (tools/baselines.py)\n"
# Recordings of the `fixed` profile that the owner let be made again, by the sha256 of the new file: the one exception to
# "never recorded again". Only for `fixed` ones, which show no more than "unchanged"; an entry for any other does nothing.
# Approved 2026-12-23, after C42, C43 (m01-store-fixed) and the pace of the waves, C40 (m24-waves-fixed, new script).
RERECORDED = {
    "scenarios/m01-store-fixed.hashes":
        "c9f13f770346292a0dcdd558badf2189894070904b110c4a39cec539a998a346",
    "scenarios/m01-store-fixed.pixels":
        "8c42e372c724706ab57be41ac33d183cb0f508f8c68ad47c8d2d8768602cdc88",
    "scenarios/m24-waves-fixed.audio":
        "f2a31c6a703c46e237b40e1e73851e38f2cfb183bd4f323ed92f12401ec9aec2",
    "scenarios/m24-waves-fixed.hashes":
        "c47eaef9efae1f3b41279f1c251885e73c11325dfbb8b2866f9692119bbaa531",
    "scenarios/m24-waves-fixed.pixels":
        "8d17d65d3216d0d3164828defd420ce19ad0cbef05a776f2276ccb3512904be3",
    "scenarios/m24-waves-fixed.rec":
        "2da15280d0e4de17d941fd936b239a359eaa07dac528257a4991741a86e532c2",
}


def git(root, *args):
    """The output of a git command, or None if it fails."""
    r = subprocess.run(["git", "-C", str(root), *args], capture_output=True)
    return r.stdout.decode() if r.returncode == 0 else None


def commit(root, rev):
    out = git(root, "rev-parse", "--verify", "--quiet", f"{rev}^{{commit}}")
    return out and out.strip()


def baselines(root):
    return sorted(p.relative_to(root).as_posix() for p in (root / "scenarios").rglob("*")
                  if p.suffix in SUFFIXES and p.is_file())


def fixed_rules(root, path):
    """Whether the recording of the scenario of `path` was made under the `fixed` rules."""
    try:
        rec = (root / path).with_suffix(".rec").read_text()
    except (FileNotFoundError, UnicodeDecodeError):
        return False
    return "rules fixed" in rec.splitlines()


def approved(root, path, data):
    """Whether this is the new recording of a `fixed` scenario that the owner approved."""
    return RERECORDED.get(path) == hashlib.sha256(data).hexdigest() and fixed_rules(root, path)


def read_list(root):
    entries, errors = {}, []
    try:
        lines = (root / LIST).read_text().splitlines()
    except FileNotFoundError:
        return entries, [f"{LIST} is missing"]
    for n, line in enumerate(lines, 1):
        if not line or line.startswith("#"):
            continue
        f = line.split("\t")
        if len(f) != 4 or f[2] not in ORIGINS:
            errors.append(f"{LIST}:{n}: want sha256, file, origin and commit, separated by tabs")
        elif f[1] in entries:
            errors.append(f"{LIST}:{n}: {f[1]} is listed twice")
        else:
            entries[f[1]] = f[0]
            if (f[2] == "fixed") != fixed_rules(root, f[1]) and (root / f[1]).is_file():
                errors.append(f"{LIST}:{n}: {f[1]} has the origin {f[2]}; `fixed` is for the recordings made under "
                              "the `fixed` rules, and only for them")
    return entries, errors


def check_list(root):
    entries, errors = read_list(root)
    present = baselines(root)
    for path, sha in entries.items():
        if path not in present:
            errors.append(f"gone: {path} is listed in {LIST} but is not there")
        elif hashlib.sha256((root / path).read_bytes()).hexdigest() != sha:
            errors.append(f"changed: {path} does not have the sha256 {LIST} gives it")
    for path in present:
        if path not in entries:
            errors.append(f"not listed: {path} is a new baseline; add it with "
                          "`python3 -I tools/baselines.py --add --origin ports`")
    return errors, len(present)


def references(root):
    """([(name, commit)], errors): the commits whose baselines must still be here unchanged."""
    refs, errors = [], []
    tag = commit(root, f"refs/tags/{TAG}")
    if tag:
        refs.append((f"tag {TAG}", tag))
    else:
        errors.append(f"cannot check: tag {TAG} is not in this clone, so nothing was compared with it "
                      f"(`git fetch origin tag {TAG}`; in CI, checkout with fetch-depth: 0 and push the tag)")
    head = commit(root, "HEAD")
    base = (git(root, "merge-base", "HEAD", UPSTREAM) or "").strip()
    if not head or not base:
        errors.append(f"cannot check: no merge base of HEAD and {UPSTREAM} (not fetched, or a shallow clone)")
    elif base != head:
        refs.append((f"the merge base with {UPSTREAM}", base))
    else:  # on master itself: what is not committed yet, and what the last commit did
        refs.append(("HEAD", head))
        parent = commit(root, "HEAD^1")
        if parent:
            refs.append(("HEAD^1", parent))
        elif (git(root, "rev-parse", "--is-shallow-repository") or "").strip() != "false":
            errors.append("cannot check: the parent of HEAD is not in this shallow clone")
    extra = os.environ.get("BASELINE_REF", "")
    if extra.strip("0"):  # empty, or all zeros for a new branch
        sha = commit(root, extra)
        if sha:
            refs.append(("BASELINE_REF", sha))
        else:
            errors.append(f"cannot check: BASELINE_REF {extra} is not in this clone")
    return refs, errors


def check_history(root):
    refs, errors = references(root)
    seen, compared = set(), []
    for name, sha in refs:
        tree = git(root, "ls-tree", "-r", "-z", sha, "--", "scenarios")
        if tree is None:
            errors.append(f"cannot check: the files of {name} ({sha[:9]}) cannot be read")
            continue
        count = 0
        for entry in filter(None, tree.split("\0")):
            meta, path = entry.split("\t", 1)
            if not path.endswith(SUFFIXES):
                continue
            count += 1
            try:
                data = (root / path).read_bytes()
            except FileNotFoundError:
                what = "removed"
            else:
                blob = hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
                same = blob == meta.split()[2] or approved(root, path, data)
                what = None if same else "recorded again or edited"
            if what and path not in seen:
                seen.add(path)
                errors.append(f"{what}: {path} is not as it was at {name} ({sha[:9]}). A baseline is never "
                              f"recorded again; changing {LIST} too does not make this pass")
        compared.append(f"{count} files of {name} ({sha[:9]})")
    return errors, compared


def add(root, origin):
    entries, errors = read_list(root)
    if errors and (root / LIST).exists():
        sys.exit("\n".join(errors))
    new = [p for p in baselines(root) if p not in entries]
    made = (commit(root, "HEAD") or "unknown")[:7]
    exists = (root / LIST).exists()
    with open(root / LIST, "a") as f:
        if not exists:
            f.write(HEADER)
        for path in new:
            of = "fixed" if fixed_rules(root, path) else origin
            f.write(f"{hashlib.sha256((root / path).read_bytes()).hexdigest()}\t{path}\t{of}\t{made}\n")
            print(f"added {path} ({of})")
    if not new:
        print("nothing to add")


def main():
    ap = argparse.ArgumentParser(description="guard of the committed baselines (docs/ORACLE.md)")
    ap.add_argument("--add", action="store_true", help="list the baselines that are not listed yet")
    ap.add_argument("--origin", choices=("original", "ports", "unknown"), help="with --add")
    ap.add_argument("--root", type=pathlib.Path, default=pathlib.Path(__file__).resolve().parent.parent)
    a = ap.parse_args()
    if a.add:
        if not a.origin:
            ap.error("--add needs --origin")
        return add(a.root, a.origin)
    errors, count = check_list(a.root)
    history, compared = check_history(a.root)
    errors += history
    for e in errors:
        print(f"baselines: {e}", file=sys.stderr)
    if errors:
        sys.exit(1)
    print(f"baselines: {count} files match {LIST}; unchanged: {', '.join(compared)}")


if __name__ == "__main__":
    main()
