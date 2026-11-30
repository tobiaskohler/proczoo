#!/usr/bin/env python3
"""The zoo leaderboard: records census issues and writes the board.

Run by .github/workflows/leaderboard.yml. Standard library only. Every open
issue labelled "census" comes in as JSON from `gh issue list` (so a burst of
issues is never lost, even when GitHub drops a waiting run):

    python3 leaderboard.py --board DIR --issues issues.json --replies OUT

Each issue gets OUT/<number>.md (the narrator's reply) and OUT/<number>.status
("recorded" or "rejected"). DIR holds data/records.json and data/blocked.txt
and receives LEADERBOARD.md and index.html.

Everything in an issue is a stranger's text. It is parsed strictly, every
number is bounded, and the reply is built only from the validated numbers
and the login (checked against GitHub's login rules), never from the text.
"""

import argparse
import datetime as dt
import html
import json
import os
import re
import shutil
import sys
from pathlib import Path

HEADER = "proczoo-census v1"
MAX_BODY = 6000
# One accepted census per account per day.
COOLDOWN = dt.timedelta(hours=20)
LOGIN = re.compile(r"^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$", re.ASCII)
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$", re.ASCII)
INT = re.compile(r"^\d{1,7}$", re.ASCII)
GB = re.compile(r"^\d{1,4}(?:\.\d)?$", re.ASCII)
ZOODEX = re.compile(r"^(\d{1,3})/(\d{1,3})$", re.ASCII)

# key: (kind, lowest, highest). Plausibility limits: generous, not proof.
FIELDS = {
    "date": ("date", None, None),
    "creatures": ("int", 1, 100_000),
    "hydra_heads": ("int", 0, 2_000),
    "kaiju_gb": ("gb", 0, 2_048),
    "robots": ("int", 0, 500),
    "zombies": ("int", 0, 50_000),
    "oldest_days": ("int", 0, 3_650),
    "zoodex": ("zoodex", 0, 200),
}

# Leaderboard categories: (key, title, unit, value of a record).
CATEGORIES = [
    ("hydra_heads", "🐍 Largest Hydra", "heads", lambda r: r["hydra_heads"]),
    ("kaiju_gb", "🐉 Heaviest Kaiju", "GB", lambda r: r["kaiju_gb"]),
    ("robots", "🤖 Robot Army", "robots", lambda r: r["robots"]),
    ("zombies", "🧟 Zombie Apocalypse", "zombies", lambda r: r["zombies"]),
    ("oldest_days", "👵 Oldest Creature", "days", lambda r: r["oldest_days"]),
    ("zoodex", "📖 Zoodex", "found", lambda r: r["zoodex_found"]),
]
TOP = 10


class Rejected(Exception):
    """The census can't be recorded; the message is safe to show (it never
    repeats the issue's text)."""


def census_block(body):
    """The text under the form's "### Census" heading, without the code fence."""
    if len(body) > MAX_BODY:
        raise Rejected("That census is far longer than any census I know.")
    lines = body.replace("\r\n", "\n").split("\n")
    try:
        start = next(i for i, l in enumerate(lines) if l.strip().lower() == "### census")
    except StopIteration:
        raise Rejected("I couldn't find the census in this issue. Please use the census form.")
    block = []
    for l in lines[start + 1:]:
        if l.startswith("### "):
            break
        block.append(l)
    text = [l.strip() for l in block if l.strip()]
    if text and text[0].startswith("```"):
        text = text[1:]
    if text and text[-1].startswith("```"):
        text = text[:-1]
    return text


def parse(body, today):
    """The validated numbers of a census, or Rejected."""
    lines = census_block(body)
    if not lines or lines[0] != HEADER:
        raise Rejected("The census should start the way `proczoo census --submit` writes it.")
    seen = {}
    for line in lines[1:]:
        parts = line.split(" ")
        if len(parts) != 2 or parts[0] not in FIELDS:
            raise Rejected("There is a line in this census I don't understand.")
        key, value = parts
        if key in seen:
            raise Rejected("Some numbers appear twice in this census.")
        seen[key] = value
    missing = [k for k in FIELDS if k not in seen]
    if missing:
        raise Rejected("Some numbers are missing from this census.")
    rec = {}
    for key, (kind, lo, hi) in FIELDS.items():
        v = seen[key]
        if kind == "date":
            if not DATE.fullmatch(v):
                raise Rejected("The date doesn't look like a date.")
            try:
                d = dt.date.fromisoformat(v)
            except ValueError:
                raise Rejected("The date doesn't look like a date.")
            if not (dt.date(2026, 1, 1) <= d <= today + dt.timedelta(days=1)):
                raise Rejected("That census is dated outside of time as we know it.")
            rec["date"] = v
        elif kind == "int":
            if not INT.fullmatch(v) or not (lo <= int(v) <= hi):
                raise Rejected(f"The number for {key} is beyond belief, even for a zoo.")
            rec[key] = int(v)
        elif kind == "gb":
            if not GB.fullmatch(v) or not (lo <= float(v) <= hi):
                raise Rejected("The Kaiju's weight is beyond belief, even for a Kaiju.")
            rec[key] = round(float(v), 1)
        elif kind == "zoodex":
            m = ZOODEX.fullmatch(v)
            if not m:
                raise Rejected("The Zoodex count doesn't look right.")
            found, total = int(m.group(1)), int(m.group(2))
            if not (1 <= total <= hi and 0 <= found <= total):
                raise Rejected("The Zoodex count doesn't look right.")
            rec["zoodex_found"], rec["zoodex_total"] = found, total
    if rec["hydra_heads"] > rec["creatures"] * 64 or rec["robots"] > rec["creatures"]:
        raise Rejected("These numbers don't add up, even by zoo standards.")
    return rec


def load(board):
    data = board / "data"
    records = {}
    p = data / "records.json"
    if p.exists():
        records = json.loads(p.read_text(encoding="utf-8"))
    blocked = set()
    b = data / "blocked.txt"
    if b.exists():
        blocked = {l.strip().lower() for l in b.read_text(encoding="utf-8").splitlines()
                   if l.strip() and not l.startswith("#")}
    return records, blocked


def ranking(records, cat):
    key, _, _, value = next(c for c in CATEGORIES if c[0] == cat)
    rows = [(value(r), login) for login, r in records.items() if value(r) > 0]
    rows.sort(key=lambda x: (-x[0], x[1].lower()))
    return rows


def rank_of(records, cat, login):
    for i, (_, who) in enumerate(ranking(records, cat), start=1):
        if who == login:
            return i
    return None


def fmt(cat, v, r=None):
    if cat == "kaiju_gb":
        return f"{v:.1f} GB"
    if cat == "zoodex" and r is not None:
        return f"{v}/{r['zoodex_total']}"
    unit = next(c[2] for c in CATEGORIES if c[0] == cat)
    if v == 1 and unit.endswith("s"):
        unit = unit[:-1]
    return f"{v} {unit}"


def reply_for(records, login):
    """The narrator's reply: the best rank this zoo earned."""
    r = records[login]
    best = None
    for cat, *_ in CATEGORIES:
        rk = rank_of(records, cat, login)
        if rk is not None and (best is None or rk < best[1]):
            best = (cat, rk)
    quips = {
        "hydra_heads": ("Your Hydra ({} heads)", "Please close some tabs."),
        "kaiju_gb": ("Your Kaiju ({:.1f} GB)", "The floor is holding. For now."),
        "robots": ("Your robot army ({} robots)", "They are writing code. Possibly about you."),
        "zombies": ("Your zombie horde ({} zombies)", "Someone should talk to their parents."),
        "oldest_days": ("Your oldest creature ({} days)", "Have you considered a reboot? It hasn't."),
        "zoodex": ("Your Zoodex ({}/" + str(r["zoodex_total"]) + ")", "A collector of rare taste."),
    }
    if best is None:
        return ("Recorded. A quiet zoo, with nothing yet to rank. "
                "The zoologists respect a calm habitat.\n\n"
                "_Records are unverified, like all great zoology._")
    cat, rk = best
    what, quip = quips[cat]
    value = r["zoodex_found"] if cat == "zoodex" else r[cat]
    return (f"Recorded. {what.format(value)} now ranks #{rk} in the world. {quip}\n\n"
            "_Records are unverified, like all great zoology._")


def leaderboard_md(records, url):
    out = ["# 🦁 proczoo leaderboard", "",
           "Submitted with `proczoo census --submit`. "
           "Unverified, like all great zoology.", ""]
    for cat, title, _, value in CATEGORIES:
        rows = ranking(records, cat)[:TOP]
        out += [f"## {title}", ""]
        if not rows:
            out += ["_Nobody yet._", ""]
            continue
        out += ["| # | Keeper | Record |", "|---:|---|---:|"]
        for i, (v, login) in enumerate(rows, start=1):
            out.append(f"| {i} | [{login}](https://github.com/{login}) | {fmt(cat, v, records[login])} |")
        out.append("")
    out.append(f"{len(records)} zoos counted. Get yours: {url}")
    return "\n".join(out) + "\n"


# The portrait on each category's card (media/icons/<species>.png).
ICONS = {
    "hydra_heads": "hydra",
    "kaiju_gb": "kaiju",
    "robots": "robot",
    "zombies": "zombie",
    "oldest_days": "oma_init",
    "zoodex": "critter",
}
BLURBS = {
    "hydra_heads": "One head per browser process. Please close some tabs.",
    "kaiju_gb": "Local language models, weighed in RAM.",
    "robots": "Coding agents at work, all at once.",
    "zombies": "Finished processes nobody collected.",
    "oldest_days": "The longest-running creature, in days.",
    "zoodex": "Species and feats spotted on one computer.",
}


def share(records, test):
    """Percentage of zoos for which `test` holds."""
    if not records:
        return 0
    return round(100 * sum(1 for r in records.values() if test(r)) / len(records))


def index_html(records, url):
    """The leaderboard page: one card per category, a podium for the top
    three, avatars from GitHub. Every value is escaped; logins have already
    passed GitHub's login rules."""
    esc = html.escape
    avatar = lambda login: f"https://github.com/{esc(login)}.png?size=24"
    cards = []
    for cat, title, _, value in CATEGORIES:
        rows = ranking(records, cat)[:TOP]
        best = rows[0][0] if rows else 0
        podium = []
        for place, (v, login) in zip((1, 2, 3), rows[:3]):
            podium.append(
                f'<a class="step p{place}" href="https://github.com/{esc(login)}">'
                f'<img class="avatar" src="{avatar(login)}" alt="" loading="lazy">'
                f'<span class="who">{esc(login)}</span>'
                f'<span class="val">{esc(fmt(cat, v, records[login]))}</span>'
                f'<span class="block">{place}</span></a>'
            )
        rest = []
        for i, (v, login) in enumerate(rows[3:], start=4):
            width = max(2, round(100 * v / best)) if best else 0
            rest.append(
                f'<li><span class="rank">{i}</span>'
                f'<img class="avatar small" src="{avatar(login)}" alt="" loading="lazy">'
                f'<a href="https://github.com/{esc(login)}">{esc(login)}</a>'
                f'<span class="bar"><i style="width:{width}%"></i></span>'
                f'<span class="val">{esc(fmt(cat, v, records[login]))}</span></li>'
            )
        body = (f'<div class="podium">{"".join(podium)}</div>'
                + (f'<ol class="rest">{"".join(rest)}</ol>' if rest else "")
                if rows else '<p class="empty">Nobody yet. This could be you.</p>')
        name = title.split(" ", 1)[1]
        cards.append(
            f'<section class="card"><header>'
            f'<img class="icon" src="media/icons/{ICONS[cat]}.png" alt="">'
            f'<div><h2>{esc(name)}</h2><p>{esc(BLURBS[cat])}</p></div></header>{body}</section>'
        )
    n = len(records)
    stats = [
        (f"{n}", "zoos counted"),
        (f"{share(records, lambda r: r['kaiju_gb'] > 0)}%", "keep a Kaiju"),
        (f"{share(records, lambda r: r['hydra_heads'] > 0)}%", "feed a Hydra"),
        (f"{share(records, lambda r: r['robots'] > 0)}%", "employ robots"),
        (f"{share(records, lambda r: r['zombies'] > 0)}%", "have zombies"),
    ]
    strip = "".join(f'<div><b>{esc(a)}</b><span>{esc(b)}</span></div>' for a, b in stats)
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>proczoo · World Zoo Leaderboard</title>
<meta name="description" content="The biggest Hydras, heaviest Kaijus and largest robot armies, counted with proczoo.">
<style>
:root{{--ink:#181425;--night:#262b44;--slate:#3a4466;--grey:#8b9bb4;--sand:#ead4aa;--gold:#feae34;
--silver:#c0cbdc;--bronze:#be4a2f;--green:#63c74d;--sky:#0099db;--cyan:#2ce8f5}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--ink);color:var(--sand);font:15px/1.5 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}}
a{{color:inherit;text-decoration:none}} a:hover{{color:var(--cyan)}}
img{{image-rendering:pixelated}}
.hero{{background:var(--sky);text-align:center;border-bottom:6px solid var(--night)}}
.hero img{{display:block;margin:0 auto;width:100%;max-width:768px}}
main{{max-width:1080px;margin:0 auto;padding:24px 16px 48px}}
h1{{font-size:28px;margin:8px 0 4px;color:var(--gold);letter-spacing:1px;text-transform:uppercase;text-shadow:3px 3px 0 var(--bronze)}}
.lead{{color:var(--grey);margin:0 0 20px}}
.strip{{display:flex;flex-wrap:wrap;gap:8px;margin:0 0 24px}}
.strip div{{flex:1 1 150px;background:var(--night);border:3px solid var(--slate);padding:10px 12px}}
.strip b{{display:block;font-size:26px;color:var(--gold)}} .strip span{{color:var(--grey)}}
.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(330px,1fr));gap:16px}}
.card{{background:var(--night);border:3px solid var(--slate);box-shadow:6px 6px 0 #0c0a12;padding:14px 16px 16px}}
.card header{{display:flex;gap:12px;align-items:flex-end;min-height:72px}}
.icon{{height:64px;width:auto;flex:none}}
.card h2{{margin:0;font-size:18px;color:var(--gold);text-transform:uppercase}}
.card header p{{margin:2px 0 0;color:var(--grey);font-size:13px}}
.podium{{display:flex;align-items:flex-end;justify-content:center;gap:6px;margin:18px 0 6px}}
.step{{order:2;display:flex;flex-direction:column;align-items:center;width:31%;text-align:center}}
.step.p1{{order:2}} .step.p2{{order:1}} .step.p3{{order:3}}
.step .avatar{{width:48px;height:48px;border:3px solid var(--ink);background:var(--slate)}}
.who{{max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:13px;margin-top:4px}}
.step .val{{font-weight:bold}}
.block{{display:block;width:100%;margin-top:6px;color:var(--ink);font-weight:bold;font-size:20px;padding-top:4px;border:3px solid var(--ink)}}
.p1 .block{{background:var(--gold);height:72px}} .p2 .block{{background:var(--silver);height:52px}}
.p3 .block{{background:var(--bronze);height:38px;color:var(--sand)}}
.p1 .avatar{{border-color:var(--gold)}}
.rest{{list-style:none;margin:10px 0 0;padding:0}}
.rest li{{display:grid;grid-template-columns:26px 24px minmax(0,1fr) 18% auto;gap:8px;align-items:center;padding:4px 0;border-top:2px solid var(--slate)}}
.rest a{{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.rank{{color:var(--grey);text-align:right}} .avatar.small{{width:24px;height:24px}}
.bar{{height:10px;background:var(--ink)}} .bar i{{display:block;height:100%;background:var(--green)}}
.empty{{color:var(--grey);text-align:center;margin:28px 0 12px}}
.join{{margin-top:28px;background:var(--night);border:3px dashed var(--slate);padding:16px;text-align:center}}
.join code{{display:inline-block;background:var(--ink);color:var(--green);padding:6px 12px;margin:6px 0;font-size:16px}}
footer{{color:var(--grey);text-align:center;margin-top:28px;font-size:13px}}
</style></head><body>
<div class="hero"><img src="media/hero.gif" alt="A pixel-art zoo of running programs"></div>
<main>
<h1>World Zoo Leaderboard</h1>
<p class="lead">Every computer is a zoo. These are the wildest ones, counted with proczoo.</p>
<div class="strip">{strip}</div>
<div class="grid">{''.join(cards)}</div>
<div class="join">Count your own zoo and join the board:<br><code>proczoo census --submit</code><br>
Numbers only, never a process name. You see everything before you send it.</div>
<footer>Records are unverified, like all great zoology. · <a href="{esc(url)}">proczoo on GitHub</a></footer>
</main></body></html>
"""


def copy_media(src, board):
    """The hero GIF and the species portraits the page shows."""
    src, dst = Path(src), Path(board) / "media"
    (dst / "icons").mkdir(parents=True, exist_ok=True)
    if (src / "hero.gif").exists():
        shutil.copyfile(src / "hero.gif", dst / "hero.gif")
    for icon in sorted((src / "icons").glob("*.png")):
        shutil.copyfile(icon, dst / "icons" / icon.name)


def run(board, body, author, created_at, url):
    """Records one census. Returns (status, reply)."""
    board = Path(board)
    if not LOGIN.fullmatch(author or ""):
        return "rejected", "I can't record this census."
    records, blocked = load(board)
    if author.lower() in blocked:
        return "rejected", "This zoo is closed to new records."
    try:
        now = dt.datetime.fromisoformat(created_at.replace("Z", "+00:00"))
    except ValueError:
        now = dt.datetime.now(dt.timezone.utc)
    if now.tzinfo is None:
        now = now.replace(tzinfo=dt.timezone.utc)
    prev = records.get(author)
    if prev and now - dt.datetime.fromisoformat(prev["at"]) < COOLDOWN:
        return "rejected", ("You already sent a census today. The zoologists need time "
                            "to recover. Come back tomorrow.")
    try:
        rec = parse(body, now.date())
    except Rejected as e:
        return "rejected", (f"{e}\n\nRun `proczoo census --submit` and send the form it opens; "
                            "it fills everything in for you.")
    rec["at"] = now.isoformat()
    records[author] = rec
    (board / "data").mkdir(parents=True, exist_ok=True)
    (board / "data" / "records.json").write_text(
        json.dumps(records, indent=1, sort_keys=True, ensure_ascii=True) + "\n", encoding="utf-8")
    (board / "LEADERBOARD.md").write_text(leaderboard_md(records, url), encoding="utf-8")
    (board / "index.html").write_text(index_html(records, url), encoding="utf-8")
    return "recorded", reply_for(records, author)


def run_all(board, issues, replies, url):
    """Records every issue, oldest first. Returns {number: status}."""
    out = Path(replies)
    out.mkdir(parents=True, exist_ok=True)
    done = {}
    for issue in sorted(issues, key=lambda i: (i.get("createdAt") or "", i.get("number") or 0)):
        number = issue.get("number")
        if not isinstance(number, int):
            continue
        author = (issue.get("author") or {}).get("login") or ""
        status, reply = run(board, issue.get("body") or "", author, issue.get("createdAt") or "", url)
        (out / f"{number}.md").write_text(reply + "\n", encoding="utf-8")
        (out / f"{number}.status").write_text(status + "\n", encoding="utf-8")
        done[number] = status
    return done


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--board", required=True)
    ap.add_argument("--issues", required=True, help="JSON from gh issue list")
    ap.add_argument("--replies", required=True)
    ap.add_argument("--url", default="https://github.com/tobiaskohler/proczoo")
    ap.add_argument("--media", help="media/ of the main branch (hero GIF, icons)")
    a = ap.parse_args()
    if a.media:
        copy_media(a.media, a.board)
    issues = json.loads(Path(a.issues).read_text(encoding="utf-8"))
    done = run_all(a.board, issues if isinstance(issues, list) else [], a.replies, a.url)
    for number, status in done.items():
        print(number, status)
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(f"recorded={int('recorded' in done.values())}\n")


if __name__ == "__main__":
    sys.exit(main())
