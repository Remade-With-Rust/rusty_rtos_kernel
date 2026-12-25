"""Self instructions per function and per source line, for each row's bracket.

    census.py LOG DIS OUT [row]    all rows, or one row with its hot lines
"""
import collections, re, sys
log, dis, out = sys.argv[1:4]
pick = sys.argv[4] if len(sys.argv) > 4 else None
names = re.findall(r"^ROW (\S+) ", open(out, encoding="utf-8", errors="replace").read(), re.M)
ins, entry, sym, src = {}, {}, None, "?"
for l in open(dis, encoding="utf-8", errors="replace"):
    if m := re.match(r"^([0-9a-f]{8}) <(.*)>:$", l):
        sym = re.sub(r"::h[0-9a-f]{16}$", "", m[2]); entry[int(m[1], 16)] = sym; src = "?"
    elif m := re.match(r"^([0-9a-f]{8}):\s+(.*)$", l):
        ins[int(m[1], 16)] = (sym, src, m[2].strip())
    elif m := re.match(r"^; (.*):(\d+)", l):
        src = "/".join(re.split(r"[\\/]", m[1])[-2:]) + ":" + m[2]
marks = {a for a, (_, _, t) in ins.items() if re.search(r"csrr\s+\w+, minstret$", t)}
tbs, cur, inside, n = {}, None, False, 0
S = [collections.Counter() for _ in names]; L = [collections.Counter() for _ in names]; C = [collections.Counter() for _ in names]
def short(f): return f.split('>::')[-1].split('::<')[0][-60:]
def run(tb):
    global inside, n
    for a in tbs.get(tb, ()):
        if a in marks:
            if inside: n += 1
            inside = not inside; continue
        if inside and n < len(names):
            f, s, _ = ins.get(a, ("?", "?", "")); S[n][f] += 1; L[n][(s, f)] += 1
            if a in entry: C[n][f] += 1
for l in open(log, encoding="utf-8", errors="replace"):
    if l.startswith("IN:"): cur = []; continue
    if cur is not None:
        if m := re.match(r"0x([0-9a-f]+):", l): cur.append(int(m[1], 16)); continue
        if cur: tbs[cur[0]] = cur
        cur = None
    if l.startswith("Trace ") and (m := re.search(r"\[[0-9a-f]+/([0-9a-f]+)/", l)): run(int(m[1], 16))
for i, r in enumerate(names):
    if pick and r != pick: continue
    t = sum(S[i].values()) or 1
    print(f"== {r}: {t} instructions (tiny corpus)")
    for f, c in S[i].most_common(20 if pick else 9): print(f"  {c:9} {100*c/t:5.1f}%  calls={C[i][f]:<7} {short(f)}")
    if pick:
        print("  -- lines"); [print(f"  {c:9} {100*c/t:5.1f}%  {s}  [{short(f)}]") for (s, f), c in L[i].most_common(30)]
