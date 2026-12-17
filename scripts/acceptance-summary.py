#!/usr/bin/env python3
"""Markdown summary of an acceptance run, for the acceptance workflow's job summary.

Reads the newest run folder below --run-dir that holds a summary.json
(docs/developer/acceptance.md, "Results") and prints the counts per status and every
scenario that did not pass, with its headline. Without a finished run it says so. It
never fails the step: the suite's own exit status decides the job.
"""
import argparse
import json
from collections import Counter
from pathlib import Path

ORDER = ("PASS", "WARN", "PENDING", "SKIP", "FAIL", "TIMEOUT", "NOT RUN")
MESSAGE_LIMIT = 300


def cell(text):
    """One Markdown table cell: one line, no column separators, bounded length."""
    text = " ".join(str(text).split()).replace("|", "\\|")
    return text if len(text) <= MESSAGE_LIMIT else text[:MESSAGE_LIMIT - 1] + "…"


def newest_summary(run_dir):
    runs = [path for path in run_dir.glob("*/summary.json") if path.is_file()]
    return max(runs, key=lambda path: path.parent.name, default=None)


def render(run_dir, platform):
    heading = f"### Acceptance on {platform}"
    path = newest_summary(run_dir)
    if path is None:
        return f"{heading}\n\nNo finished run: the suite stopped before its report (see console.txt).\n"
    try:
        summary = json.loads(path.read_text(encoding="utf-8"))
        scenarios = list(summary["scenarios"])
    except (OSError, ValueError, KeyError, TypeError) as error:
        return f"{heading}\n\nThe run's summary.json cannot be read: {cell(error)}\n"
    counts = Counter(str(scenario.get("status", "?")) for scenario in scenarios)
    statuses = [status for status in ORDER if counts[status]] + sorted(set(counts) - set(ORDER))
    seconds = summary.get("seconds")
    lines = [
        heading,
        "",
        ", ".join(f"{counts[status]} {status}" for status in statuses)
        + f" of {len(scenarios)}"
        + (f" in {float(seconds) / 60:.0f} min" if isinstance(seconds, (int, float)) else "")
        + f" ({summary.get('jobs', '?')} workers, run {path.parent.name})",
        "",
    ]
    others = [scenario for scenario in scenarios if scenario.get("status") != "PASS"]
    if others:
        lines += ["| Status | Scenario | Seconds | Headline |", "| --- | --- | --- | --- |"]
        for scenario in sorted(others, key=lambda item: (
                ORDER.index(item["status"]) if item.get("status") in ORDER else len(ORDER), item.get("name", ""))):
            duration = scenario.get("seconds")
            lines.append("| {} | `{}` | {} | {} |".format(
                cell(scenario.get("status", "?")), cell(scenario.get("name", "?")),
                f"{float(duration):.0f}" if isinstance(duration, (int, float)) else "",
                cell(scenario.get("message", ""))))
        lines.append("")
    lines.append("The report (index.html, screenshots) is in this run's acceptance artifact.")
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--run-dir", required=True, type=Path, help="the folder given to the suite as --run-dir")
    parser.add_argument("--platform", required=True, help="the platform's name for the heading")
    parser.add_argument("--append-to", type=Path,
                        help="append to this file (the job summary) in UTF-8 instead of printing")
    arguments = parser.parse_args(argv)
    text = render(arguments.run_dir, arguments.platform)
    if arguments.append_to is None:
        print(text, end="")
    else:
        with arguments.append_to.open("a", encoding="utf-8") as summary:
            summary.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
