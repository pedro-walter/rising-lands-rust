#!/usr/bin/env python3
"""Runs one task of the job queue (`tools/rlq/rlq.py`, `docs/JOB_QUEUE.md`). The same file runs here, on LAN hosts
(copied there, over ssh) and on cloud VMs. Standard library only.

  worker.py exec ROOT                  one task: its JSON on the first line of stdin; the output goes to stdout, then a
                                       line `RLQ-RESULT {json}`. When stdin closes, the task is killed.
  worker.py serve ROOT BUCKET VM IDLE  cloud VM: takes tasks from gs://BUCKET/inbox/VM/, returns after IDLE seconds
                                       without one (the start-up script then deletes the VM).

ROOT holds blobs/ (SHA256.tar.zst), un/ (unpacked blobs), ws/ (source trees with their target directories) and tmp/.
"""

import fcntl
import hashlib
import json
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

LOG_MAX = 4 << 20


def sha256(path):
    with open(path, "rb") as f:
        h = hashlib.sha256()
        while part := f.read(1 << 20):
            h.update(part)
        return h.hexdigest()


class Lock:
    """An flock on a file; shared or exclusive."""

    def __init__(self, path, shared=False, wait=True):
        path.parent.mkdir(parents=True, exist_ok=True)
        self.f = open(path, "a")
        fcntl.flock(self.f, (fcntl.LOCK_SH if shared else fcntl.LOCK_EX) | (0 if wait else fcntl.LOCK_NB))

    def close(self):
        self.f.close()


def evict(root, keep_free):
    """Removes unpacked blobs, least recently used first, until `keep_free` bytes are free. One in use stays."""
    un = root / "un"
    old = sorted((d for d in un.iterdir() if d.is_dir() and len(d.name) == 64), key=lambda d: d.stat().st_mtime)
    for d in old:
        if shutil.disk_usage(root).free >= keep_free:
            return
        try:
            lock = Lock(un / f"{d.name}.lock", wait=False)
        except BlockingIOError:
            continue
        shutil.rmtree(d, ignore_errors=True)
        (root / "blobs" / f"{d.name}.tar.zst").unlink(missing_ok=True)
        lock.close()


def unpack(root, sha, fetch, keep_free):
    """The directory of an unpacked blob and a shared lock that keeps it there."""
    un = root / "un"
    d = un / sha
    # Shared first: the exclusive lock would wait for every task that uses the blob now.
    lock = Lock(un / f"{sha}.lock", shared=True)
    if d.is_dir():
        os.utime(d)
        return d, lock
    lock.close()
    lock = Lock(un / f"{sha}.lock")
    if not d.is_dir():
        blob = root / "blobs" / f"{sha}.tar.zst"
        blob.parent.mkdir(parents=True, exist_ok=True)
        if not blob.exists():
            fetch(sha, blob)
        if sha256(blob) != sha:
            blob.unlink()
            raise RuntimeError(f"blob {sha[:12]} is damaged")
        evict(root, keep_free)
        tmp = un / f"{sha}.tmp"
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir()
        subprocess.run(["tar", "--zstd", "-xf", blob, "-C", tmp], check=True)
        tmp.rename(d)
    os.utime(d)
    lock.close()
    lock = Lock(un / f"{sha}.lock", shared=True)
    if not d.is_dir():
        raise RuntimeError(f"blob {sha[:12]} went away while it was unpacked")
    return d, lock


def sync_tree(src, dst):
    """Makes `dst` hold the files of `src`, writing only what differs, so that cargo rebuilds only that."""
    dst.mkdir(parents=True, exist_ok=True)
    want = {str(p.relative_to(src)): p for p in src.rglob("*") if p.is_file() or p.is_symlink()}
    tops = []
    for top, dirs, files in os.walk(dst):
        rel = pathlib.Path(top).relative_to(dst)
        if rel == pathlib.Path("."):
            dirs[:] = [d for d in dirs if d not in ("target", ".git", "local")]
        for f in files:
            if str(rel / f) not in want:
                (pathlib.Path(top) / f).unlink()
        tops.append(pathlib.Path(top))
    # No empty folder of another tree stays: cargo takes one in crates/ for a crate without a manifest.
    for d in reversed(tops[1:]):
        if not any(d.iterdir()):
            d.rmdir()
    for rel, p in want.items():
        q = dst / rel
        if q.is_file() and q.read_bytes() == p.read_bytes():
            if q.stat().st_mode != p.stat().st_mode:
                q.chmod(p.stat().st_mode)
            continue
        q.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(p, q)
        q.chmod(p.stat().st_mode)
    # Some checks list the files with git.
    git = ["git", "-c", "core.hooksPath=/dev/null", "-C", str(dst)]
    if not (dst / ".git").exists():
        subprocess.run([*git, "init", "-q"], check=True)
    subprocess.run([*git, "add", "-A"], check=True, stderr=subprocess.DEVNULL)


def wrap(names, d):
    """For a host with an older C library: starts the binaries with the loader and libraries sent along."""
    d.mkdir()
    lib = names["compat"]
    for b in ("rl-tool", "rising-lands"):
        w = d / b
        w.write_text(f'#!/bin/sh\nexec "{lib}/ld-linux-x86-64.so.2" --library-path "{lib}" "{names["bin"]}/{b}" "$@"\n')
        w.chmod(0o755)
    names["bin"] = str(d)


def run_task(root, task, fetch, out, killed):
    """Runs a task, writing its output to the binary file `out`. `killed` is an Event. Returns the result."""
    start = time.time()
    locks = []
    work = root / "tmp" / task["run"]
    try:
        try:
            keep = task.get("keep_free", 5 << 30)
            names = dict(task.get("paths", {}))
            for name, sha in task.get("blobs", {}).items():
                d, lock = unpack(root, sha, fetch, keep)
                locks.append(lock)
                names[name] = str(d)
            if task.get("lane"):
                ws = root / "ws" / task["lane"]
                locks.append(Lock(root / "ws" / f"{task['lane']}.lock"))
                sync_tree(pathlib.Path(names["src"]), ws)
                names["ws"] = str(ws)
            shutil.rmtree(work, ignore_errors=True)
            work.mkdir(parents=True)
            names["work"] = str(work)
            if "compat" in names and "bin" in names:
                wrap(names, work / "bin")
                task.setdefault("env", {})["RL_GAME_BIN"] = "{bin}/rising-lands"
        except Exception as e:  # the machine's trouble, not the task's: it is run again elsewhere
            return {"infra": f"{type(e).__name__}: {e}", "secs": time.time() - start}

        def fill(s):
            for k, v in names.items():
                s = s.replace("{" + k + "}", v)
            return s

        # PYENV_DIR and PWD are those of the shell that started the service, a worktree that may be gone by now.
        env = {k: v for k, v in os.environ.items() if not k.startswith("RL_") and k not in ("PYENV_DIR", "PWD", "OLDPWD")}
        env.update({k: fill(v) for k, v in task.get("env", {}).items()})
        cmd = [fill(a) for a in task["argv"]]
        if task.get("cpus") and shutil.which("taskset"):
            cmd = ["taskset", "-c", task["cpus"], *cmd]
        t0 = time.time()
        try:
            p = subprocess.Popen(cmd, cwd=fill(task.get("cwd", "{work}")), env=env, stdin=subprocess.DEVNULL,
                                 stdout=out, stderr=subprocess.STDOUT, start_new_session=True,
                                 preexec_fn=lambda: os.nice(max(0, 19 - os.nice(0))))
        except OSError as e:
            return {"infra": f"cannot start: {e}", "secs": time.time() - start}
        why = None
        while p.poll() is None:
            if killed.is_set():
                why = "killed"
            elif time.time() - t0 > task.get("timeout", 1800):
                why = "timeout"
            if why:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
                break
            time.sleep(0.05)
        r = {"rc": p.returncode, "secs": time.time() - t0, "setup": t0 - start}
        if why:
            r["why"] = why
        return r
    finally:
        shutil.rmtree(work, ignore_errors=True)
        for lock in locks:
            lock.close()


def read_log(path):
    """The log, its middle cut out when it is very long."""
    size = path.stat().st_size
    with open(path, "rb") as f:
        if size <= LOG_MAX:
            return f.read().decode("utf-8", "replace")
        head = f.read(LOG_MAX // 2)
        f.seek(size - LOG_MAX // 2)
        return (head + b"\n[... cut by the queue ...]\n" + f.read()).decode("utf-8", "replace")


def cmd_exec(root):
    task = json.loads(sys.stdin.buffer.readline())
    killed = threading.Event()

    def watch():
        while sys.stdin.buffer.read(4096):
            pass
        killed.set()

    threading.Thread(target=watch, daemon=True).start()

    def fetch(sha, _):
        raise RuntimeError(f"blob {sha[:12]} was not sent")

    logs = root / "tmp"
    logs.mkdir(parents=True, exist_ok=True)
    log = logs / f"{task['run']}.log"
    with open(log, "wb") as out:
        r = run_task(root, task, fetch, out, killed)
    text = read_log(log)
    log.unlink()
    sys.stdout.write(text + "\nRLQ-RESULT " + json.dumps(r) + "\n")
    sys.stdout.flush()
    os._exit(0)  # the thread that watches stdin never ends


class Gcs:
    """The few calls of the Cloud Storage JSON API the queue needs. `token` returns an access token."""

    def __init__(self, bucket, token):
        self.bucket, self.token = bucket, token

    def _call(self, method, url, data=None, tries=5, to=None):
        for i in range(tries):
            req = urllib.request.Request(url, data=data, method=method,
                                         headers={"Authorization": f"Bearer {self.token()}"})
            if data is not None:
                req.add_header("Content-Type", "application/octet-stream")
            try:
                with urllib.request.urlopen(req, timeout=60) as r:
                    if to is None:
                        return r.read()
                    with open(to, "wb") as f:
                        shutil.copyfileobj(r, f, 1 << 20)
                    return b""
            except urllib.error.HTTPError as e:
                if e.code == 404:
                    raise FileNotFoundError(url) from None
                # A token can end before we expect it (gcloud hands out one it already had): ask for another, once.
                forget = getattr(self.token, "forget", None)
                if e.code == 401 and i == 0 and forget:
                    forget()
                    continue
                if e.code < 500 and e.code not in (408, 429) or i == tries - 1:
                    raise
            except (urllib.error.URLError, OSError):
                if i == tries - 1:
                    raise
            time.sleep(2**i)

    def _obj(self, name):
        return f"https://storage.googleapis.com/storage/v1/b/{self.bucket}/o/{urllib.parse.quote(name, safe='')}"

    def list(self, prefix):
        names, page = [], ""
        while True:
            q = urllib.parse.urlencode({"prefix": prefix, "fields": "items(name),nextPageToken", "pageToken": page})
            r = json.loads(self._call("GET", f"https://storage.googleapis.com/storage/v1/b/{self.bucket}/o?{q}"))
            names += [i["name"] for i in r.get("items", [])]
            page = r.get("nextPageToken", "")
            if not page:
                return names

    def exists(self, name):
        try:
            self._call("GET", self._obj(name))
            return True
        except FileNotFoundError:
            return False

    def get(self, name):
        return self._call("GET", self._obj(name) + "?alt=media")

    def download(self, name, path):
        self._call("GET", self._obj(name) + "?alt=media", to=path)

    def put(self, name, data):
        q = urllib.parse.urlencode({"uploadType": "media", "name": name})
        self._call("POST", f"https://storage.googleapis.com/upload/storage/v1/b/{self.bucket}/o?{q}", data)

    def delete(self, name):
        try:
            self._call("DELETE", self._obj(name))
        except FileNotFoundError:
            pass


def metadata_token():
    """The VM's service account token, kept until shortly before it ends."""
    state = {"t": "", "until": 0.0}
    lock = threading.Lock()
    url = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token"

    def token():
        with lock:
            if time.time() > state["until"]:
                req = urllib.request.Request(url, headers={"Metadata-Flavor": "Google"})
                r = json.load(urllib.request.urlopen(req, timeout=10))
                state.update(t=r["access_token"], until=time.time() + r["expires_in"] - 300)
            return state["t"]

    return token


def machine_load(prev):
    """CPU share since `prev` (total and idle ticks), memory in GB (used, all), and the ticks for the next call."""
    with open("/proc/stat") as f:
        v = [int(x) for x in f.readline().split()[1:9]]
    now = (sum(v), v[3] + v[4])
    cpu = 1 - (now[1] - prev[1]) / (now[0] - prev[0]) if prev and now[0] > prev[0] else None
    with open("/proc/meminfo") as f:
        m = {x.split(":")[0]: int(x.split()[1]) / (1 << 20) for x in f}
    return cpu, [m["MemTotal"] - m["MemAvailable"], m["MemTotal"]], now


def cmd_serve(root, bucket, vm, idle):
    gcs = Gcs(bucket, metadata_token())
    running = {}
    lock = threading.Lock()

    def fetch(sha, path):
        tmp = path.with_suffix(".part")
        gcs.download(f"blobs/{sha}.tar.zst", tmp)
        tmp.rename(path)

    def one(task, killed):
        run = task["run"]
        log = root / "tmp" / f"{run}.log"
        try:
            with open(log, "wb") as out:
                r = run_task(root, task, fetch, out, killed)
            r["log"] = read_log(log)
            log.unlink()
        except Exception as e:
            r = {"infra": f"{type(e).__name__}: {e}", "secs": 0}
        r["vm"] = vm
        try:
            gcs.put(f"out/{run}.json", json.dumps(r).encode())
        finally:
            with lock:
                del running[run]

    (root / "tmp").mkdir(parents=True, exist_ok=True)
    last, beat, errors = time.time(), 0.0, 0
    ticks = machine_load(None)[2]
    while True:
        try:
            for name in gcs.list(f"inbox/{vm}/"):
                run = name.rsplit("/", 1)[1]
                if run.startswith("kill-"):
                    gcs.delete(name)
                    with lock:
                        if run[5:] in running:
                            running[run[5:]].set()
                    continue
                task = json.loads(gcs.get(name))
                gcs.delete(name)
                killed = threading.Event()
                with lock:
                    running[task["run"]] = killed
                threading.Thread(target=one, args=(task, killed)).start()
            if time.time() - beat > 15:
                beat = time.time()
                cpu, mem, ticks = machine_load(ticks)
                gcs.put(f"hb/{vm}", json.dumps({"t": beat, "running": sorted(running), "cpu": cpu, "mem": mem}).encode())
            errors = 0
        except Exception as e:
            errors += 1
            print(f"rlq: {type(e).__name__}: {e}", flush=True)
            if errors > 20:
                return
        if running:
            last = time.time()
        elif time.time() - last > idle:
            return
        time.sleep(2)


if __name__ == "__main__":
    if sys.argv[1] == "exec":
        cmd_exec(pathlib.Path(sys.argv[2]).expanduser().absolute())
    elif sys.argv[1] == "serve":
        cmd_serve(pathlib.Path(sys.argv[2]), sys.argv[3], sys.argv[4], float(sys.argv[5]))
    else:
        sys.exit(__doc__)
