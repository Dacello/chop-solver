"""Solves the audit spots with ucsandman/postflop's CLI. Usage: drive_postflop.py BINARY OUT.json"""
import json, os, re, subprocess, sys, tempfile
from common import *

BIN, OUT = sys.argv[1], sys.argv[2]


def sizes(pcts):
    return "{ percents = [%s], allin = true }" % ", ".join(f"{p:.1f}" for p in pcts)


def config(s):
    lines = [f'board = "{s["board"]}"', f'oop_range = "{s["oop_range"]}"', f'ip_range = "{s["ip_range"]}"',
             f"effective_stack = {s['stack']}", f"starting_pot = {s['pot']}", f"max_iterations = {MAX_ITERATIONS}",
             f"target_exploitability = {s['target']}", "allin_threshold = 95.0", "raise_cap = 3"]
    streets = [("turn", s["first"]), ("river", s["later"])] if s["street"] == "turn" else [("river", s["first"])]
    for player in ("oop", "ip"):
        for street, m in streets:
            lines += [f"[sizings.{player}.{street}]", f"bet = {sizes(m['bet'])}", f"raise = {sizes(m['raise'])}",
                      f"donk = {sizes(m['bet'])}"]
    return "\n".join(lines) + "\n"


def show(sol, line, combo=None):
    args = [BIN, "show", "--solution", sol, "--line", line] + (["--combo", combo] if combo else [])
    p = subprocess.run(args, capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def line_of(sol, s):
    steps = []
    for step in s["line"]:
        if step == "check":
            steps.append("check")
            continue
        want = float(step.split(":")[1])
        _, out = show(sol, ",".join(steps + ["bet"]))
        tokens = re.findall(r"\b(bet:[\d.]+|allin)\b", out)
        amounts = [(t, s["stack"] if t == "allin" else float(t.split(":")[1])) for t in tokens]
        steps.append(min(amounts, key=lambda ta: abs(ta[1] - want))[0] if amounts else "bet")
    return ",".join(steps)


results = []
for s in spots():
    with tempfile.TemporaryDirectory() as d:
        cfg, sol = os.path.join(d, "spot.toml"), os.path.join(d, "sol.json")
        open(cfg, "w").write(config(s))
        code, out, err, wall, mb = run([BIN, "solve", "--config", cfg, "--threads", "2", "--out", sol])
        row = {"name": s["name"], "wall": wall, "peak_mb": mb, "ok": code == 0}
        if code:
            row["error"] = (out + err)[-600:]
        else:
            meta = json.load(open(sol))["meta"]
            row.update(expl=meta["exploitability_pct_of_pot"], iterations=meta["iterations"], solve_s=meta["wall_seconds"])
            line = line_of(sol, s)
            row["line"], row["combos"] = line, {}
            for h in s["heroes"]:
                _, text = show(sol, line, h)
                pairs = []
                for m in re.finditer(r"^\s+\S+\s+(fold|check|call|all-in|bet to [\d.]+|raise to [\d.]+)\s+([\d.]+)%$",
                                     text, re.M):
                    label = m.group(1)
                    amount = float(label.split(" ")[-1]) if " to " in label else None
                    pairs.append((bucket(label.split(" ")[0], amount, s), float(m.group(2)) / 100))
                if pairs:
                    row["combos"][h] = merge(pairs)
    results.append(row)
    print(s["name"], f"{wall:.1f}s", f"{mb:.0f}MB", row.get("expl"), row.get("iterations"), row.get("error", "")[-200:], flush=True)
json.dump(results, open(OUT, "w"), indent=1)
