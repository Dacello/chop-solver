"""Expands range shorthand (22+, A2s+, KTo-K8o, AK) into class tokens with weights,
so every solver in the audit gets identical input."""
R = "23456789TJQKA"


def _span(a, b):
    lo, hi = sorted((R.index(a), R.index(b)))
    return [R[i] for i in range(lo, hi + 1)]


def expand(text):
    out = {}
    for item in text.split(","):
        item = item.strip()
        if not item:
            continue
        hand, _, w = item.partition(":")
        w = float(w) if w else 1.0
        for tok in _tokens(hand):
            out[tok] = w
    return out


def _tokens(h):
    if "-" in h:
        a, b = h.split("-")
        if a[0] == a[1]:
            return [r + r for r in _span(a[0], b[0])]
        suf = a[2:]
        return [a[0] + r + suf for r in _span(a[1], b[1])]
    plus = h.endswith("+")
    h = h.rstrip("+")
    if not plus:
        return [h]
    if h[0] == h[1]:
        return [r + r for r in R[R.index(h[0]):]]
    suf = h[2:]
    hi = R.index(h[0])
    return [h[0] + R[i] + suf for i in range(R.index(h[1]), hi)]


def to_string(classes):
    return ",".join(t if w == 1.0 else f"{t}:{w:g}" for t, w in classes.items())


def combos(classes, dead):
    """Every (combo, weight) in the classes, minus combos holding a dead card."""
    out = []
    for tok, w in classes.items():
        r1, r2, kind = tok[0], tok[1], tok[2:]
        for s1 in "cdhs":
            for s2 in "cdhs":
                a, b = r1 + s1, r2 + s2
                if r1 == r2 and s1 >= s2:
                    continue
                if r1 != r2 and kind == "s" and s1 != s2:
                    continue
                if r1 != r2 and kind == "o" and s1 == s2:
                    continue
                if a in dead or b in dead:
                    continue
                out.append((a + b, w))
    return out
