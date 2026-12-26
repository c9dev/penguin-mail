#!/usr/bin/env python3
"""Says when a release may go out as far as the SwiftUI Mac app goes.

    scripts/mac-release-jobs.py wait preview|main|none

The Release workflow runs this beside the SwiftUI app's own jobs, and the
release waits for this. `macos/App/edition` gives the word. A preview holds
nobody back: the release goes out without its zips when its jobs fail, or
when no runner took one within an hour. As the main app, both jobs have to
pass. A tag from before the app says none.

It reads this run's jobs with `gh` from REPO and RUN.
"""

import json
import os
import subprocess
import sys
import time

NAMES = ("SwiftUI app arm64", "SwiftUI app x86_64")
# How long a preview's job may stand in line for a runner.
RUNNER_MINUTES = 60
# Past both that and the 90 minutes a job may run.
LIMIT_MINUTES = 200


def settle(edition, jobs, minutes):
    """What to do `minutes` after the start: `go`, `stop` or None to wait
    on, and the words that say why. `jobs` maps each name to its status and
    conclusion."""
    if edition == "none":
        return "go", "This tag has no SwiftUI app."
    found = {name: jobs.get(name, ("queued", None)) for name in NAMES}
    if all(answer == "success" for _, answer in found.values()):
        return "go", "Both builds of the SwiftUI app passed."
    failed = [n for n, (state, answer) in found.items() if state == "completed" and answer != "success"]
    open_ = [n for n, (state, _) in found.items() if state != "completed"]
    if edition != "preview":
        if failed:
            return "stop", f"The Mac app did not build: {', '.join(failed)}."
        if minutes >= LIMIT_MINUTES:
            return "stop", f"The Mac app is not built after {minutes} minutes: {', '.join(open_)}."
        return None, "waiting"
    running = [n for n in open_ if found[n][0] == "in_progress"]
    if not open_ or (not running and minutes >= RUNNER_MINUTES) or minutes >= LIMIT_MINUTES:
        return "go", f"The release goes out without the preview of: {', '.join(failed + open_)}."
    return None, "waiting"


def read():
    """The SwiftUI app's jobs in this run, or None when GitHub did not
    answer. A job a called workflow runs carries the caller's name in front."""
    path = f"repos/{os.environ['REPO']}/actions/runs/{os.environ['RUN']}/jobs?per_page=100"
    asked = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    if asked.returncode:
        return None
    return {
        job["name"].rsplit(" / ", 1)[-1]: (job["status"], job["conclusion"])
        for job in json.loads(asked.stdout)["jobs"]
    }


def wait(edition):
    start, jobs = time.monotonic(), {}
    while True:
        # A failed call is asked again on the next round.
        jobs = (read() if edition != "none" else None) or jobs
        answer, words = settle(edition, jobs, int((time.monotonic() - start) / 60))
        if answer:
            level = "error" if answer == "stop" else "warning" if "without" in words else "notice"
            print(f"::{level}::{words}")
            return answer == "stop"
        time.sleep(30)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] != "wait" or sys.argv[2] not in ("preview", "main", "none"):
        sys.exit(__doc__)
    sys.exit(wait(sys.argv[2]))
