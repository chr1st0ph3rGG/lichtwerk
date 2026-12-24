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


def verified_runs(get, repository_id, tree, since):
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
                yield run["id"]


def find_validation(get, repository_id, tree, since):
    return next(verified_runs(get, repository_id, tree, since), None)


def find_coverage_sources(get, repository_id, tree, since):
    """Find available LCOV artifacts independently of the required validation."""
    sources = {}
    for run_id in verified_runs(get, repository_id, tree, since):
        try:
            artifacts = get(f"/actions/runs/{int(run_id)}/artifacts?per_page=100")["artifacts"]
        except Exception as error:
            print(f"Coverage artifact lookup failed ({type(error).__name__}); checking other verified runs.")
            continue
        for flag in ("rust", "frontend"):
            matches = [a for a in artifacts if a.get("name") == f"{flag}-lcov"
                       and a.get("expired") is False and a.get("size_in_bytes", 0) > 0]
            if len(matches) == 1:
                sources.setdefault(flag, run_id)
        if len(sources) == 2:
            break
    return sources


def main():
    validated = None
    sources = {}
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
            if validated and os.environ.get("GITHUB_EVENT_NAME") == "push":
                try:
                    sources = find_coverage_sources(get, repository_id, tree, since)
                except Exception as error:
                    print(f"Coverage lookup failed ({type(error).__name__}); retaining verified CI result.")
        except Exception as error:
            print(f"CI validation lookup failed ({type(error).__name__}); running full checks.")

    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"reused={'true' if validated else 'false'}", file=output)
        for flag in ("rust", "frontend"):
            print(f"{flag}_run_id={sources.get(flag, '')}", file=output)

    if validated:
        print(f"Reusing successful CI run {validated} for the identical Git tree.")
    else:
        print("No eligible validation reused; running full checks.")


if __name__ == "__main__":
    main()
