#!/usr/bin/env python3
"""The job queue: runs slow checks on this machine first, then on LAN hosts, then on cloud spot VMs.
How to use it: docs/JOB_QUEUE.md. Standard library only; the state is in local/queue/ of the main checkout.

  rlq run validate [NAME...|all] [--no-difftest] [--no-replay] [--no-twice]   what `rl-tool validate` checks, in parts
  rlq run ci                              what tools/ci-local.sh checks, in parts
  rlq run src [--lane L] -- CMD...        a command in a copy of this source tree (its own target directory)
  rlq run bin [-e K=V]... -- CMD...       a command with the release binaries; {bin} {scen} {game} {work} are directories
     common: --detach  --where local|lan|cloud  --cpu N  --mem GB  --est SECONDS  --timeout SECONDS  --bin-dir DIR
  rlq top [--once]                        live view: the machines, their load and what they run; q quits
  rlq status | wait JOB | log TASK | cancel JOB
  rlq hosts | host add SSH_NAME [--slots N] [--mem GB] | host remove SSH_NAME
  rlq cloud on | off | status | setup | image | stop      rlq budget [BRL | reset]
"""

import argparse
import base64
import concurrent.futures
import contextlib
import fcntl
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import queue
import re
import shlex
import shutil
import signal
import sqlite3
import subprocess
import sys
import tarfile
import threading
import time
import tomllib

HERE = pathlib.Path(__file__).resolve().parent


def git(*a, cwd=HERE):
    return subprocess.run(["git", "-C", str(cwd), *a], check=True, capture_output=True, text=True).stdout.strip()


def load(name):
    """A module next to this file; `python3 -I` does not look there."""
    spec = importlib.util.spec_from_file_location(f"rlq_{name}", HERE / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(m)
    return m


W = load("worker")
MAIN = pathlib.Path(git("rev-parse", "--path-format=absolute", "--git-common-dir")).parent
Q = pathlib.Path(os.environ.get("RLQ_DIR") or MAIN / "local" / "queue")
CONFIG = pathlib.Path(os.environ.get("RLQ_CONFIG") or "~/.config/rising-lands/queue.toml").expanduser()
VM_CPUS = 8
VM_MEM = 14.0
MS_PER_FRAME = 0.0068
FINAL = ("pass", "fail", "cancelled")

DEFAULTS = {
    "local": {"cpus": "0-5,8-13", "slots": 12, "min_free_gb": 4.0, "min_free_disk_gb": 25},
    "hosts": {},
    "cloud": {"enabled": False, "project": "", "bucket": "", "region": "", "zones": [], "service_account": "",
              "image": "rlq-worker", "max_vms": 4,
              # Spot machine types, first choice first, with a careful price in BRL per hour. All have 8 vCPUs.
              "machines": {"c2d-highcpu-8": 0.30, "e2-highcpu-8": 0.65},
              "image_machine": "e2-standard-8", "image_brl_per_hour": 2.5,
              "idle_secs": 300, "max_hours": 6, "start_after_secs": 60},
}


def config():
    c = tomllib.loads(CONFIG.read_text()) if CONFIG.exists() else {}
    out = {k: {**v, **c.get(k, {})} for k, v in DEFAULTS.items()}
    game = c.get("game", {})
    out["game"] = {k: os.path.expanduser(os.environ.get(e) or game.get(k, ""))
                   for k, e in (("install", "RL_INSTALL"), ("disc", "RL_DISC"))}
    return out


# ------------------------------------------------------------------------------------------------ state

SCHEMA = """
create table if not exists jobs(id integer primary key, name text, created real, finished real, state text);
create table if not exists tasks(id integer primary key, job integer, name text, spec text, state text, host text,
  attempt integer default 0, lost integer default 0, started real, finished real, secs real, note text, pin text);
create index if not exists tasks_state on tasks(state);
create table if not exists vms(name text primary key, created real, ended real, zone text, brl real);
create table if not exists stats(name text primary key, secs real);
create table if not exists lazy(key text primary key, spec text, sha text);
create table if not exists kv(k text primary key, v text);
"""


def db():
    Q.mkdir(parents=True, exist_ok=True)
    c = sqlite3.connect(Q / "queue.db", timeout=60, isolation_level=None)
    c.row_factory = sqlite3.Row
    c.execute("pragma journal_mode=wal")
    c.executescript(SCHEMA)
    return c


def kv(c, k, default=None):
    r = c.execute("select v from kv where k=?", (k,)).fetchone()
    return json.loads(r[0]) if r else default


def set_kv(c, k, v):
    c.execute("insert or replace into kv values(?,?)", (k, json.dumps(v)))


def spent(c, now=None):
    """Estimated cost in BRL of every VM since the last `budget reset`."""
    since = kv(c, "budget_since", 0)
    now = now or time.time()
    return sum(max(0, (v["ended"] or now) - max(since, v["created"])) * v["brl"] for v in c.execute("select * from vms")) / 3600


# ------------------------------------------------------------------------------------------------ blobs

def make_blob(base, files):
    """Packs `files` (relative to `base`) into blobs/SHA.tar.zst; the same content always gives the same name."""
    blobs = Q / "blobs"
    blobs.mkdir(parents=True, exist_ok=True)
    tmp = blobs / f"tmp-{os.getpid()}-{threading.get_ident()}"
    names = b"".join(os.fsencode(f) + b"\0" for f in sorted(files))
    tar = ["tar", "-C", str(base), "--null", "--no-recursion", "--verbatim-files-from", "-T", "-", "--mtime=@0",
           "--owner=0", "--group=0", "--numeric-owner", "--mode=u+rwX,go-w", "--format=gnu", "-cf", "-"]
    try:
        with open(tmp, "wb") as out:
            z = subprocess.Popen(["nice", "-n", "19", "zstd", "-q", "-3", "-T4", "-"], stdin=subprocess.PIPE, stdout=out)
            t = subprocess.Popen(tar, stdin=subprocess.PIPE, stdout=z.stdin)
            z.stdin.close()
            t.communicate(names)
            if t.returncode or z.wait():
                raise RuntimeError(f"packing {base} failed")
        sha = W.sha256(tmp)
        tmp.rename(blobs / f"{sha}.tar.zst")
        return sha
    finally:
        tmp.unlink(missing_ok=True)


def lazy_blob(c, base, files):
    """Registers a large blob that is only packed when a machine other than this one needs it."""
    base = pathlib.Path(base)
    h = hashlib.sha256(str(base).encode())
    for f in sorted(files):
        s = (base / f).stat()
        h.update(f"{f}\0{s.st_size}\0{s.st_mtime_ns}\n".encode())
    key = h.hexdigest()
    c.execute("insert or ignore into lazy values(?,?,null)", (key, json.dumps({"base": str(base), "files": sorted(files)})))
    return key


def compat_blob(bin_dir):
    """This machine's C library and what else the release binaries load, for hosts with an older one."""
    libs = {}
    for b in ("rl-tool", "rising-lands"):
        out = subprocess.run(["ldd", str(pathlib.Path(bin_dir) / b)], check=True, capture_output=True, text=True).stdout
        for path in re.findall(r"(/\S+) \(0x", out):
            libs[pathlib.Path(path).name] = pathlib.Path(path).resolve()
    if "ld-linux-x86-64.so.2" not in libs or "libc.so.6" not in libs:
        raise RuntimeError("ldd lists no C library")
    tmp = Q / "tmp" / f"compat-{os.getpid()}-{threading.get_ident()}"
    tmp.mkdir(parents=True)
    try:
        for n, p in libs.items():
            shutil.copyfile(p, tmp / n)
            (tmp / n).chmod(0o755)
        return make_blob(tmp, list(libs))
    finally:
        shutil.rmtree(tmp)


def tree_files(base):
    return [str(p.relative_to(base)) for p in pathlib.Path(base).rglob("*") if p.is_file()]


# ------------------------------------------------------------------------------------------------ submitting

def submit(c, name, tasks):
    c.execute("begin immediate")
    job = c.execute("insert into jobs(name,created,state) values(?,?,'queued')", (name, time.time())).lastrowid
    for t in tasks:
        c.execute("insert into tasks(job,name,spec,state,pin) values(?,?,?,'queued',?)",
                  (job, t["name"], json.dumps(t), t.pop("pin", None)))
    c.execute("commit")
    return job


def source_root():
    return pathlib.Path(git("rev-parse", "--show-toplevel", cwd=os.getcwd()))


def source_blob(root):
    out = subprocess.run(["git", "-C", str(root), "ls-files", "-z", "-co", "--exclude-standard"], check=True,
                         capture_output=True).stdout
    files = [f for f in out.decode().split("\0") if f and (root / f).is_file()]
    return make_blob(root, files)


def bin_blobs(root, bin_dir):
    d = pathlib.Path(bin_dir) if bin_dir else root / "target" / "release"
    for b in ("rl-tool", "rising-lands"):
        if not (d / b).is_file():
            sys.exit(f"rlq: {d / b} not found: cargo build --release --workspace first")
    scen = root / "scenarios"
    return {"bin": make_blob(d, ["rl-tool", "rising-lands"]), "scen": make_blob(scen, tree_files(scen))}


def game_paths(cfg):
    g = {k: pathlib.Path(v) for k, v in cfg["game"].items() if v}
    if len(g) < 2 or not all(p.is_dir() for p in g.values()):
        sys.exit(f"rlq: set RL_INSTALL and RL_DISC, or [game] install and disc in {CONFIG}")
    if not g["install"].resolve().is_relative_to(g["disc"].resolve()):
        sys.exit("rlq: RL_INSTALL must be inside RL_DISC, so that one copy serves both")
    return g


def game_task(c, cfg):
    g = game_paths(cfg)
    disc = g["disc"].resolve()
    rel = g["install"].resolve().relative_to(disc)
    return {"lazy": {"game": lazy_blob(c, disc, tree_files(disc))},
            "env": {"RL_DISC": "{game}", "RL_INSTALL": "{game}/" + str(rel)}}


def fixture_packs(c, fixtures, limit=300 << 20):
    """Port directories grouped into packs of about `limit` bytes: (lazy key, {address: file count}, sizes)."""
    dirs = []
    for d in fixtures.iterdir():
        if d.is_dir():
            f = {p.name: p.stat().st_size for p in d.iterdir() if re.fullmatch(r"\d+\.bin", p.name)}
            if f:
                dirs.append((sum(f.values()), d.name, f))
    packs = []
    for size, name, f in sorted(dirs, key=lambda x: (-x[0], x[1])):
        room = next((p for p in packs if p["size"] + size <= limit), None)
        if room is None:
            room = {"size": 0, "ports": {}, "files": [], "sizes": []}
            packs.append(room)
        room["size"] += size
        room["ports"][name] = len(f)
        room["files"] += [f"{name}/{x}" for x in f]
        room["sizes"] += f.values()
    return packs


def retired_fixtures(root):
    """The ledger of rl-tool (retired.rs): address -> the file numbers it leaves out, or "all"."""
    ledger = root / "inventory" / "retired_fixtures.csv"
    rows = [x for x in ledger.read_text().splitlines() if x and not x.startswith("#")] if ledger.is_file() else []
    cells = (x.split(",")[:2] for x in rows[1:])
    return {addr: calls if calls == "all" else set(calls.split()) for addr, calls in cells}


def difftest_expects(files, ports, retired):
    """What rl-tool prints when every fixture of `files` ("0x401000/3.bin") passes: one line for each port."""
    count = {}
    for f in files:
        addr, n = f.removesuffix(".bin").split("/")
        gone = retired.get(addr, ())
        left, out = count.get(addr, (0, 0))
        count[addr] = (left, out + 1) if gone == "all" or n in gone else (left + 1, out)
    return [f"{q} {ports[q]}: " + (f"{n}/{n} pass" + (f", {out} retired" if out else "") if n else f"all {out} retired")
            for q, (n, out) in count.items() if q in ports]


def validate_tasks(c, cfg, root, a):
    blobs = bin_blobs(root, a.bin_dir)
    game = game_task(c, cfg)
    scen = root / "scenarios"
    have = sorted(p.stem for p in scen.glob("*.rec"))
    names = have if not a.names or "all" in a.names else a.names
    if bad := [n for n in names if n not in have]:
        sys.exit(f"rlq: no scenario {', '.join(bad)}")
    tasks = []
    for n in names:
        frames = sum(1 for x in (scen / f"{n}.hashes").read_text().splitlines() if x.strip())
        ticks = len((scen / f"{n}.audio").read_text().splitlines()) if (scen / f"{n}.audio").is_file() else 0
        for tag, off, skip in (("run0", "--no-twice", a.no_replay), ("run1", "--no-replay", a.no_twice)):
            if not skip:
                tasks.append({
                    "name": f"replay {n} {tag}", "blobs": blobs, **game, "cpu": 1, "mem": 0.7,
                    "est": 1 + frames * MS_PER_FRAME, "timeout": 1200,
                    "argv": ["{bin}/rl-tool", "validate", "--no-difftest", off, "-j", "1", "--scenarios", "{scen}",
                             "--work", "{work}", n],
                    "expect": [f"{n} [{tag}]: {frames} frames identical to {n}.hashes",
                               f"{n} [{tag}]: audio {ticks} ticks identical to {n}.audio",
                               *(f"{n} [{tag}]: {k} identical to {n}.{k}" for k in ("pixels", "saves")
                                 if (scen / f"{n}.{k}").is_file())]})
    if not a.no_difftest:
        fixtures = MAIN / "local" / "fixtures"
        exe = (pathlib.Path(a.bin_dir) if a.bin_dir else root / "target" / "release") / "rl-tool"
        out = subprocess.run([exe, "difftest", "--dir", "/nonexistent"], capture_output=True, text=True).stdout
        ports = dict(re.match(r"(0x[0-9a-f]+) (\S+):", x).groups() for x in out.splitlines() if x.startswith("0x"))
        if len(ports) < 1000:
            sys.exit(f"rlq: rl-tool lists only {len(ports)} ports")
        retired, packs = retired_fixtures(root), fixture_packs(c, fixtures)
        if lost := sorted(q for p in packs for q in p["ports"] if q not in ports and retired.get(q) != "all"):
            sys.exit("rlq: fixtures without a port, and not in inventory/retired_fixtures.csv: " + " ".join(lost))
        for i, p in enumerate(packs):
            run = {q: n for q, n in p["ports"].items() if q in ports}
            if not run:
                continue
            threads = 4 if p["size"] > 600 << 20 else 2
            top = sum(sorted(p["sizes"], reverse=True)[:threads])
            tasks.append({
                "name": f"difftest pack {i} ({len(run)} ports, {p['size'] >> 20} MB)", "blobs": {"bin": blobs["bin"]},
                "lazy": {"fix": lazy_blob(c, fixtures, p["files"])}, "cpu": threads,
                "mem": 0.3 + 3 * min(top, 2 << 30) / (1 << 30), "est": 1 + p["size"] / (60 << 20), "timeout": 1200,
                "argv": ["{bin}/rl-tool", "difftest", "--dir", "{fix}", "-j", str(threads), *sorted(run)],
                "expect": difftest_expects(p["files"], ports, retired)})
    return tasks


def ci_tasks(root):
    src = {"src": source_blob(root)}
    text = (root / "tools" / "ci-local.sh").read_text()
    # The steps come from ci-local.sh itself, so that the two cannot drift apart.
    steps = re.findall(r'^step "([^"]+)" (.+)$', text, re.M)
    if not steps or len(re.findall(r"^\s*step ", text, re.M)) != len(steps) + text.count('  step "coverage"'):
        sys.exit("rlq: cannot read the steps of tools/ci-local.sh")
    quick, tasks = [], []
    for name, cmd in steps:
        if name in ("clippy", "test"):
            tasks.append({"name": name, "blobs": src, "lane": name, "src": True, "cpu": 6, "mem": 5, "est": 120,
                          "timeout": 2400, "cwd": "{ws}", "argv": ["bash", "-euo", "pipefail", "-c", cmd]})
        elif name == "baselines":  # it reads git history, which the copy lacks: run now, in the checkout
            r = subprocess.run(["bash", "-c", cmd], cwd=root, capture_output=True, text=True)
            quick.append(f'echo "== {name}"; printf %s {shlex.quote(r.stdout + r.stderr)}; '
                         + ("true" if r.returncode == 0 else "false"))
        else:
            quick.append(f'echo "== {name}"; {cmd}')
    tasks.append({"name": "quick checks", "blobs": src, "lane": "quick", "src": True, "cpu": 1, "mem": 0.5, "est": 15,
                  "timeout": 600, "cwd": "{ws}", "argv": ["bash", "-euo", "pipefail", "-c", "\n".join(quick)]})
    return tasks


# ------------------------------------------------------------------------------------------------ machines

class Machine:
    """A place to run tasks: this machine, a LAN host or a cloud VM."""

    def __init__(self, name, kind, cpus, mem, speed=1.0, src=False, order=0):
        self.name, self.kind, self.cpus, self.mem = name, kind, cpus, mem
        self.speed, self.src, self.order = speed, src, order
        self.running = {}  # run id -> task
        self.down_until = 0.0

    def used(self, what):
        return sum(t[what] for t in self.running.values())


class Lost(Exception):
    """The machine failed, not the task."""


class Daemon:
    def __init__(self):
        self.c = db()
        self.cfg = config()
        self.done = queue.Queue()
        self.procs = {}
        self.machines = {}
        self.blob_locks = {}
        self.compat = {}  # sha of the binaries -> sha of the libraries they load
        self.guard = threading.Lock()
        self.cpu_prev = None
        self.external = 0.0
        self.cloud = None
        self.stopping = False
        self.stamp = 0.0

    def log(self, msg):
        print(time.strftime("%m-%d %H:%M:%S"), msg, flush=True)

    # -------------------------------------------------------------------------------- main loop

    def run(self):
        signal.signal(signal.SIGTERM, lambda *_: setattr(self, "stopping", True))
        for d in ("tmp", "logs", "blobs", "un", "ws"):
            (Q / d).mkdir(parents=True, exist_ok=True)
        self.c.execute("update tasks set state='queued', host=null where state='running'")
        self.log("queue started")
        idle_since = time.time()
        while not self.stopping:
            self.refresh()
            self.collect()
            self.cancelled()
            self.schedule()
            busy = self.c.execute("select count(*) from tasks where state in ('queued','running')").fetchone()[0]
            if busy or any(m.kind == "cloud" for m in self.machines.values()):
                idle_since = time.time()
            elif time.time() - idle_since > 900:
                break
            time.sleep(0.5)
        for p in list(self.procs.values()):
            with contextlib.suppress(OSError):
                p.stdin.close()
        time.sleep(1)
        self.log("queue stopped")

    def refresh(self):
        """The configuration, the machines and how busy this one is with other work."""
        now = time.time()
        if now - self.stamp < 2:
            return
        self.stamp = now
        try:
            self.cfg = config()
        except (OSError, tomllib.TOMLDecodeError) as e:
            self.log(f"config not read: {e}")
        cfg = self.cfg
        want = {"local": Machine("local", "local", cfg["local"]["slots"], 1e9, src=True)}
        for i, (n, h) in enumerate(cfg["hosts"].items()):
            if h.get("enabled", True):
                want[n] = Machine(n, "lan", h.get("slots", 1), h.get("mem_gb", 1), h.get("speed", 0.5),
                                  h.get("src", False), 1 + i)
        for n, m in want.items():
            old = self.machines.get(n)
            if old:
                old.cpus, old.mem, old.speed, old.src = m.cpus, m.mem, m.speed, m.src
            else:
                self.machines[n] = m
        for n, m in list(self.machines.items()):
            if m.kind != "cloud" and n not in want and not m.running:
                del self.machines[n]
        c = cfg["cloud"]
        if c["enabled"] and c["project"] and self.cloud is None:
            self.cloud = Cloud(self)
        if self.cloud:
            self.cloud.sync_machines()
        # CPU time that is not the queue's: other builds, the game, the desktop.
        f = [int(x) for x in open("/proc/stat").readline().split()[1:9]]
        total, idle = sum(f), f[3] + f[4]
        if self.cpu_prev:
            dt, di = total - self.cpu_prev[0], idle - self.cpu_prev[1]
            busy = (1 - di / max(1, dt)) * os.cpu_count()
            other = max(0.0, busy - self.machines["local"].used("cpu"))
            self.external = 0.6 * self.external + 0.4 * other
        self.cpu_prev = (total, idle)

    def local_free(self):
        """CPUs and GB of memory the queue may still take here."""
        m = self.machines["local"]
        cores = min(m.cpus - m.used("cpu"), os.cpu_count() - 2 - round(self.external) - m.used("cpu"))
        avail = next(int(x.split()[1]) for x in open("/proc/meminfo") if x.startswith("MemAvailable")) / (1 << 20)
        # A task that just started does not use its memory yet: count half of what runs as still to come.
        return cores, avail - self.cfg["local"]["min_free_gb"] - 0.5 * m.used("mem")

    # -------------------------------------------------------------------------------- scheduling

    def est(self, t):
        r = self.c.execute("select secs from stats where name=?", (t["name"],)).fetchone()
        return r[0] if r else t.get("est", 60)

    def schedule(self):
        rows = self.c.execute("select * from tasks where state='queued'").fetchall()
        tasks = []
        for r in rows:
            t = json.loads(r["spec"])
            t.update(id=r["id"], attempt=r["attempt"], pin=r["pin"] or t.get("where"), secs=self.est(t), job=r["job"])
            tasks.append(t)
        # A job with little left to do goes before a large one, unless that one has waited longer than the difference;
        # inside a job the longest part goes first.
        rank = {}
        for t in tasks:
            rank[t["job"]] = rank.get(t["job"], 0) + t["secs"] * t["cpu"] / self.cfg["local"]["slots"]
        for j in rank:
            rank[j] -= time.time() - self.c.execute("select created from jobs where id=?", (j,)).fetchone()[0]
        tasks.sort(key=lambda t: (rank[t["job"]], -t["secs"]))
        cpus, mem = self.local_free()
        disk = shutil.disk_usage(Q).free / (1 << 30)
        now = time.time()
        left = []
        for t in tasks:  # this machine first
            fits = t["cpu"] <= cpus and t["mem"] <= mem and t["pin"] in (None, "local")
            if fits and not (t.get("src") and (disk < self.cfg["local"]["min_free_disk_gb"] or self.lane_busy("local", t))):
                self.start(self.machines["local"], t)
                cpus -= t["cpu"]
                mem -= t["mem"]
            else:
                left.append(t)
        backlog = sum(t["secs"] * t["cpu"] for t in left) / self.cfg["local"]["slots"]
        # With the cloud off its VMs end what they run and get nothing new.
        off = "local" if self.cfg["cloud"]["enabled"] else "cloud"
        others = sorted((m for m in self.machines.values() if m.kind not in ("local", off) and m.down_until < now),
                        key=lambda m: (m.kind == "cloud", m.order, m.name))
        rest = []
        for t in left:
            for m in others:
                if t["pin"] not in (None, m.kind) or t.get("src") and (not m.src or self.lane_busy(m.name, t)):
                    continue
                if t["cpu"] > m.cpus - m.used("cpu") or t["mem"] > m.mem - m.used("mem"):
                    continue
                # A slow host must not be what everyone waits for in the end.
                if m.kind == "lan" and t["pin"] != "lan" and t["secs"] / m.speed > max(45, 1.5 * backlog):
                    continue
                self.start(m, t)
                break
            else:
                rest.append(t)
        if self.cloud:
            self.cloud.want([t for t in rest if t["pin"] in (None, "cloud")], backlog)

    def lane_busy(self, machine, t):
        return any(o.get("lane") == t.get("lane") for o in self.machines[machine].running.values())

    def start(self, m, t):
        t["run"] = f"t{t['id']}a{t['attempt'] + 1}-{int(time.time())}"
        t["began"] = time.time()
        m.running[t["run"]] = t
        self.c.execute("update tasks set state='running', host=?, attempt=attempt+1, started=?, note=null where id=?",
                       (m.name, time.time(), t["id"]))
        self.c.execute("update jobs set state='running' where id=? and state='queued'", (t["job"],))
        threading.Thread(target=self.carry, args=(m, t), daemon=True).start()

    # -------------------------------------------------------------------------------- running one task (threads)

    def carry(self, m, t):
        try:
            r = {"local": self.on_local, "lan": self.on_lan, "cloud": self.on_cloud}[m.kind](m, t)
        except Lost as e:
            r = {"infra": str(e)}
        except Exception as e:
            r = {"infra": f"{type(e).__name__}: {e}"}
        self.done.put((m, t, r))

    def message(self, t, blobs, **more):
        keys = ("run", "argv", "env", "cwd", "lane", "timeout")
        return {**{k: t[k] for k in keys if k in t}, "blobs": blobs, **more}

    def pack(self, key):
        """The sha of a lazy blob, packed now if it is not yet."""
        with self.guard:
            lock = self.blob_locks.setdefault(key, threading.Lock())
        with lock:
            c = db()
            try:
                spec, sha = c.execute("select spec, sha from lazy where key=?", (key,)).fetchone()
                if not sha or not (Q / "blobs" / f"{sha}.tar.zst").exists():
                    spec = json.loads(spec)
                    sha = make_blob(spec["base"], spec["files"])
                    c.execute("update lazy set sha=? where key=?", (sha, key))
                return sha
            finally:
                c.close()

    def all_blobs(self, t):
        return {**t.get("blobs", {}), **{n: self.pack(k) for n, k in t.get("lazy", {}).items()}}

    def talk(self, t, cmd, msg):
        p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.procs[t["run"]] = p
        err = []
        th = threading.Thread(target=lambda: err.append(p.stderr.read()), daemon=True)
        th.start()
        try:
            p.stdin.write(json.dumps(msg).encode() + b"\n")
            p.stdin.flush()
            out = p.stdout.read().decode("utf-8", "replace")
            p.wait()
        except OSError as e:
            raise Lost(f"connection: {e}") from None
        finally:
            self.procs.pop(t["run"], None)
        log, mark, result = out.rpartition("\nRLQ-RESULT ")
        if not mark:
            th.join(2)
            raise Lost(f"no result: {b''.join(err).decode('utf-8', 'replace').strip()[-300:]}")
        return {**json.loads(result), "log": log}

    def on_local(self, m, t):
        c = db()
        paths = {n: json.loads(c.execute("select spec from lazy where key=?", (k,)).fetchone()[0])["base"]
                 for n, k in t.get("lazy", {}).items()}
        c.close()
        msg = self.message(t, t.get("blobs", {}), paths=paths, cpus=self.cfg["local"]["cpus"])
        return self.talk(t, ["ionice", "-c", "3", sys.executable, "-I", str(HERE / "worker.py"), "exec", str(Q)], msg)

    def on_lan(self, m, t):
        h = self.cfg["hosts"][m.name]
        root = h.get("root", ".cache/rlq")
        ssh = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=10",
               "-o", "ServerAliveCountMax=3"]
        blobs = self.all_blobs(t)
        if h.get("compat") and "bin" in blobs:
            d, held = W.unpack(Q, blobs["bin"], None, 0)
            with self.guard:
                if (Q / "blobs" / f"{self.compat.get(blobs['bin'])}.tar.zst").exists() is False:
                    self.compat[blobs["bin"]] = compat_blob(d)
            held.close()
            blobs["compat"] = self.compat[blobs["bin"]]
        with self.guard:
            lock = self.blob_locks.setdefault(m.name, threading.Lock())
        with lock:
            files = [str(Q / "blobs" / f"{s}.tar.zst") for s in dict.fromkeys(blobs.values())]
            r = subprocess.run([*ssh, m.name, f"mkdir -p {root}/blobs {root}/un"], capture_output=True, text=True)
            if r.returncode:
                raise Lost(f"ssh: {r.stderr.strip()[-200:]}")
            for src, dst in ((files, "blobs/"), ([str(HERE / "worker.py")], "")):
                r = subprocess.run(["rsync", "-t", "--partial", "-e", " ".join(ssh), *src, f"{m.name}:{root}/{dst}"],
                                   capture_output=True, text=True)
                if r.returncode:
                    raise Lost(f"rsync: {r.stderr.strip()[-200:]}")
        msg = self.message(t, blobs, keep_free=int(h.get("keep_free_gb", 5)) << 30)
        return self.talk(t, [*ssh, m.name, f"nice -n 19 python3 -I {root}/worker.py exec {root}"], msg)

    def on_cloud(self, m, t):
        return self.cloud.run_task(m, t, self.message(t, self.all_blobs(t)))

    # -------------------------------------------------------------------------------- results

    def collect(self):
        while True:
            try:
                m, t, r = self.done.get_nowait()
            except queue.Empty:
                return
            m.running.pop(t["run"], None)
            row = self.c.execute("select * from tasks where id=?", (t["id"],)).fetchone()
            if row["state"] != "running":  # cancelled meanwhile
                continue
            text = r.pop("log", "")
            (Q / "logs" / f"{t['id']}.a{row['attempt']}.log").write_text(text)
            where = f"{t['name']} on {m.name}"
            if "infra" in r:
                self.log(f"lost: {where}: {r['infra']}")
                if m.kind != "local":
                    m.down_until = time.time() + 60
                if row["lost"] >= 4:
                    self.finish(t, "fail", r, f"never ran to its end, last on {m.name}: {r['infra']}")
                else:
                    self.c.execute("update tasks set state='queued', host=null, lost=lost+1, note=?, pin=? where id=?",
                                   (f"lost on {m.name}: {r['infra']}"[:400],
                                    None if row["lost"] < 2 or t.get("where") else "local", t["id"]))
                continue
            missing = [e for e in t.get("expect", []) if e not in text]
            good = r["rc"] == 0 and not missing
            why = "" if good else r.get("why") or (f"exit {r['rc']}" if r["rc"] else f"output lacks: {missing[0]}")
            self.log(f"{'pass' if good else 'FAIL'}: {where} ({r['secs']:.0f} s) {why}")
            before = kv(self.c, f"failed-{t['id']}")
            if good and before:
                # The same bytes gave two answers. That is a finding, never a pass.
                self.finish(t, "fail", r, f"MACHINES DISAGREE: passed on {m.name}, but {before}")
            elif good:
                speed = m.speed if m.kind == "lan" else 1.0
                self.c.execute("insert into stats values(?,?) on conflict(name) do update set secs=0.5*secs+0.5*excluded.secs",
                               (t["name"], r["secs"] * speed))
                self.finish(t, "pass", r, None)
            elif m.kind != "local" and not before and t.get("where") in (None, "local"):
                set_kv(self.c, f"failed-{t['id']}", f"failed on {m.name}: {why} (attempt {row['attempt']})")
                self.c.execute("update tasks set state='queued', host=null, pin='local', note=? where id=?",
                               (f"failed on {m.name} ({why}); running here to confirm", t["id"]))
            else:
                self.finish(t, "fail", r, f"{why}" + (f"; also {before}" if before else ""))

    def finish(self, t, state, r, note):
        now = time.time()
        self.c.execute("update tasks set state=?, finished=?, secs=?, note=? where id=?", (state, now, r.get("secs"), note, t["id"]))
        self.close_job(t["job"])

    def close_job(self, job):
        s = [r[0] for r in self.c.execute("select state from tasks where job=?", (job,))]
        if all(x in FINAL for x in s):
            state = "fail" if "fail" in s else "cancelled" if "cancelled" in s else "pass"
            self.c.execute("update jobs set state=?, finished=? where id=? and finished is null", (state, time.time(), job))

    def cancelled(self):
        for m in self.machines.values():
            for run, t in list(m.running.items()):
                if self.c.execute("select state from tasks where id=?", (t["id"],)).fetchone()[0] == "cancelled":
                    t["cancelled"] = True
                    p = self.procs.get(run)
                    if p:
                        with contextlib.suppress(OSError):
                            p.stdin.close()


# ------------------------------------------------------------------------------------------------ cloud

def gcloud(cfg, *a, timeout=300, check=True):
    r = subprocess.run(["gcloud", *a, "--project", cfg["project"], "--quiet"], capture_output=True, text=True, timeout=timeout)
    if check and r.returncode:
        raise RuntimeError(f"gcloud {' '.join(a[:4])}: {(r.stderr or r.stdout).strip()[-400:]}")
    return r.stdout


def user_token():
    state = {"t": "", "until": 0.0}
    lock = threading.Lock()

    def token():
        with lock:
            if time.time() > state["until"]:
                state["t"] = subprocess.run(["gcloud", "auth", "print-access-token"], check=True, capture_output=True,
                                            text=True, timeout=60).stdout.strip()
                state["until"] = time.time() + 1800
            return state["t"]

    token.forget = lambda: state.update(until=0.0)
    return token


def lock_hash(root):
    """What the workers' disk image must agree with: the toolchain and the locked crates."""
    h = hashlib.sha256((root / "rust-toolchain.toml").read_bytes() + (root / "Cargo.lock").read_bytes())
    return h.hexdigest()[:12]


class Cloud:
    """The spot VMs: started when work waits, up to the quota and the budget; they delete themselves when idle."""

    def __init__(self, daemon):
        self.d = daemon
        self.gcs = W.Gcs(daemon.cfg["cloud"]["bucket"], user_token())
        self.vms = {}  # name -> {"state": starting|up|gone, "zone": .., "created": ..}
        self.results = {}
        self.demand = 0
        self.lock = threading.Lock()
        self.sent = {}
        self.pool = concurrent.futures.ThreadPoolExecutor(8)
        self.note = "starting"
        self.token_ok = time.time()
        threading.Thread(target=self.loop, daemon=True).start()

    @property
    def cfg(self):
        return self.d.cfg["cloud"]

    def want(self, tasks, backlog):
        """Called by the scheduler with what found no free machine. Sets how many VMs that is worth."""
        pinned = [t for t in tasks if t["pin"] == "cloud"]
        if not self.cfg["enabled"]:
            self.demand = 0
            return
        if not pinned and backlog < self.cfg["start_after_secs"]:
            self.demand = 0
            return
        # Enough VMs to finish what waits in about four minutes, one per source task that needs its own.
        work = sum(t["secs"] * t["cpu"] for t in tasks) / (VM_CPUS * 240)
        self.demand = max(1 if tasks else 0, min(len(tasks), round(work + 0.49)))

    def sync_machines(self):
        with self.lock:
            for n, v in self.vms.items():
                if v["state"] == "up" and n not in self.d.machines:
                    self.d.machines[n] = Machine(n, "cloud", VM_CPUS, VM_MEM, src=v["src"])
                elif v["state"] == "gone" and n in self.d.machines and not self.d.machines[n].running:
                    del self.d.machines[n]

    def loop(self):
        c = db()
        last_list = 0.0
        while not self.d.stopping:
            try:
                starting = [v for v in self.vms.values() if v["state"] != "gone"]
                if starting or self.demand or time.time() - last_list > 300:
                    if time.time() - last_list > 20:
                        last_list = time.time()
                        self.poll_vms(c)
                    if any(v["state"] == "up" for v in self.vms.values()):
                        self.poll_results()
                    if self.demand:
                        self.launch(c)
            except Exception as e:
                self.note = f"{type(e).__name__}: {e}"[-400:]
                self.d.log(f"cloud: {self.note}")
                time.sleep(20)
            set_kv(c, "cloud_note", self.note)
            time.sleep(1.5)

    def poll_vms(self, c):
        out = gcloud(self.cfg, "compute", "instances", "list", "--filter", "labels.purpose=rlq",
                     "--format", "csv[no-heading](name,status,zone.basename(),labels.src,machineType.basename())")
        now = time.time()
        live = {}
        for line in out.splitlines():
            n, status, zone, src, machine = line.split(",")
            if status in ("PROVISIONING", "STAGING", "RUNNING"):
                live[n] = (zone, src, machine)
        beats = {x.split("/", 1)[1] for x in self.gcs.list("hb/")} if live else set()
        with self.lock:
            for n, (zone, src, _) in live.items():
                v = self.vms.setdefault(n, {"state": "starting", "created": now, "src": src == lock_hash(MAIN)})
                v["zone"] = zone
                if n in beats and v["state"] == "starting":
                    v["state"] = "up"
                    self.d.log(f"cloud: {n} is up")
            for n, v in self.vms.items():
                if v["state"] != "gone" and n not in live and now - v["created"] > 90:
                    v["state"] = "gone"
                    self.d.log(f"cloud: {n} is gone")
        for n in live:
            c.execute("insert or ignore into vms values(?,?,null,?,?)", (n, now, live[n][0], self.cfg["machines"].get(live[n][2], 1.0)))
        for r in c.execute("select name, created from vms where ended is null and name not like 'rlq-image-%'").fetchall():
            if r["name"] not in live and now - r["created"] > 90:
                c.execute("update vms set ended=? where name=?", (now, r["name"]))
        budget = kv(c, "budget", 0)
        if live and spent(c) >= budget:
            self.d.log("cloud: the budget is used up, deleting the VMs")
            stop_vms(self.cfg)

    def poll_results(self):
        def one(name):
            r = json.loads(self.gcs.get(name))
            with self.lock:
                self.results[name[4:-5]] = r
            self.gcs.delete(name)

        # Side by side: the bucket is far away and every call takes a good part of a second.
        list(self.pool.map(one, self.gcs.list("out/")))

    def launch(self, c):
        cfg = self.cfg
        up = [n for n, v in self.vms.items() if v["state"] != "gone"]
        n = min(self.demand - sum(1 for x in up if self.vms[x]["state"] == "starting"), cfg["max_vms"] - len(up))
        if n <= 0:
            self.note = f"{len(up)} VMs"
            return
        budget, used = kv(c, "budget", 0), spent(c)
        # Every VM, the new ones too, must be able to work for another half hour.
        n = min(n, int((budget - used) / (0.5 * max(cfg["machines"].values()))) - len(up))
        if n <= 0:
            self.note = f"budget: R${used:.2f} of R${budget:.2f} used, no new VMs"
            return
        n = min(n, self.quota())
        if n <= 0:
            self.note = "quota: no room for another VM"
            time.sleep(15)
            return
        image = json.loads(gcloud(cfg, "compute", "images", "describe-from-family", cfg["image"], "--format", "json"))
        src = image.get("labels", {}).get("lock", "")
        for _ in range(n):
            name = f"rlq-{time.strftime('%m%d%H%M%S')}-{os.urandom(2).hex()}"
            for machine, zone in [(m, z) for m in cfg["machines"] for z in cfg["zones"]]:
                try:
                    c.execute("insert or ignore into vms values(?,?,null,?,?)", (name, time.time(), zone, cfg["machines"][machine]))
                    gcloud(cfg, "compute", "instances", "create", name, "--zone", zone, "--machine-type", machine,
                           "--provisioning-model", "SPOT", "--instance-termination-action", "DELETE",
                           "--max-run-duration", f"{cfg['max_hours']}h", "--service-account", cfg["service_account"],
                           "--scopes", "cloud-platform", "--image", image["name"], "--no-address",
                           "--boot-disk-size", "40GB", "--boot-disk-type", "pd-balanced",
                           "--labels", f"purpose=rlq,src={src}",
                           "--metadata", f"bucket={cfg['bucket']},idle={cfg['idle_secs']}",
                           "--metadata-from-file",
                           f"startup-script={HERE / 'vm_startup.sh'},rlq-worker={HERE / 'worker.py'}")
                except RuntimeError as e:
                    c.execute("delete from vms where name=?", (name,))
                    self.note = f"no {machine} in {zone}: {' '.join(str(e).split())[-160:]}"
                    self.d.log(f"cloud: {self.note}")
                    continue
                with self.lock:
                    self.vms[name] = {"state": "starting", "zone": zone, "created": time.time(), "src": src == lock_hash(MAIN)}
                self.d.log(f"cloud: started {name} ({machine}, {zone})")
                break
            else:
                time.sleep(30)
                return

    def quota(self):
        cfg = self.cfg
        reg = json.loads(gcloud(cfg, "compute", "regions", "describe", cfg["region"], "--format", "json"))["quotas"]
        proj = json.loads(gcloud(cfg, "compute", "project-info", "describe", "--format", "json"))["quotas"]
        q = {x["metric"]: x["limit"] - x["usage"] for x in reg}
        q.update({x["metric"]: x["limit"] - x["usage"] for x in proj if x["metric"] == "CPUS_ALL_REGIONS"})
        return int(min(q["CPUS_ALL_REGIONS"] // VM_CPUS, q["CPUS"] // VM_CPUS, q["C2D_CPUS"] // VM_CPUS, q["INSTANCES"]))

    def upload(self, sha):
        with self.d.guard:
            lock = self.d.blob_locks.setdefault("up-" + sha, threading.Lock())
        with lock:
            name = f"blobs/{sha}.tar.zst"
            if self.sent.get(sha, 0) > time.time() - 3600 or self.gcs.exists(name):
                self.sent.setdefault(sha, time.time())
                return
            gcloud(self.cfg, "storage", "cp", str(Q / "blobs" / f"{sha}.tar.zst"), f"gs://{self.cfg['bucket']}/{name}",
                   timeout=3600)
            self.sent[sha] = time.time()

    def run_task(self, m, t, msg):
        for sha in dict.fromkeys(msg["blobs"].values()):
            self.upload(sha)
        self.gcs.put(f"inbox/{m.name}/{t['run']}.json", json.dumps(msg).encode())
        limit = time.time() + t.get("timeout", 1800) + 600
        while True:
            with self.lock:
                r = self.results.pop(t["run"], None)
                state = self.vms[m.name]["state"]
            if r:
                return r
            if t.get("cancelled"):
                self.gcs.put(f"inbox/{m.name}/kill-{t['run']}", b"")
                raise Lost("cancelled")
            if state == "gone":
                raise Lost("the VM is gone (spot preemption)")
            if time.time() > limit:
                raise Lost("no answer from the VM")
            time.sleep(0.5)


def stop_vms(cfg):
    out = gcloud(cfg, "compute", "instances", "list", "--filter", "labels.purpose=rlq", "--format", "csv[no-heading](name,zone.basename())")
    for line in out.splitlines():
        name, zone = line.split(",")
        gcloud(cfg, "compute", "instances", "delete", name, "--zone", zone)
        print(f"deleted {name}")


def cloud_setup(cfg):
    """The private bucket: public access blocked, everything in it deleted after 7 days."""
    b = f"gs://{cfg['bucket']}"
    if not gcloud(cfg, "storage", "buckets", "list", "--filter", f"name={cfg['bucket']}", "--format", "value(name)").strip():
        gcloud(cfg, "storage", "buckets", "create", b, "--location", cfg["region"], "--uniform-bucket-level-access",
               "--public-access-prevention", "--soft-delete-duration", "0")
    rule = Q / "lifecycle.json"
    rule.write_text(json.dumps({"rule": [{"action": {"type": "Delete"}, "condition": {"age": 7}}]}))
    gcloud(cfg, "storage", "buckets", "update", b, "--lifecycle-file", str(rule))
    print(gcloud(cfg, "storage", "buckets", "describe", b, "--format",
                 "yaml(name,location,public_access_prevention,lifecycle_config)"))


def cloud_image(c, cfg):
    """Builds the workers' disk image on a VM of its own and replaces the older one."""
    root = source_root()
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as t:
        for f in git("ls-files", cwd=root).splitlines():
            if f.endswith(("Cargo.toml", "Cargo.lock", "rust-toolchain.toml")):
                t.add(root / f, f)
            elif f.endswith(".rs"):  # cargo wants the targets to exist
                t.addfile(tarfile.TarInfo(f))
    man = Q / "manifests.b64"
    man.write_text(base64.b64encode(buf.getvalue()).decode())
    rust = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    cov = subprocess.run(["cargo", "llvm-cov", "--version"], capture_output=True, text=True).stdout.split()[-1]
    stamp = time.strftime("%Y%m%d-%H%M%S")
    name, lock = f"rlq-image-{stamp}", lock_hash(root)
    zone = None
    for z in cfg["zones"]:
        try:
            gcloud(cfg, "compute", "instances", "create", name, "--zone", z, "--machine-type", cfg["image_machine"],
                   "--max-run-duration", "1h", "--instance-termination-action", "DELETE", "--no-service-account", "--no-scopes",
                   "--image-family", "ubuntu-2404-lts-amd64", "--image-project", "ubuntu-os-cloud", "--boot-disk-size", "20GB",
                   "--labels", "purpose=rlq-image", "--metadata", f"rust={rust},llvm-cov={cov}",
                   "--metadata-from-file", f"startup-script={HERE / 'vm_image.sh'},manifests={man}")
            zone = z
            break
        except RuntimeError as e:
            print(e)
    if not zone:
        sys.exit("rlq: no zone had room for the image builder")
    c.execute("insert into vms values(?,?,null,?,?)", (name, time.time(), zone, cfg["image_brl_per_hour"]))
    print(f"building on {name} ({zone})", flush=True)
    try:
        log = ""
        while "RLQ-IMAGE" not in log:  # the console of a stopped VM cannot be read
            time.sleep(10)
            log = gcloud(cfg, "compute", "instances", "get-serial-port-output", name, "--zone", zone)
            (Q / "logs" / "image.log").write_text(log)
        if "RLQ-IMAGE OK" not in log:
            sys.exit(f"rlq: the image build failed, see {Q}/logs/image.log")
        while gcloud(cfg, "compute", "instances", "describe", name, "--zone", zone, "--format", "value(status)").strip() != "TERMINATED":
            time.sleep(5)
        old = gcloud(cfg, "compute", "images", "list", "--no-standard-images", "--filter", f"family={cfg['image']}", "--format", "value(name)").split()
        gcloud(cfg, "compute", "images", "create", f"rlq-worker-{stamp}", "--family", cfg["image"], "--source-disk", name,
               "--source-disk-zone", zone, "--labels", f"lock={lock},purpose=rlq", "--storage-location", cfg["region"], timeout=900)
        for o in old:
            gcloud(cfg, "compute", "images", "delete", o)
        print(f"image rlq-worker-{stamp} is ready")
    finally:
        gcloud(cfg, "compute", "instances", "delete", name, "--zone", zone, check=False)
        c.execute("update vms set ended=? where name=?", (time.time(), name))


# ------------------------------------------------------------------------------------------------ commands

def service_script(main=MAIN):
    """The rlq.py the service runs: the main checkout's, since the worktree a job comes from may be removed while the
    service still needs its files. This one only if the main checkout has none (an old commit)."""
    p = main / "tools" / "rlq" / "rlq.py"
    return p if p.is_file() and (p.parent / "worker.py").is_file() else HERE / "rlq.py"


def ensure_daemon():
    Q.mkdir(parents=True, exist_ok=True)
    f = open(Q / "daemon.lock", "a+")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return
    f.close()
    log = open(Q / "daemon.log", "a")
    subprocess.Popen([sys.executable, "-I", str(service_script()), "daemon"], stdin=subprocess.DEVNULL, stdout=log,
                     stderr=log, start_new_session=True, cwd=str(MAIN))


def cmd_daemon():
    f = open(Q / "daemon.lock", "a+")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return
    f.truncate(0)
    f.write(str(os.getpid()))
    f.flush()
    Daemon().run()


def tally(c, job):
    n = dict(c.execute("select state, count(*) from tasks where job=? group by state", (job,)).fetchall())
    hosts = dict(c.execute("select host, count(*) from tasks where job=? and state='running' group by host", (job,)).fetchall())
    return n, hosts


def wait(c, job):
    """Follows a job to its end; returns the exit code."""
    shown, last = None, 0.0
    if not c.execute("select 1 from jobs where id=?", (job,)).fetchone():
        sys.exit(f"rlq: no job {job}")
    while True:
        j = c.execute("select * from jobs where id=?", (job,)).fetchone()
        if j["state"] in FINAL:
            break
        n, hosts = tally(c, job)
        line = ", ".join(f"{v} {k}" for k, v in sorted(n.items()))
        if hosts:
            line += " (" + ", ".join(f"{h}: {k}" for h, k in sorted(hosts.items())) + ")"
        if line != shown and time.time() - last > 15:
            print(f"job {job}: {line}", flush=True)
            shown, last = line, time.time()
        ensure_daemon()
        time.sleep(1)
    rows = c.execute("select * from tasks where job=? order by id", (job,)).fetchall()
    for r in rows:
        if r["state"] == "fail":
            print(f"\n== FAIL task {r['id']}: {r['name']}: {r['note']}")
            logs = sorted((Q / "logs").glob(f"{r['id']}.a*.log"), key=lambda p: p.stat().st_mtime)
            for p in logs[-1:]:
                print("\n".join(p.read_text().splitlines()[-40:]))
    by = {}
    for r in rows:
        k = "cloud" if (r["host"] or "").startswith("rlq-") else r["host"] or "-"
        by.setdefault(k, [0, 0.0])
        by[k][0] += 1
        by[k][1] += r["secs"] or 0
    n, _ = tally(c, job)
    print(f"== job {job} ({j['name']}): {j['state'].upper()} in {j['finished'] - j['created']:.0f} s; "
          + ", ".join(f"{v} {k}" for k, v in sorted(n.items())))
    print("   " + ", ".join(f"{k}: {v[0]} tasks, {v[1]:.0f} task-seconds" for k, v in sorted(by.items())))
    return 0 if j["state"] == "pass" else 1


def cmd_run(c, a, rest):
    cfg = config()
    root = source_root()
    if a.kind == "validate":
        a.names = rest
        tasks = validate_tasks(c, cfg, root, a)
        name = "validate " + " ".join(rest or ["all"])
    elif a.kind == "ci":
        tasks = ci_tasks(root)
        name = "ci"
    else:
        if not rest:
            sys.exit("rlq: give the command after --")
        name = f"{a.kind}: {' '.join(rest)}"[:120]
        env = dict(x.split("=", 1) for x in a.env)
        t = {"name": name, "argv": rest, "cpu": 1, "mem": 1.0, "est": 60, "timeout": 3600}
        if a.kind == "src":
            t.update(blobs={"src": source_blob(root)}, lane=a.lane, src=True, cpu=6, mem=5, est=180, cwd="{ws}", env=env)
        else:
            g = game_task(c, cfg)
            t.update(blobs=bin_blobs(root, a.bin_dir), lazy=g["lazy"], env={**g["env"], **env})
        tasks = [t]
    if not tasks:
        sys.exit("rlq: nothing to run")
    for t in tasks:
        for k, v in (("cpu", a.cpu), ("mem", a.mem), ("est", a.est), ("timeout", a.timeout), ("where", a.where)):
            if v is not None:
                t[k] = v
    job = submit(c, name, tasks)
    ensure_daemon()
    print(f"job {job}: {name}: {len(tasks)} tasks", flush=True)
    return 0 if a.detach else wait(c, job)


def cmd_status(c):
    cfg = config()
    for j in c.execute("select * from jobs where finished is null or id > (select max(id) from jobs) - 8 order by id"):
        n, hosts = tally(c, j["id"])
        took = (j["finished"] or time.time()) - j["created"]
        print(f"job {j['id']:>4}  {j['state']:<9} {took:6.0f} s  {j['name'][:60]}  "
              + ", ".join(f"{v} {k}" for k, v in sorted(n.items())))
    for t in c.execute("select * from tasks where state='running' order by host, started"):
        print(f"  {t['host']:<26} {time.time() - t['started']:5.0f} s  task {t['id']}: {t['name']}")
    cl = cfg["cloud"]
    print(f"cloud: {'on' if cl['enabled'] else 'off'}, R${spent(c):.2f} of R${kv(c, 'budget', 0):.2f} "
          f"(estimate); {kv(c, 'cloud_note', '')}")


def edit_config(section, values):
    """Sets keys of one section, rewriting the file."""
    data = tomllib.loads(CONFIG.read_text()) if CONFIG.exists() else {}
    top, _, sub = section.partition(".")
    if values is None:
        data.get(top, {}).pop(sub, None)
    else:
        d = data.setdefault(top, {})
        (d.setdefault(sub, {}) if sub else d).update(values)
    out = ["# Settings of the job queue (docs/JOB_QUEUE.md). Not part of the repo."]
    for k, v in data.items():
        plain = {a: b for a, b in v.items() if not isinstance(b, dict)}
        if plain:
            out += ["", f"[{k}]", *(f"{a} = {json.dumps(b)}" for a, b in plain.items())]
        for a, b in v.items():
            if isinstance(b, dict):
                out += ["", f"[{k}.{json.dumps(a)}]", *(f"{x} = {json.dumps(y)}" for x, y in b.items())]
    CONFIG.parent.mkdir(parents=True, exist_ok=True)
    tmp = CONFIG.with_suffix(".tmp")
    tmp.write_text("\n".join(out) + "\n")
    tmp.rename(CONFIG)


PROBE = r"""
import json, os, platform, shutil, subprocess, time
t = time.time(); h = 1
for i in range(6000000): h = (h * 31 + i) & 0xffffffff
t = time.time() - t
mem = {l.split(":")[0]: int(l.split()[1]) / 2**20 for l in open("/proc/meminfo")}
lib = subprocess.run(["/sbin/ldconfig", "-p"], capture_output=True, text=True).stdout
print(json.dumps({"arch": platform.machine(), "glibc": platform.libc_ver()[1], "cpus": os.cpu_count(), "mem": mem["MemAvailable"],
  "disk": shutil.disk_usage(os.path.expanduser("~")).free / 2**30, "secs": t,
  "missing": [x for x in ("libasound.so.2", "libgcc_s.so.1") if x not in lib] + [x for x in ("zstd", "rsync", "tar") if not shutil.which(x)]}))
"""


def cmd_host(a):
    if a.what == "remove":
        edit_config(f"hosts.{a.name}", None)
        return 0
    r = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", a.name, "python3 -I -"], input=PROBE,
                       capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"rlq: {a.name}: {r.stderr.strip()}")
    p = json.loads(r.stdout)
    here = json.loads(subprocess.run([sys.executable, "-I", "-"], input=PROBE, capture_output=True, text=True).stdout)
    print(json.dumps(p))
    if p["arch"] != "x86_64":
        sys.exit("rlq: needs x86_64")
    compat = tuple(map(int, p["glibc"].split("."))) < tuple(map(int, here["glibc"].split(".")))
    if p["missing"]:
        sys.exit(f"rlq: install on {a.name} first: {' '.join(p['missing'])}")
    slots = a.slots or max(1, p["cpus"] - 2)
    mem = a.mem or round(max(0.8, 0.6 * p["mem"]), 1)
    edit_config(f"hosts.{a.name}", {"slots": slots, "mem_gb": mem, "speed": round(here["secs"] / p["secs"], 2),
                                    "keep_free_gb": 5, "compat": compat})
    print(f"{a.name}: {slots} slots, {mem} GB" + (", older C library: ours is sent along" if compat else ""))
    return 0


def main():
    argv, rest = sys.argv[1:], []
    if "--" in argv:
        i = argv.index("--")
        argv, rest = argv[:i], argv[i + 1:]
    ap = argparse.ArgumentParser(prog="rlq", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("kind", choices=("validate", "ci", "src", "bin"))
    r.add_argument("names", nargs="*")
    for f in ("--no-difftest", "--no-replay", "--no-twice", "--detach"):
        r.add_argument(f, action="store_true")
    r.add_argument("--where", choices=("local", "lan", "cloud"))
    r.add_argument("--cpu", type=int)
    r.add_argument("--mem", type=float)
    r.add_argument("--est", type=float)
    r.add_argument("--timeout", type=float)
    r.add_argument("--bin-dir")
    r.add_argument("--lane", default="src")
    r.add_argument("-e", "--env", action="append", default=[])
    sub.add_parser("top").add_argument("--once", action="store_true")
    for x in ("status", "hosts", "daemon"):
        sub.add_parser(x)
    for x in ("wait", "log", "cancel"):
        sub.add_parser(x).add_argument("id", type=int)
    h = sub.add_parser("host")
    h.add_argument("what", choices=("add", "remove"))
    h.add_argument("name")
    h.add_argument("--slots", type=int)
    h.add_argument("--mem", type=float)
    sub.add_parser("cloud").add_argument("what", choices=("on", "off", "status", "setup", "image", "stop"))
    sub.add_parser("budget").add_argument("value", nargs="?")
    a = ap.parse_args(argv)
    if a.cmd == "daemon":
        return cmd_daemon()
    if a.cmd == "top":
        return load("top").run(sys.modules[__name__], a.once)
    c = db()
    if a.cmd == "run":
        return cmd_run(c, a, a.names + rest)
    if a.cmd == "status":
        return cmd_status(c)
    if a.cmd == "wait":
        return wait(c, a.id)
    if a.cmd == "log":
        for p in sorted((Q / "logs").glob(f"{a.id}.a*.log")):
            print(f"== {p.name}\n{p.read_text()}")
        return 0
    if a.cmd == "cancel":
        c.execute("update tasks set state='cancelled', finished=? where job=? and state in ('queued','running')", (time.time(), a.id))
        c.execute("update jobs set state='cancelled', finished=? where id=? and finished is null", (time.time(), a.id))
        return 0
    if a.cmd == "hosts":
        for n, h in config()["hosts"].items():
            print(n, json.dumps(h))
        return 0
    if a.cmd == "host":
        return cmd_host(a)
    if a.cmd == "budget":
        if a.value == "reset":
            set_kv(c, "budget_since", time.time())
        elif a.value:
            set_kv(c, "budget", float(a.value))
        print(f"R${spent(c):.2f} used of R${kv(c, 'budget', 0):.2f} (estimate)")
        return 0
    cl = config()["cloud"]
    if a.what in ("on", "off"):
        edit_config("cloud", {"enabled": a.what == "on"})
    elif a.what == "setup":
        cloud_setup(cl)
    elif a.what == "image":
        cloud_image(c, cl)
    elif a.what == "stop":
        edit_config("cloud", {"enabled": False})
        stop_vms(cl)
    else:
        print(gcloud(cl, "compute", "instances", "list", "--filter", "labels.purpose~rlq"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
