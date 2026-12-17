"""The acceptance workflow's job summary: counts, the scenarios that did not pass, no run."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "acceptance_summary", Path(__file__).resolve().parents[1] / "acceptance-summary.py")
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)


def scenario(name, status, seconds=1.0, message=""):
    return {"name": name, "area": "panels", "isolation": "parallel", "start_seconds": 0.0,
            "status": status, "seconds": seconds, "message": message, "screenshots": 0, "flags": 0}


class AcceptanceSummaryTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.runs = Path(self.folder.name)

    def tearDown(self):
        self.folder.cleanup()

    def run_folder(self, name, scenarios, seconds=600.0):
        folder = self.runs / name
        folder.mkdir()
        (folder / "summary.json").write_text(json.dumps(
            {"scenarios": scenarios, "jobs": 4, "failed": 0, "seconds": seconds, "report": "index.html"}),
            encoding="utf-8")
        return folder

    def test_counts_every_status_and_lists_the_scenarios_that_did_not_pass_worst_first(self):
        self.run_folder("20261211-080000", [
            scenario("startup", "PASS"),
            scenario("viewers_files", "WARN", 47.0, "3 review flag(s)"),
            scenario("files_trash", "SKIP", message="Recycle Bin"),
            scenario("find_query", "FAIL", 12.4, "expected | got\nsecond line"),
        ], seconds=1290.0)
        text = summary.render(self.runs, "Windows")
        self.assertTrue(text.startswith("### Acceptance on Windows\n"))
        self.assertIn("1 PASS, 1 WARN, 1 SKIP, 1 FAIL of 4 in 22 min (4 workers, run 20261211-080000)", text)
        rows = [line for line in text.splitlines() if line.startswith("| ") and "`" in line]
        self.assertEqual([row.split("`")[1] for row in rows], ["viewers_files", "files_trash", "find_query"])
        # One table row per scenario: separators escaped, lines joined.
        self.assertIn("| FAIL | `find_query` | 12 | expected \\| got second line |", text)
        self.assertNotIn("`startup`", text)

    def test_the_newest_finished_run_is_summarized(self):
        self.run_folder("20261211-070000", [scenario("old", "FAIL")])
        self.run_folder("20261211-080000", [scenario("new", "FAIL")])
        (self.runs / "20261211-090000").mkdir()  # still running: no summary.json
        text = summary.render(self.runs, "Linux")
        self.assertIn("`new`", text)
        self.assertNotIn("`old`", text)

    def test_a_run_without_a_report_says_so(self):
        text = summary.render(self.runs, "Linux")
        self.assertIn("No finished run", text)
        (self.runs / "20261211-080000").mkdir()
        (self.runs / "20261211-080000" / "summary.json").write_text("{", encoding="utf-8")
        self.assertIn("cannot be read", summary.render(self.runs, "Linux"))

    def test_long_headlines_are_cut(self):
        self.run_folder("20261211-080000", [scenario("long", "FAIL", message="x" * 1000)])
        row = next(line for line in summary.render(self.runs, "Linux").splitlines() if "`long`" in line)
        self.assertLess(len(row), summary.MESSAGE_LIMIT + 40)
        self.assertTrue(row.endswith("… |"))

    def test_it_appends_to_the_job_summary_in_utf8(self):
        self.run_folder("20261211-080000", [scenario("viewers_files", "WARN", message="Install… offer")])
        target = self.runs / "step-summary.md"
        target.write_text("before\n", encoding="utf-8")
        self.assertEqual(summary.main(["--run-dir", str(self.runs), "--platform", "Windows",
                                       "--append-to", str(target)]), 0)
        text = target.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("before\n### Acceptance on Windows\n"))
        self.assertIn("Install… offer", text)


if __name__ == "__main__":
    unittest.main()
