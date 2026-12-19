"""Writes audit/spots.json: general heads-up turn and river spots, wider and
deeper than any one app uses, with a few hero combos per spot to compare."""
import json, os
from ranges import expand, to_string, combos

BTN = "22+,A2s+,K2s+,Q4s+,J6s+,T6s+,96s+,85s+,75s+,64s+,54s,A2o+,K8o+,Q9o+,J9o+,T8o+,98o"
BB = ("22-JJ,A2s-AJs,K2s-KQs,Q4s+,J6s+,T6s+,96s+,85s+,74s+,63s+,53s+,43s,A2o-AJo,K7o-KQo,Q8o+,J8o+,"
      "T8o+,97o+,87o,76o,65o:0.5")
SB3 = "QQ+,AKs,AKo,JJ:0.5,TT:0.5,AQs,AJs:0.5,A5s,A4s,KQs,K9s:0.5,QJs:0.5,76s:0.5,65s:0.5"
BTN3C = "22-JJ,QQ:0.3,AQs-ATs,AQo,KQs-KTs,QJs,QTs,JTs,T9s,98s,87s,76s,65s,54s,KQo"
CO4 = "QQ+,AKs,AKo,A5s:0.5"
BTN4C = "QQ-JJ,KK:0.5,AKs,AKo:0.5,AQs:0.5"

STD = {"bet": [33, 75, 150], "raise": [300]}
SPOTS = [
    # name, street, board, oop, ip, pot, stack, first menu, later menu, line
    ("srp-turn-dry", "turn", "Ks 7d 2c 4h", BB, BTN, 5.5, 97.5, STD, {"bet": [75], "raise": [300]}, []),
    ("srp-turn-dry-vs-check", "turn", "Ks 7d 2c 4h", BB, BTN, 5.5, 97.5, STD, {"bet": [75], "raise": [300]}, ["check"]),
    ("srp-turn-wet-4sizes", "turn", "Th 9h 8c 2d", BB, BTN, 5.5, 97.5,
     {"bet": [25, 50, 100, 200], "raise": [300]}, {"bet": [75], "raise": [300]}, []),
    ("srp-turn-deep-200bb", "turn", "Qd 8s 3c 3h", BB, BTN, 5.5, 197.5,
     {"bet": [33, 75, 150, 250], "raise": [300]}, {"bet": [75, 150], "raise": [300]}, []),
    ("3bp-turn", "turn", "Ac 8d 5s Qh", SB3, BTN3C, 20.0, 80.0, {"bet": [33, 66, 125], "raise": [300]},
     {"bet": [66], "raise": [300]}, []),
    ("3bp-turn-vs-check", "turn", "Ac 8d 5s Qh", SB3, BTN3C, 20.0, 80.0, {"bet": [33, 66, 125], "raise": [300]},
     {"bet": [66], "raise": [300]}, ["check"]),
    ("srp-river-dry", "river", "Ks 7d 2c 4h As", BB, BTN, 16.0, 92.0, STD, None, []),
    ("srp-river-facing-75", "river", "Ks 7d 2c 4h As", BB, BTN, 16.0, 92.0, STD, None, ["bet:12"]),
    ("srp-river-monotone", "river", "Jh 8h 3h 5c 2h", BB, BTN, 12.0, 94.0, {"bet": [50, 100], "raise": [300]}, None, []),
    ("3bp-river-paired", "river", "9c 9d 4s Kh 2c", SB3, BTN3C, 40.0, 60.0, STD, None, []),
    ("4bp-river-low-spr", "river", "Jc 6d 2h 2s 9c", CO4, BTN4C, 45.0, 25.0, {"bet": [50], "raise": [300]}, None, []),
]


def main():
    out = []
    for name, street, board, oop, ip, pot, stack, first, later, line in SPOTS:
        dead = board.split()
        o, i = expand(oop), expand(ip)
        hero = "oop" if not line else "ip"
        pool = sorted(combos(o if hero == "oop" else i, dead))
        step = max(1, len(pool) // 10)
        heroes = [c for c, _ in pool[::step]][:10]
        out.append(dict(name=name, street=street, board=board, oop_range=to_string(o), ip_range=to_string(i),
                        pot=pot, stack=stack, first=first, later=later, line=line, hero=hero, heroes=heroes,
                        target=0.3 if street == "turn" else 0.1))
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "spots.json")
    json.dump(out, open(path, "w"), indent=1)
    open(path, "a").write("\n")
    print(len(out), "spots")


main()
