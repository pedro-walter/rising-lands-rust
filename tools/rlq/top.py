"""`rlq top`: which machines the queue uses, how loaded they are and what they run. Only reads the queue's state.

The load is the machine's own, other programs included: this one's from /proc, a LAN host's over one ssh connection, a
cloud VM's from its heartbeat in the bucket (up to about 25 seconds old)."""

import json
import os
import pathlib
import select
import shutil
import subprocess
import sys
import termios
import threading
import time
import tty

BOLD, DIM, RED, GREEN, YELLOW, CYAN = "1", "2", "31", "32", "33", "36"
SAMPLE = "while :; do head -1 /proc/stat; grep -E '^Mem(Total|Available)' /proc/meminfo; echo .; sleep 2; done"


def paint(s, *codes):
    return f"\x1b[{';'.join(codes)}m{s}\x1b[0m" if codes else s


def bar(part, width=10):
    """A bar for a share from 0 to 1."""
    n = round(max(0.0, min(1.0, part)) * width)
    return "█" * n + "░" * (width - n)


def ago(secs):
    secs = int(max(0, secs))
    return f"{secs}s" if secs < 100 else f"{secs // 60}m{secs % 60:02d}" if secs < 6000 else f"{secs // 3600}h{secs % 3600 // 60:02d}"


class Load:
    """CPU share and memory (GB used, GB in all) from samples of /proc/stat and /proc/meminfo."""

    def __init__(self):
        self.prev = self.cpu = self.mem = self.error = None
        self.at = 0.0

    def feed(self, text):
        mem = {}
        for line in text.splitlines():
            f = line.split()
            if f and f[0] == "cpu":
                v = [int(x) for x in f[1:9]]
                now = (sum(v), v[3] + v[4])
                if self.prev and now[0] > self.prev[0]:
                    self.cpu = 1 - (now[1] - self.prev[1]) / (now[0] - self.prev[0])
                self.prev = now
            elif f and f[0] in ("MemTotal:", "MemAvailable:"):
                mem[f[0]] = int(f[1]) / (1 << 20)
        if len(mem) == 2:
            self.mem = (mem["MemTotal:"] - mem["MemAvailable:"], mem["MemTotal:"])
        self.at, self.error = time.time(), None


class Viewer:
    def __init__(self, r):
        self.r = r  # the rlq module
        self.c = r.db()
        self.loads = {"local": Load()}
        self.procs = []
        self.closing = False
        self.cfg = r.config()
        for n, h in self.cfg["hosts"].items():
            if h.get("enabled", True):
                self.loads[n] = Load()
                threading.Thread(target=self.watch_host, args=(n,), daemon=True).start()
        self.live = []
        if self.cfg["cloud"]["bucket"]:
            threading.Thread(target=self.watch_cloud, daemon=True).start()

    def watch_host(self, name):
        load = self.loads[name]
        while not self.closing:
            p = subprocess.Popen(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=6", "-o", "ServerAliveInterval=5",
                                  "-o", "ServerAliveCountMax=2", name, SAMPLE], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.procs.append(p)
            part = ""
            for line in p.stdout:
                if line == ".\n":
                    load.feed(part)
                    part = ""
                else:
                    part += line
            err = p.stderr.read().strip().splitlines()
            p.wait()
            self.procs.remove(p)
            load.error, load.cpu, load.prev = (err[-1] if err else "connection closed"), None, None
            time.sleep(5)

    def watch_cloud(self):
        gcs = self.r.W.Gcs(self.cfg["cloud"]["bucket"], self.r.user_token())
        while not self.closing:
            for n in list(self.live):
                load = self.loads.setdefault(n, Load())
                try:
                    b = json.loads(gcs.get(f"hb/{n}"))
                    load.cpu, load.at, load.error = b.get("cpu"), b["t"], None
                    load.mem = tuple(b["mem"]) if b.get("mem") else None
                except FileNotFoundError:
                    load.error = "starting"
                except Exception as e:  # shown, and tried again
                    load.error = f"{type(e).__name__}: {e}"
            time.sleep(5)

    def close(self):
        self.closing = True
        for p in list(self.procs):
            p.terminate()

    # -------------------------------------------------------------------------------- drawing

    def service(self):
        try:
            pid = (self.r.Q / "daemon.lock").read_text()
            return b"rlq.py" in pathlib.Path(f"/proc/{int(pid)}/cmdline").read_bytes()
        except (OSError, ValueError):
            return False

    def machine(self, name, slots, tasks, now, order):
        load = self.loads.get(name) or Load()
        used = sum(json.loads(t["spec"]).get("cpu", 1) for t in tasks)
        known = load.cpu is not None and load.error is None and now - load.at < 60
        if load.error:
            state, colour = ("starting", YELLOW) if load.error == "starting" else ("offline", RED)
        elif tasks:
            state, colour = "busy", GREEN
        else:
            state, colour = "idle", DIM
        cpu = f"{bar(load.cpu)} {load.cpu * 100:3.0f}%" if known else f"{'·' * 10}   –"
        hot = [RED] if known and load.cpu > 0.9 else [YELLOW] if known and load.cpu > 0.6 else []
        mem = f"{load.mem[0]:4.1f}/{load.mem[1]:.0f} GB" if load.mem and known else "–"
        rows = [paint(f"{name:<21.21}", BOLD) + " " + paint(f"{state:<8}", colour)
                + f" {bar(used / max(1, slots))} {used:>2}/{slots:<3} " + paint(cpu, *hot) + f"   {mem}"]
        if load.error and load.error != "starting":
            rows.append(paint(f"    {load.error}", RED))
        for t in sorted(tasks, key=lambda t: t["started"]):
            known_secs = self.c.execute("select secs from stats where name=?", (t["name"],)).fetchone()
            usual = f" of ~{ago(known_secs[0] / order)}" if known_secs else ""
            rows.append(f"    {ago(now - t['started']):>6}{usual:<10} " + paint(f"job {t['job']:<4}", DIM) + f" {' '.join(t['name'].split())}")
        return rows

    def frame(self):
        r, c, now = self.r, self.c, time.time()
        try:
            self.cfg = r.config()
        except (OSError, ValueError):
            pass  # being written; the last one is good enough
        cfg = self.cfg
        self.loads["local"].feed(pathlib.Path("/proc/stat").read_text() + pathlib.Path("/proc/meminfo").read_text())
        self.live = [v["name"] for v in c.execute(
            "select name from vms where ended is null and name not like 'rlq-image-%' order by created")]
        by = {}
        for t in c.execute("select * from tasks where state='running'"):
            by.setdefault(t["host"], []).append(t)
        waiting = c.execute("select count(*) from tasks where state='queued'").fetchone()[0]
        cl = cfg["cloud"]
        service = paint("running", GREEN) if self.service() else paint("asleep (starts with the next job)", DIM)
        out = [paint("JOB QUEUE", BOLD, CYAN) + f"  {time.strftime('%H:%M:%S')}  service {service}  "
               f"{sum(map(len, by.values()))} parts running, {waiting} waiting",
               f"cloud {'on' if cl['enabled'] else 'off'}, {len(self.live)} of {cl['max_vms']} VMs, "
               f"R${r.spent(c):.2f} of R${r.kv(c, 'budget', 0):.2f} (estimate)", "",
               paint(f"{'MACHINE':<21} {'STATE':<8} {'QUEUE SLOTS':<17} {'CPU, ALL PROGRAMS':<17} MEMORY", DIM)]
        out += self.machine("local", cfg["local"]["slots"], by.pop("local", []), now, 1.0)
        for n, h in cfg["hosts"].items():
            if h.get("enabled", True) or n in by:
                out += self.machine(n, h.get("slots", 1), by.pop(n, []), now, h.get("speed", 0.5))
        for n in dict.fromkeys([*self.live, *by]):
            out += self.machine(n, r.VM_CPUS, by.get(n, []), now, 1.0)
        out += ["", paint("JOBS", DIM)]
        rows = c.execute("select * from jobs where finished is null or id > (select max(id) from jobs) - 5 order by id desc").fetchall()
        for j in rows:
            n, _ = r.tally(c, j["id"])
            total, done = sum(n.values()), sum(n.get(k, 0) for k in r.FINAL)
            state = j["state"]
            colour = {"pass": GREEN, "fail": RED, "running": CYAN}.get(state, DIM)
            bad = paint(f"  {n['fail']} failed", RED) if n.get("fail") else ""
            out.append(f"{j['id']:>5} " + paint(f"{state:<9}", colour) + f" {bar(done / max(1, total))} {done:>3}/{total:<4}"
                       f"{ago((j['finished'] or now) - j['created']):>6}{bad}  {' '.join(j['name'].split())}")
        return out


def clip(line, width):
    """Cuts a line to `width` characters on screen, not counting the colour codes."""
    out, n, i = [], 0, 0
    while i < len(line):
        if line[i] == "\x1b":
            j = line.index("m", i) + 1
            out.append(line[i:j])
            i = j
            continue
        if n < width:
            out.append(line[i])
        n += 1
        i += 1
    return "".join(out)


def plain(line):
    return "".join(p.split("m", 1)[1] if i else p for i, p in enumerate(line.split("\x1b[")))


def run(r, once=False):
    v = Viewer(r)
    try:
        if once or not sys.stdout.isatty() or not sys.stdin.isatty():
            v.frame()
            until = time.time() + 12
            time.sleep(1)
            while time.time() < until and any(x.cpu is None and not x.error for x in v.loads.values()):
                time.sleep(0.2)  # two samples make a load; a slow host takes a while to answer
            colour = sys.stdout.isatty()
            width = shutil.get_terminal_size((160, 50)).columns
            print("\n".join(clip(x if colour else plain(x), width) for x in v.frame()))
            return 0
        fd = sys.stdin.fileno()
        old = termios.tcgetattr(fd)
        try:
            tty.setcbreak(fd)
            sys.stdout.write("\x1b[?1049h\x1b[?25l")
            while True:
                size = shutil.get_terminal_size()
                lines = v.frame()
                if len(lines) > size.lines - 1:
                    lines = lines[:size.lines - 2] + [paint(f"… {len(lines) - size.lines + 2} more lines: make the window taller", DIM)]
                body = "\x1b[K\r\n".join(clip(x, size.columns) for x in [*lines, paint("q: quit", DIM)])
                sys.stdout.write("\x1b[H" + body + "\x1b[K\x1b[J")
                sys.stdout.flush()
                if select.select([fd], [], [], 1.0)[0] and os.read(fd, 16)[:1] in (b"q", b"Q", b""):
                    return 0
        except KeyboardInterrupt:
            return 0
        finally:
            sys.stdout.write("\x1b[?25h\x1b[?1049l")
            sys.stdout.flush()
            termios.tcsetattr(fd, termios.TCSADRAIN, old)
    finally:
        v.close()
