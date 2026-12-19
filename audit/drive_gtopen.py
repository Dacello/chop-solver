"""Solves the audit spots with GTOpen's HTTP server, restarting it per spot to
read each solve's peak memory. Usage: drive_gtopen.py SERVER_BINARY OUT.json"""
import json, os, subprocess, sys, time, urllib.request, urllib.error
from common import *

BIN, OUT = sys.argv[1], sys.argv[2]
URL = "http://127.0.0.1:3737"


def call(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(URL + path, data=data, headers={"content-type": "application/json"},
                                 method="GET" if body is None else "POST")
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            return json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"{path}: {e.code} {e.read().decode()[:600]}")


def sizes(pcts):
    return " ".join(str(p) for p in pcts) + " a"


def menu(m):
    return {"bet": sizes(m["bet"]), "raise": sizes(m["raise"]), "donk": sizes(m["bet"])}


def request(s):
    first, later = menu(s["first"]), menu(s["later"] or s["first"])
    streets = [first, first, later] if s["street"] == "turn" else [first, first, first]
    return {"board": s["board"].replace(" ", ""), "range_oop": s["oop_range"], "range_ip": s["ip_range"],
            "starting_pot": s["pot"], "effective_stack": s["stack"], "allin_threshold": 95.0,
            "max_raises": 3, "oop": streets, "ip": streets}


def actions_of(view):
    return [((a.get("kind", "") + " " + a.get("label", "")).lower(), a.get("amount")) for a in view["actions"]]


def path_to(s):
    path = []
    for step in s["line"]:
        acts = actions_of(call("/api/node", {"path": path}))
        if step == "check":
            idx = next(k for k, (t, _) in enumerate(acts) if "check" in t)
        else:
            want = float(step.split(":")[1])
            bets = [(k, s["stack"] if "all" in t else amt) for k, (t, amt) in enumerate(acts) if "bet" in t or "all" in t]
            idx = min(bets, key=lambda b: abs((b[1] or 0) - want))[0]
        path.append({"type": "action", "index": idx})
    return path


def peak_mb(pid):
    for line in open(f"/proc/{pid}/status"):
        if line.startswith("VmHWM:"):
            return int(line.split()[1]) / 1024


results = []
env = dict(os.environ, SOLVER_THREADS="2", SOLVER_STORAGE="f32")
for s in spots():
    server = subprocess.Popen([BIN], env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    row = {"name": s["name"], "ok": False}
    try:
        for _ in range(60):
            try:
                call("/api/version")
                break
            except Exception:
                time.sleep(0.5)
        started = time.time()
        call("/api/spot", request(s))
        call("/api/solve", {"max_iterations": MAX_ITERATIONS, "target_exploit_pct": s["target"], "check_every": 10})
        while True:
            st = call("/api/status")
            if st["state"] in ("done", "stopped") or st.get("error") or time.time() - started > TIMEOUT:
                break
            time.sleep(0.05)
        row.update(wall=time.time() - started, expl=st["exploit_pct"], iterations=st["iteration"],
                   solve_s=st["elapsed_secs"], peak_mb=peak_mb(server.pid), ok=st["state"] == "done")
        view = call("/api/node", {"path": path_to(s)})
        acts = actions_of(view)
        hands = {frozenset((h["combo"][:2], h["combo"][2:])): h.get("strategy")
                 for h in view["players"][view["player"]]["hands"]}
        row["combos"] = {}
        for h in s["heroes"]:
            strat = hands.get(frozenset((h[:2], h[2:])))
            if strat:
                row["combos"][h] = merge((bucket(t.split()[0] if t.split() else t, amt, s), f)
                                         for (t, amt), f in zip(acts, strat))
    except Exception as e:  # one bad spot shouldn't end the audit
        row["error"] = str(e)[:600]
    finally:
        server.kill()
        server.wait()
    results.append(row)
    print(s["name"], f"{row.get('wall', 0):.1f}s", f"{row.get('peak_mb') or 0:.0f}MB", row.get("expl"),
          row.get("iterations"), row.get("error", ""), flush=True)
json.dump(results, open(OUT, "w"), indent=1)
