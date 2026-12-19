"""Shared pieces of the cross-solver audit: spots, action buckets and timing."""
import json, os, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
MAX_ITERATIONS = 3000
TIMEOUT = 1200


def spots():
    """The audit spots, or only those named in AUDIT_ONLY (comma-separated)."""
    all_spots = json.load(open(os.path.join(HERE, "spots.json")))
    only = [n for n in os.environ.get("AUDIT_ONLY", "").split(",") if n]
    return [s for s in all_spots if not only or s["name"] in only]


def bucket(kind, amount, spot):
    """Names an action the same way for every solver: bets by the nearest menu
    size as a percent of the pot, anything at 95% of the stack as all-in."""
    kind = kind.lower()
    if kind.startswith("all") or (amount is not None and kind not in ("call", "fold", "check")
                                  and amount >= 0.95 * spot["stack"]):
        return "allin"
    for k in ("check", "fold", "call"):
        if kind.startswith(k):
            return k
    if kind.startswith("raise"):
        return "raise"
    pct = 100 * amount / spot["pot"]
    return "bet%d" % min(spot["first"]["bet"], key=lambda p: abs(p - pct))


def merge(pairs):
    out = {}
    for k, f in pairs:
        out[k] = out.get(k, 0.0) + f
    return out


def run(args):
    """Runs a command; returns (exit code, stdout, stderr, seconds, peak RSS in MB)."""
    import tempfile, threading
    started = time.time()
    with tempfile.TemporaryFile("w+") as out, tempfile.TemporaryFile("w+") as err:
        p = subprocess.Popen(args, stdout=out, stderr=err, text=True)
        timer = threading.Timer(TIMEOUT, p.kill)
        timer.start()
        _, status, usage = os.wait4(p.pid, 0)
        timer.cancel()
        out.seek(0), err.seek(0)
        # ru_maxrss is KB on Linux, bytes on macOS
        mb = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)
        return os.waitstatus_to_exitcode(status), out.read(), err.read(), time.time() - started, mb


def facing_amount(spot):
    step = spot["line"][-1] if spot["line"] else ""
    return float(step.split(":")[1]) if step.startswith("bet:") else None
