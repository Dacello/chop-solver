"""Solves the audit spots with chop-solver's CLI. Usage: drive_ours.py BINARY OUT.json"""
import json, os, sys, tempfile
from common import *

BIN, OUT = sys.argv[1], sys.argv[2]


def spec(s):
    first = dict(s["first"])
    x = {"board": s["board"], "oop_range": s["oop_range"], "ip_range": s["ip_range"], "pot": s["pot"],
         "stack": s["stack"], "target_exploitability": s["target"], "max_iterations": MAX_ITERATIONS,
         "allin_threshold": 0.95, "raise_cap": 3, "threads": 2, "lines": [s["line"]]}
    if s["street"] == "turn":
        x["turn"], x["river"] = first, s["later"]
    else:
        x["river"] = first
    return x


results = []
for s in spots():
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "spot.json")
        json.dump(spec(s), open(path, "w"))
        code, out, err, wall, mb = run([BIN, "solve", path, "--threads", "2"])
    row = {"name": s["name"], "wall": wall, "peak_mb": mb, "ok": code == 0}
    if code:
        row["error"] = err[-500:]
    else:
        sol = json.loads(out)
        node = sol["nodes"][0]
        row.update(expl=sol["exploitability_pct"], iterations=sol["iterations"], solve_s=sol["seconds"])
        by = {}
        for c in node["combos"]:
            key = frozenset((c["cards"][:2], c["cards"][2:]))
            by[key] = c["strategy"]
        row["combos"] = {}
        for h in s["heroes"]:
            strat = by.get(frozenset((h[:2], h[2:])))
            if strat is not None:
                row["combos"][h] = merge((bucket(a["kind"], a["amount"], s), f) for a, f in zip(node["actions"], strat))
    results.append(row)
    print(s["name"], f"{wall:.1f}s", f"{mb:.0f}MB", row.get("expl"), row.get("iterations"), row.get("error", ""), flush=True)
json.dump(results, open(OUT, "w"), indent=1)
