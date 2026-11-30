"""Tests for leaderboard.py: real submissions, spam and broken ones.

    python3 -m unittest discover -s .github/scripts
"""

import json
import tempfile
import unittest
from pathlib import Path

import leaderboard as lb

HERE = Path(__file__).parent
# Written by the Rust test `submission_fixture_is_current`: exactly what
# `proczoo census --submit` puts into the form.
SUBMISSION = (HERE / "fixtures" / "submission.txt").read_text(encoding="utf-8")
URL = "https://github.com/tobiaskohler/proczoo"


def form(census, public=True):
    """The issue body as GitHub renders the census form (textarea with
    `render: text`, then the checkbox)."""
    tick = "X" if public else " "
    return (f"### Census\n\n```text\n{census.rstrip()}\n```\n\n"
            f"### Public\n\n- [{tick}] I understand this issue is public\n")


def change(key, value):
    lines = [l if not l.startswith(key + " ") else f"{key} {value}" for l in SUBMISSION.splitlines()]
    return "\n".join(lines)


class Board(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.board = Path(self.dir.name)

    def tearDown(self):
        self.dir.cleanup()

    def submit(self, body, author="octo-cat", at="2026-11-29T21:00:00Z"):
        return lb.run(self.board, body, author, at, URL)

    def records(self):
        p = self.board / "data" / "records.json"
        return json.loads(p.read_text()) if p.exists() else {}

    def assert_rejected(self, body, author="octo-cat", **kw):
        status, reply = self.submit(body, author, **kw)
        self.assertEqual(status, "rejected", reply)
        self.assertEqual(self.records().get(author), None)
        return reply

    # --- real submissions -------------------------------------------------

    def test_the_real_submission_is_recorded(self):
        status, reply = self.submit(form(SUBMISSION))
        self.assertEqual(status, "recorded", reply)
        r = self.records()["octo-cat"]
        self.assertEqual((r["hydra_heads"], r["kaiju_gb"], r["robots"]), (38, 21.8, 4))
        self.assertEqual((r["zoodex_found"], r["zoodex_total"]), (9, 17))
        self.assertIn("ranks #1", reply)
        self.assertIn("unverified", reply)
        md = (self.board / "LEADERBOARD.md").read_text()
        self.assertIn("[octo-cat](https://github.com/octo-cat)", md)
        self.assertIn("38 heads", md)
        self.assertIn("octo-cat", (self.board / "index.html").read_text())

    def test_fence_without_language_and_windows_line_ends(self):
        body = form(SUBMISSION).replace("```text", "```").replace("\n", "\r\n")
        self.assertEqual(self.submit(body)[0], "recorded")

    def test_ranks_and_a_newer_census_replaces_the_older(self):
        self.submit(form(change("hydra_heads", 61)), "alice")
        self.submit(form(change("hydra_heads", 12)), "bob", at="2026-11-29T22:00:00Z")
        status, reply = self.submit(form(change("hydra_heads", 40)), "carol")
        self.assertEqual(status, "recorded")
        self.assertEqual(lb.rank_of(self.records(), "hydra_heads", "carol"), 2)
        # Alice comes back the next day with fewer tabs.
        self.submit(form(change("hydra_heads", 5)), "alice", at="2026-11-30T22:00:00Z")
        self.assertEqual(self.records()["alice"]["hydra_heads"], 5)
        self.assertEqual(lb.rank_of(self.records(), "hydra_heads", "carol"), 1)

    def test_the_reply_brags_about_the_best_rank(self):
        self.submit(form(change("robots", 90)), "alice")
        status, reply = self.submit(form(change("robots", 1)), "bob")
        # Bob is second in robots but first nowhere else either? He ties
        # Alice on everything else, and wins ties alphabetically after her.
        self.assertRegex(reply, r"ranks #\d")
        self.assertNotIn("@", reply)

    def test_a_quiet_zoo(self):
        body = form("\n".join(
            [lb.HEADER, "date 2026-11-29", "creatures 3", "hydra_heads 0", "kaiju_gb 0.0",
             "robots 0", "zombies 0", "oldest_days 0", "zoodex 0/17"]))
        status, reply = self.submit(body)
        self.assertEqual(status, "recorded")
        self.assertIn("nothing yet to rank", reply)

    # --- spam and broken submissions -----------------------------------------

    def test_spam(self):
        for body in ["", "BUY CHEAP WATCHES http://spam.example", "### Census\n\nhello",
                     "### Census\n\n_No response_\n", "x" * 10_000]:
            self.assert_rejected(body)

    def test_wrong_header_or_version(self):
        self.assert_rejected(form(SUBMISSION.replace(lb.HEADER, "proczoo-census v2")))
        self.assert_rejected(form("date 2026-11-29\n" + SUBMISSION))

    def test_unknown_missing_and_duplicate_keys(self):
        self.assert_rejected(form(SUBMISSION + "favourite_animal cat\n"))
        self.assert_rejected(form(change("robots", "4").replace("robots 4\n", "")))
        self.assert_rejected(form(SUBMISSION + "robots 9\n"))
        self.assert_rejected(form(SUBMISSION.replace("robots 4", "robots  4")))

    def test_numbers_out_of_bounds_or_malformed(self):
        for key, value in [("hydra_heads", 1_000_000), ("hydra_heads", -1), ("robots", "4.5"),
                           ("kaiju_gb", "9999.0"), ("kaiju_gb", "1e3"), ("kaiju_gb", "21.85"),
                           ("zombies", "0x10"), ("creatures", 0), ("oldest_days", 99_999),
                           ("zoodex", "18/17"), ("zoodex", "5/0"), ("zoodex", "a/b"),
                           ("date", "2025-01-01"), ("date", "2099-01-01"), ("date", "2026-13-40"),
                           ("robots", "٣")]:
            with self.subTest(key=key, value=value):
                self.assert_rejected(form(change(key, value)))

    def test_numbers_that_do_not_add_up(self):
        self.assert_rejected(form(change("robots", 450)))  # 450 robots, 412 creatures

    def test_injection_attempts_never_reach_the_board_or_the_reply(self):
        nasty = ["@everyone", "<script>alert(1)</script>", "[click](http://evil.example)",
                 "```", "${{ secrets.GITHUB_TOKEN }}", "$(rm -rf /)"]
        for n in nasty:
            with self.subTest(n=n):
                reply = self.assert_rejected(form(SUBMISSION + n + "\n"))
                self.assertNotIn(n, reply)
                reply = self.assert_rejected(form(change("robots", n)))
                self.assertNotIn(n, reply)

    def test_bad_logins_and_blocked_keepers(self):
        for login in ["", "-dash", "a" * 40, "<b>x</b>", "with space", "under_score"]:
            with self.subTest(login=login):
                self.assertEqual(self.submit(form(SUBMISSION), login)[0], "rejected")
        (self.board / "data").mkdir()
        (self.board / "data" / "blocked.txt").write_text("# spammers\nSpammer\n")
        self.assert_rejected(form(SUBMISSION), "spammer")

    def test_one_census_a_day(self):
        self.assertEqual(self.submit(form(SUBMISSION))[0], "recorded")
        reply = self.assert_rejected_keeps(form(change("hydra_heads", 99)), at="2026-11-29T23:00:00Z")
        self.assertIn("tomorrow", reply)
        self.assertEqual(self.submit(form(change("hydra_heads", 99)), at="2026-11-30T21:00:00Z")[0],
                         "recorded")

    def assert_rejected_keeps(self, body, **kw):
        before = self.records()
        status, reply = self.submit(body, **kw)
        self.assertEqual(status, "rejected")
        self.assertEqual(self.records(), before)
        return reply

    def test_logins_are_escaped_in_the_page(self):
        self.submit(form(SUBMISSION), "a-b")
        page = (self.board / "index.html").read_text()
        self.assertNotIn("<script", page)
        self.assertIn('href="https://github.com/a-b"', page)


    def test_a_burst_of_issues_is_recorded_oldest_first(self):
        issues = [
            {"number": 3, "author": {"login": "carol"}, "createdAt": "2026-11-29T21:03:00Z",
             "body": form(change("hydra_heads", 3))},
            {"number": 1, "author": {"login": "alice"}, "createdAt": "2026-11-29T21:01:00Z",
             "body": form(change("hydra_heads", 1))},
            {"number": 2, "author": {"login": "bob"}, "createdAt": "2026-11-29T21:02:00Z",
             "body": "spam"},
            {"number": "x", "author": None, "body": None},
        ]
        out = self.board / "replies"
        done = lb.run_all(self.board, issues, out, URL)
        self.assertEqual(done, {1: "recorded", 2: "rejected", 3: "recorded"})
        self.assertEqual(sorted(self.records()), ["alice", "carol"])
        self.assertEqual((out / "2.status").read_text().strip(), "rejected")
        self.assertIn("ranks #1", (out / "3.md").read_text())


    def test_the_page_has_podiums_portraits_and_media(self):
        self.submit(form(change("robots", 1)), "solo")
        page = (self.board / "index.html").read_text()
        self.assertIn('class="step p1"', page)
        self.assertIn('src="media/icons/hydra.png"', page)
        self.assertIn("1 robot<", page)
        self.assertIn("https://github.com/solo.png", page)
        media = HERE.parent.parent / "media"
        lb.copy_media(media, self.board)
        self.assertTrue((self.board / "media" / "hero.gif").exists())
        self.assertTrue((self.board / "media" / "icons" / "kaiju.png").exists())


if __name__ == "__main__":
    unittest.main()
