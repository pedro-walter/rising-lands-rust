#!/usr/bin/env python3
"""Tests of the queue's own rules: python3 -I tools/rlq/test_rlq.py (seconds; no ssh, no cloud, no game data)."""

import importlib.util
import io
import json
import os
import pathlib
import sys
import tempfile
import time
import unittest
import unittest.mock
import urllib.error

TMP = tempfile.TemporaryDirectory()
os.environ["RLQ_DIR"] = TMP.name + "/q"
os.environ["RLQ_CONFIG"] = TMP.name + "/queue.toml"
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("rlq", pathlib.Path(__file__).resolve().parent / "rlq.py")
R = importlib.util.module_from_spec(spec)
spec.loader.exec_module(R)


class Rules(unittest.TestCase):
    def setUp(self):
        self.d = R.Daemon()
        self.d.log = lambda *_: None
        self.local = R.Machine("local", "local", 12, 1e9, src=True)
        self.lan = R.Machine("lan", "lan", 4, 8)
        self.d.machines = {"local": self.local, "lan": self.lan}
        (R.Q / "logs").mkdir(parents=True, exist_ok=True)

    def ran(self, job, m, **result):
        """One attempt of the job's task on machine `m` ends with `result`; returns the task's row."""
        r = self.d.c.execute("select * from tasks where job=?", (job,)).fetchone()
        t = {**json.loads(r["spec"]), "id": r["id"], "job": job, "run": "x", "attempt": r["attempt"]}
        self.d.c.execute("update tasks set state='running', attempt=attempt+1 where id=?", (t["id"],))
        self.d.done.put((m, t, result))
        self.d.collect()
        return self.d.c.execute("select * from tasks where job=?", (job,)).fetchone()

    def job(self, **t):
        return R.submit(self.d.c, "j", [{"name": f"n{time.time_ns()}", "argv": ["true"], "cpu": 1, "mem": 1, **t}])

    def state(self, job):
        return self.d.c.execute("select state from jobs where id=?", (job,)).fetchone()[0]

    def test_exit_0_without_the_expected_output_is_a_failure(self):
        j = self.job(expect=["5 frames identical"])
        self.assertEqual(self.ran(j, self.local, rc=0, secs=1, log="4 frames identical")["state"], "fail")
        self.assertEqual(self.state(j), "fail")

    def test_a_pass_needs_exit_0_too(self):
        j = self.job(expect=["ok"])
        self.assertEqual(self.ran(j, self.local, rc=1, secs=1, log="ok")["state"], "fail")
        j = self.job(expect=["ok"])
        self.assertEqual(self.ran(j, self.local, rc=0, secs=1, log="ok")["state"], "pass")
        self.assertEqual(self.state(j), "pass")

    def test_a_remote_failure_is_confirmed_here(self):
        j = self.job()
        r = self.ran(j, self.lan, rc=1, secs=1)
        self.assertEqual((r["state"], r["pin"]), ("queued", "local"))
        self.assertEqual(self.ran(j, self.local, rc=1, secs=1)["state"], "fail")

    def test_machines_that_disagree_fail_the_job(self):
        j = self.job()
        self.ran(j, self.lan, rc=1, secs=1)
        r = self.ran(j, self.local, rc=0, secs=1)
        self.assertEqual(r["state"], "fail")
        self.assertIn("DISAGREE", r["note"])
        self.assertEqual(self.state(j), "fail")

    def test_a_lost_task_runs_again_and_never_passes_by_itself(self):
        j = self.job()
        for _ in range(4):
            self.assertEqual(self.ran(j, self.lan, infra="gone")["state"], "queued")
        self.assertEqual(self.ran(j, self.local, infra="gone")["state"], "fail")

    def test_the_result_of_a_cancelled_task_is_dropped(self):
        j = self.job()
        t = self.d.c.execute("select * from tasks where job=?", (j,)).fetchone()
        self.d.c.execute("update tasks set state='cancelled' where job=?", (j,))
        self.d.done.put((self.local, {"id": t["id"], "job": j, "run": "x", "name": "n"}, {"rc": 0, "secs": 1}))
        self.d.collect()
        self.assertEqual(self.d.c.execute("select state from tasks where job=?", (j,)).fetchone()[0], "cancelled")

    def placed(self, jobs, free):
        where = {}
        self.d.start = lambda m, t: (where.setdefault(t["job"], m.name), m.running.__setitem__(str(t["id"]), t))
        self.d.local_free = lambda: free
        self.d.schedule()
        return [where.get(j) for j in jobs]

    def test_this_machine_comes_first_then_the_lan(self):
        self.d.c.execute("delete from tasks")
        jobs = [self.job(est=40), self.job(est=30), self.job(est=20)]
        # The two smaller jobs go first and fill this machine.
        self.assertEqual(self.placed(jobs, (2, 100)), ["lan", "local", "local"])

    def test_a_small_job_does_not_wait_for_a_large_one_that_came_a_moment_before(self):
        self.d.c.execute("delete from tasks")
        big = R.submit(self.d.c, "big", [{"name": f"big{i}", "argv": [], "cpu": 1, "mem": 1, "est": 60} for i in range(30)])
        small = self.job(est=5)
        self.assertEqual(self.placed([small, big], (1, 100))[0], "local")
        self.d.c.execute("delete from tasks where job=?", (small,))
        self.local.running.clear()
        self.d.c.execute("update jobs set created=created-1000 where id=?", (big,))
        self.assertEqual(self.placed([big, self.job(est=5)], (1, 100))[0], "local")

    def test_a_slow_host_gets_no_long_task(self):
        self.d.c.execute("delete from tasks")
        self.lan.speed = 0.1
        jobs = [self.job(est=40), self.job(est=2)]
        self.assertEqual(self.placed(jobs, (0, 100)), [None, "lan"])

    def test_a_vm_gets_nothing_new_with_the_cloud_off(self):
        self.d.machines = {"local": self.local, "vm": R.Machine("vm", "cloud", 8, 16)}
        for on, place in ((True, "vm"), (False, None)):
            self.d.c.execute("delete from tasks")
            self.d.cfg["cloud"]["enabled"] = on
            self.assertEqual(self.placed([self.job(est=40)], (0, 100)), [place])
            self.assertEqual(self.d.machines["vm"].running == {}, not on)
            self.d.machines["vm"].running.clear()

    def test_memory_counts_as_well_as_cpus(self):
        self.d.c.execute("delete from tasks")
        self.assertEqual(self.placed([self.job(mem=9), self.job(mem=2)], (12, 3)), [None, "local"])

    def test_cost_counts_running_and_ended_vms_since_the_reset(self):
        c = self.d.c
        c.execute("delete from vms")
        c.execute("insert into vms values('a',1000,4600,'z',0.3), ('b',1000,null,'z',0.6)")
        self.assertAlmostEqual(R.spent(c, now=8200), 0.3 + 1.2)
        R.set_kv(c, "budget_since", 4600)
        self.assertAlmostEqual(R.spent(c, now=8200), 0.6)
        R.set_kv(c, "budget_since", 0)


class Blobs(unittest.TestCase):
    def test_the_same_files_give_the_same_blob_and_unpack_whole(self):
        base = pathlib.Path(TMP.name) / "src"
        (base / "a").mkdir(parents=True, exist_ok=True)
        (base / "a" / "x").write_text("1")
        (base / "-T y").write_text("2")
        s = R.make_blob(base, ["a/x", "-T y"])
        os.utime(base / "a" / "x", (5, 5))
        self.assertEqual(s, R.make_blob(base, ["-T y", "a/x"]))
        d, lock = R.W.unpack(R.Q, s, None, 0)
        self.assertEqual(((d / "a" / "x").read_text(), (d / "-T y").read_text()), ("1", "2"))
        lock.close()

    def test_a_damaged_blob_is_refused(self):
        (R.Q / "blobs").mkdir(parents=True, exist_ok=True)
        (R.Q / "blobs" / ("0" * 64 + ".tar.zst")).write_text("junk")
        with self.assertRaises(RuntimeError):
            R.W.unpack(R.Q, "0" * 64, None, 0)

    def test_the_source_tree_follows_edits_and_removals_and_keeps_the_target(self):
        a, b = pathlib.Path(TMP.name) / "t1", pathlib.Path(TMP.name) / "t2"
        (a / "s").mkdir(parents=True)
        (a / "s" / "keep").write_text("k")
        (a / "s" / "gone").write_text("g")
        (a / "crate" / "src").mkdir(parents=True)
        (a / "crate" / "src" / "lib").write_text("l")
        R.W.sync_tree(a, b)
        (b / "target").mkdir()
        (b / "target" / "o").write_text("built")
        os.utime(b / "s" / "keep", (7, 7))
        (a / "s" / "gone").unlink()
        (a / "crate" / "src" / "lib").unlink()
        (b / "target" / "empty").mkdir()
        (a / "s" / "new").write_text("n")
        R.W.sync_tree(a, b)
        self.assertEqual(sorted(p.name for p in (b / "s").iterdir()), ["keep", "new"])
        self.assertEqual((b / "s" / "keep").stat().st_mtime, 7)
        self.assertTrue((b / "target" / "o").exists() and (b / "target" / "empty").exists())
        self.assertFalse((b / "crate").exists(), "an empty folder stays behind")

    def test_every_fixture_is_in_exactly_one_pack(self):
        fx = pathlib.Path(TMP.name) / "fx"
        for i in range(7):
            (fx / f"0x{i}").mkdir(parents=True)
            for k in range(i + 1):
                (fx / f"0x{i}" / f"{k}.bin").write_bytes(b"x" * 10 * (i + 1))
        packs = R.fixture_packs(None, fx, limit=300)
        files = [f for p in packs for f in p["files"]]
        self.assertEqual(sorted(files), sorted(R.tree_files(fx)))
        self.assertEqual({k: v for p in packs for k, v in p["ports"].items()}, {f"0x{i}": i + 1 for i in range(7)})
        self.assertTrue(all(p["size"] <= 300 or len(p["ports"]) == 1 for p in packs))

    def test_retired_fixtures_are_expected_to_be_left_out(self):
        root = pathlib.Path(TMP.name) / "ledger"
        self.assertEqual(R.retired_fixtures(root), {})
        (root / "inventory").mkdir(parents=True)
        (root / "inventory" / "retired_fixtures.csv").write_text(
            "# why\naddr,calls,reason,test\n0x1,all,\"a, b\",x::y\n0x2,0 12,c,x::z\n")
        gone = R.retired_fixtures(root)
        self.assertEqual(gone, {"0x1": "all", "0x2": {"0", "12"}})
        files = ["0x1/0.bin", "0x1/1.bin", "0x2/0.bin", "0x2/1.bin", "0x2/2.bin", "0x3/0.bin", "0x4/0.bin"]
        self.assertEqual(R.difftest_expects(files, {"0x1": "a", "0x2": "b", "0x3": "c"}, gone),
                         ["0x1 a: all 2 retired", "0x2 b: 2/2 pass, 1 retired", "0x3 c: 1/1 pass"])


class Service(unittest.TestCase):
    def test_it_runs_from_the_main_checkout_not_from_the_callers_worktree(self):
        main = pathlib.Path(TMP.name) / "main"
        self.assertEqual(R.service_script(main), R.HERE / "rlq.py")
        d = main / "tools" / "rlq"
        d.mkdir(parents=True)
        for f in ("rlq.py", "worker.py"):
            (d / f).write_text("")
        self.assertEqual(R.service_script(main), d / "rlq.py")


class Token(unittest.TestCase):
    def call(self, good, code=401):
        """A call of the bucket that answers `code` until the token is `good`; how often it was forgotten."""
        made = [0]

        def token():
            return f"t{made[0]}"

        def forget():
            made[0] += 1

        token.forget = forget

        def urlopen(req, timeout):
            if req.get_header("Authorization") == f"Bearer {good}":
                return io.BytesIO(b"ok")
            raise urllib.error.HTTPError(req.full_url, code, "no", {}, None)

        with unittest.mock.patch.object(R.W.urllib.request, "urlopen", urlopen):
            try:
                return R.W.Gcs("b", token)._call("GET", "http://x.invalid/"), made[0]
            except urllib.error.HTTPError as e:
                return e.code, made[0]

    def test_a_token_that_ended_early_is_asked_for_again_once(self):
        self.assertEqual(self.call("t0"), (b"ok", 0))
        self.assertEqual(self.call("t1"), (b"ok", 1))
        self.assertEqual(self.call("never"), (401, 1))
        self.assertEqual(self.call("t1", code=403), (403, 0))


class Top(unittest.TestCase):
    def setUp(self):
        self.t = R.load("top")

    def test_the_load_is_the_share_between_two_samples(self):
        load = self.t.Load()
        mem = "MemTotal: 2097152 kB\nMemFree: 5 kB\nMemAvailable: 1048576 kB\n"
        load.feed("cpu 10 0 0 90 0 0 0 0\ncpu0 1 1 1 1 1 1 1 1\n" + mem)
        self.assertIsNone(load.cpu)
        load.feed("cpu 40 0 0 150 10 0 0 0\n" + mem)
        self.assertAlmostEqual(load.cpu, 0.3)
        self.assertEqual(load.mem, (1.0, 2.0))

    def test_a_line_is_cut_by_what_shows_and_keeps_its_colour_codes(self):
        line = "ab" + self.t.paint("cdef", "31") + "g"
        self.assertEqual(self.t.clip(line, 4), "ab\x1b[31mcd\x1b[0m")
        self.assertEqual(self.t.plain(line), "abcdefg")


if __name__ == "__main__":
    unittest.main()
