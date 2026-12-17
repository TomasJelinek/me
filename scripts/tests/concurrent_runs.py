"""Independent child processes of one test, started together."""
from concurrent.futures import ThreadPoolExecutor
import os


def run_all(run, cases):
    """`run(case)` for every case, the cases at once, returned in the cases' order.

    For checks that each start a script in a process of its own and share nothing but
    read-only fixtures (argument errors, for example): each case still runs alone in its
    process, so running them together keeps what each one checks and overlaps their
    start-up times, which dominate (about 2 s for each PowerShell process on Windows).
    """
    cases = list(cases)
    if not cases:
        return []
    workers = min(len(cases), max(2, os.cpu_count() or 2))
    with ThreadPoolExecutor(max_workers=workers) as pool:
        return list(pool.map(run, cases))
