#!/usr/bin/env python3
"""Tests of tools/baselines.py, on throw-away git repositories."""
import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

GUARD = pathlib.Path(__file__).resolve().parent / "baselines.py"
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "BASELINE_REF": "",
       "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
       "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid"}


class Guard(unittest.TestCase):
    """A repository with two baselines on master, tagged, then listed; the work is on branch `work`."""

    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.root = self.tmp / "repo"
        (self.root / "scenarios").mkdir(parents=True)
        self.git("init", "-q", "-b", "master")
        self.write("a.rec", "one\n")
        self.write("a.hashes", "two\n")
        self.commit()
        self.git("tag", "-a", "p6-base", "-m", "base")
        self.guard("--add", "--origin", "original")
        self.commit()
        self.publish()
        self.git("switch", "-q", "-c", "work")

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.root), *args], check=True, env=ENV, capture_output=True)

    def write(self, name, text):
        (self.root / "scenarios" / name).write_text(text)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c")

    def publish(self):
        self.git("update-ref", "refs/remotes/origin/master", "HEAD")

    def relist(self):
        (self.root / "scenarios" / "BASELINES").unlink()
        self.guard("--add", "--origin", "original")

    def guard(self, *args, root=None, **env):
        return subprocess.run([sys.executable, "-I", str(GUARD), "--root", str(root or self.root), *args],
                              env={**ENV, **env}, capture_output=True, text=True)

    def passes(self, **kw):
        r = self.guard(**kw)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def fails(self, *words, **kw):
        r = self.guard(**kw)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        for w in words:
            self.assertIn(w, r.stderr)

    def test_unchanged(self):
        self.assertIn("2 files of tag p6-base", self.passes())

    def test_fixed_rules_have_their_own_origin(self):
        self.write("b.rec", "rl-record 1\nrules fixed\n")
        self.write("b.hashes", "x\n")
        self.assertIn("added scenarios/b.hashes (fixed)", self.guard("--add", "--origin", "ports").stdout)
        self.passes()
        listed = self.root / "scenarios" / "BASELINES"
        listed.write_text(listed.read_text().replace("\tfixed\t", "\tports\t"))
        self.fails("scenarios/b.rec has the origin ports")

    def test_changed_file(self):
        self.write("a.rec", "other\n")
        self.fails("changed: scenarios/a.rec", "recorded again or edited: scenarios/a.rec")

    def test_gone_file(self):
        (self.root / "scenarios" / "a.hashes").unlink()
        self.fails("gone: scenarios/a.hashes", "removed: scenarios/a.hashes")

    def test_file_and_list_changed_together(self):
        self.write("a.rec", "other\n")
        self.relist()
        self.commit()
        self.fails("scenarios/a.rec is not as it was at tag p6-base", "does not make this pass")

    def test_file_and_list_removed_together(self):
        (self.root / "scenarios" / "a.rec").unlink()
        self.relist()
        self.fails("removed: scenarios/a.rec")

    def test_new_file(self):
        (self.root / "scenarios" / "mp-pair").mkdir()
        self.write("mp-pair/b.hashes", "three\n")
        self.fails("not listed: scenarios/mp-pair/b.hashes")
        self.guard("--add", "--origin", "ports")
        self.passes()

    def test_new_baseline_is_fixed_once_on_master(self):
        self.write("b.rec", "three\n")
        self.guard("--add", "--origin", "ports")
        self.commit()
        self.publish()
        self.write("b.rec", "four\n")
        self.relist()
        self.fails("scenarios/b.rec is not as it was at HEAD")
        self.commit()
        self.publish()
        self.fails("scenarios/b.rec is not as it was at HEAD^1")
        self.git("switch", "-q", "-c", "later")
        self.write("c.rec", "x\n")
        self.guard("--add", "--origin", "ports")
        self.commit()
        self.publish()
        self.fails("is not as it was at BASELINE_REF", BASELINE_REF="work~1")

    def test_new_baseline_may_be_recorded_again_on_its_branch(self):
        self.write("b.rec", "three\n")
        self.guard("--add", "--origin", "ports")
        self.commit()
        self.write("b.rec", "four\n")
        self.relist()
        self.passes()

    def test_only_the_approved_recording_of_a_fixed_scenario_passes(self):
        self.write("b.rec", "rl-record 1\nrules fixed\n")
        self.write("b.hashes", "old\n")
        self.guard("--add", "--origin", "ports")
        self.commit()
        self.publish()
        self.write("a.hashes", "new\n")
        self.write("b.hashes", "new\n")
        self.relist()
        sha = hashlib.sha256(b"new\n").hexdigest()
        text = GUARD.read_text()
        entries = "".join(f'    "scenarios/{n}.hashes": "{sha}",\n' for n in "ab")
        guard = self.tmp / "guard.py"
        guard.write_text(text.replace("RERECORDED = {\n", "RERECORDED = {\n" + entries))
        self.fails("edited: scenarios/a.hashes", "edited: scenarios/b.hashes")
        run = [sys.executable, "-I", str(guard), "--root", str(self.root)]
        r = subprocess.run(run, env=ENV, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("edited: scenarios/a.hashes", r.stderr)
        self.assertNotIn("b.hashes", r.stderr)
        self.write("b.hashes", "newer\n")
        self.relist()
        self.assertIn("edited: scenarios/b.hashes", subprocess.run(run, env=ENV, capture_output=True, text=True).stderr)

    def test_tag_missing(self):
        self.git("tag", "-d", "p6-base")
        self.fails("cannot check: tag p6-base is not in this clone")

    def test_shallow_clone(self):
        self.git("switch", "-q", "master")
        clone = self.tmp / "clone"
        subprocess.run(["git", "clone", "-q", "--depth", "1", "--no-tags", self.root.as_uri(), str(clone)],
                       check=True, env=ENV, capture_output=True)
        self.fails("tag p6-base is not in this clone", "parent of HEAD is not in this shallow clone", root=clone)

    def test_unknown_extra_reference(self):
        self.fails("BASELINE_REF 1234abc is not in this clone", BASELINE_REF="1234abc")
        self.passes(BASELINE_REF="0" * 40)


if __name__ == "__main__":
    unittest.main()
