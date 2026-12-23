"""Regression tests for the conservative CI reuse decision."""
import unittest
from reuse_ci import eligible_run, find_validation, verified_jobs


TREE = "a" * 40


def run(event="pull_request"):
    return {
        "id": 123, "run_attempt": 2, "event": event,
        "path": ".github/workflows/ci.yml", "status": "completed",
        "conclusion": "success", "repository": {"id": 42},
        "head_repository": {"id": 42},
    }


def jobs():
    return [{"name": name, "conclusion": "success"} for name in
            ["test", "frontend", "docker", "CI passed", f"Verified tree {TREE}"]]


class ReuseTests(unittest.TestCase):
    def test_exact_tree(self):
        self.assertTrue(verified_jobs(jobs(), TREE))
        self.assertFalse(verified_jobs(jobs(), "b" * 40))

    def test_failed_or_skipped_jobs(self):
        for conclusion in ("failure", "skipped", "cancelled", None):
            checks = jobs()
            checks[0]["conclusion"] = conclusion
            self.assertFalse(verified_jobs(checks, TREE))

    def test_partial_or_ambiguous_evidence(self):
        self.assertFalse(verified_jobs(jobs()[:-1], TREE))
        self.assertFalse(verified_jobs(jobs() + [jobs()[0]], TREE))

    def test_forks_and_wrong_workflows(self):
        for patch in ({"head_repository": {"id": 43}},
                      {"head_repository": None},
                      {"path": ".github/workflows/publish.yml"},
                      {"conclusion": "failure"}, {"event": "push"}):
            self.assertFalse(eligible_run(run() | patch, "pull_request", 42))

    def test_only_latest_attempt_is_examined(self):
        def get(path):
            if "/workflows/" in path:
                return {"workflow_runs": [run()]}
            self.assertIn("/attempts/2/jobs", path)
            return {"jobs": jobs()}
        self.assertEqual(find_validation(get, 42, TREE, "2026-01-01"), 123)

    def test_queue_and_missing_match(self):
        def get(path):
            if "/workflows/" in path:
                return {"workflow_runs": [run("merge_group")]}
            return {"jobs": jobs()}
        self.assertEqual(find_validation(get, 42, TREE, "2026-01-01"), 123)
        self.assertIsNone(find_validation(get, 42, "b" * 40, "2026-01-01"))


if __name__ == "__main__":
    unittest.main()
