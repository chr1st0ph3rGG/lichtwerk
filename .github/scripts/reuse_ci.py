"""Find a successful standalone CI validation for exactly the checked-out tree.

Only same-repository PR and merge-group runs are eligible. Any uncertainty
(including unavailable API data) falls back to running the full checks.
"""

from datetime import datetime, timedelta, timezone
import json
import os
import re
from urllib.parse import urlencode
from urllib.request import Request, urlopen


def eligible_run(run, event, repository_id):
    return (
        run.get("event") == event
        and run.get("path") == ".github/workflows/ci.yml"
        and run.get("status") == "completed"
        and run.get("conclusion") == "success"
        and (run.get("repository") or {}).get("id") == repository_id
        and (run.get("head_repository") or {}).get("id") == repository_id
    )


def verified_jobs(jobs, tree):
    required = {"test", "frontend", "docker", "CI passed", f"Verified tree {tree}"}
    for name in required:
        matches = [job for job in jobs if job.get("name") == name]
        if len(matches) != 1 or matches[0].get("conclusion") != "success":
            return False
    return True


def find_validation(get, repository_id, tree, since):
    for event in ("pull_request", "merge_group"):
        query = urlencode({
            "event": event, "status": "success", "per_page": 20,
            "created": f">={since}",
        })
        runs = get(f"/actions/workflows/ci.yml/runs?{query}")["workflow_runs"]
        for run in runs:
            if not eligible_run(run, event, repository_id):
                continue
            jobs = get(
                f"/actions/runs/{int(run['id'])}/attempts/"
                f"{int(run['run_attempt'])}/jobs?per_page=100"
            )["jobs"]
            if verified_jobs(jobs, tree):
                return run["id"]
    return None


def main():
    validated = None
    if os.environ.get("REUSE") == "true":
        try:
            tree = os.environ["TREE"]
            if not re.fullmatch(r"[a-f0-9]{40}", tree):
                raise ValueError("Invalid tree SHA")
            repository_id = int(os.environ["GITHUB_REPOSITORY_ID"])
            base = f"{os.environ['GITHUB_API_URL']}/repos/{os.environ['GITHUB_REPOSITORY']}"
            headers = {
                "Authorization": f"Bearer {os.environ['GH_TOKEN']}",
                "Accept": "application/vnd.github+json",
                "X-GitHub-Api-Version": "2022-11-28",
            }

            def get(path):
                with urlopen(Request(base + path, headers=headers), timeout=4) as response:
                    return json.load(response)

            since = (datetime.now(timezone.utc) - timedelta(days=7)).date().isoformat()
            validated = find_validation(get, repository_id, tree, since)
        except Exception as error:
            print(f"CI validation lookup failed ({type(error).__name__}); running full checks.")

    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"reused={'true' if validated else 'false'}", file=output)
        print(f"reused_run_id={validated if validated else ''}", file=output)

    if validated:
        print(f"Reusing successful CI run {validated} for the identical Git tree.")
    else:
        print("No eligible validation reused; running full checks.")


if __name__ == "__main__":
    main()
