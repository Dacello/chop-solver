"""Prints the audit table. Usage: report.py RESULTS_DIR"""
import json, os, statistics, sys

d = sys.argv[1]
solvers = [n for n in ("ours", "gtopen", "postflop") if os.path.exists(os.path.join(d, n + ".json"))]
res = {n: {r["name"]: r for r in json.load(open(os.path.join(d, n + ".json")))} for n in solvers}
names = list(res["ours"])


def tv(a, b):
    """Total variation distance between two action distributions."""
    return sum(abs(a.get(k, 0) - b.get(k, 0)) for k in set(a) | set(b)) / 2


def compare(x, y):
    common = set(x.get("combos") or {}) & set(y.get("combos") or {})
    if not common:
        return None, None
    d = [tv(x["combos"][c], y["combos"][c]) for c in common]
    top = sum(max(x["combos"][c], key=x["combos"][c].get) == max(y["combos"][c], key=y["combos"][c].get) for c in common)
    return statistics.mean(d), f"{top}/{len(common)}"


print("| Spot | Solver | Time | Iterations | Exploitability | Peak MB | Distance to ours | Same top as ours | Distance to GTOpen |")
print("|---|---|---|---|---|---|---|---|---|")
for name in names:
    for n in solvers:
        r = res[n].get(name, {})
        if not r.get("ok", False) and "expl" not in r:
            print(f"| {name} | {n} | failed: {r.get('error', '')[:60]} | | | | | | |")
            continue
        dv, top = compare(r, res["ours"][name]) if n != "ours" else (None, None)
        dg, _ = compare(r, res["gtopen"][name]) if "gtopen" in res and n != "gtopen" else (None, None)
        fmt = lambda v: "" if v is None else f"{v:.3f}"
        print(f"| {name} | {n} | {r.get('solve_s', r.get('wall', 0)):.2f}s | {r.get('iterations')} | "
              f"{r.get('expl', float('nan')):.3f}% | {r.get('peak_mb') or 0:.0f} | {fmt(dv)} | {top or ''} | {fmt(dg)} |")

print()
print("| Solver | Turn median | Turn max | River median | River max | Peak MB max | Mean distance to ours |")
print("|---|---|---|---|---|---|---|")
for n in solvers:
    rows = [res[n][k] for k in names if res[n].get(k, {}).get("expl") is not None]
    t = sorted(r.get("solve_s", r["wall"]) for r in rows if "turn" in r["name"])
    v = sorted(r.get("solve_s", r["wall"]) for r in rows if "river" in r["name"])
    dist = [compare(res[n][k], res["ours"][k])[0] for k in names if n != "ours" and k in res[n]]
    dist = [x for x in dist if x is not None]
    print(f"| {n} | {statistics.median(t) if t else 0:.2f}s | {max(t) if t else 0:.2f}s | "
          f"{statistics.median(v) if v else 0:.2f}s | {max(v) if v else 0:.2f}s | "
          f"{max((r.get('peak_mb') or 0) for r in rows) if rows else 0:.0f} | "
          f"{statistics.mean(dist) if dist else 0:.3f} |")
