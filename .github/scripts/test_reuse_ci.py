"""Regression tests for the conservative CI reuse decision."""
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from reuse_ci import eligible_run, find_coverage_sources, find_validation, main, verified_jobs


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
    def test_reuse_output_includes_source_run_id(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "output"
            env = {
                "GITHUB_OUTPUT": str(output), "REUSE": "true", "TREE": TREE,
                "GITHUB_REPOSITORY_ID": "42", "GITHUB_API_URL": "https://api.github.com",
                "GITHUB_REPOSITORY": "owner/repo", "GH_TOKEN": "test", "GITHUB_EVENT_NAME": "push",
            }
            with (patch.dict(os.environ, env, clear=True),
                  patch("reuse_ci.find_validation", return_value=123),
                  patch("reuse_ci.find_coverage_sources", return_value={"rust": 123, "frontend": 456})):
                main()
            self.assertEqual(output.read_text(), "reused=true\nrust_run_id=123\nfrontend_run_id=456\n")

    def test_no_reuse_output_has_no_source_run_id(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "output"
            with patch.dict(os.environ, {"GITHUB_OUTPUT": str(output), "REUSE": "false"}, clear=True):
                main()
            self.assertEqual(output.read_text(), "reused=false\nrust_run_id=\nfrontend_run_id=\n")

    def test_coverage_falls_back_to_other_verified_runs(self):
        def get(path):
            if "/workflows/" in path:
                return {"workflow_runs": [run() | {"id": 123}, run() | {"id": 456}]}
            if "/jobs?" in path:
                return {"jobs": jobs()}
            if "/123/artifacts?" in path:
                return {"artifacts": [{"name": "rust-lcov", "expired": False, "size_in_bytes": 100},
                                      {"name": "frontend-lcov", "expired": True, "size_in_bytes": 100}]}
            if "/456/artifacts?" in path:
                return {"artifacts": [{"name": "frontend-lcov", "expired": False, "size_in_bytes": 100}]}
            raise AssertionError(path)
        self.assertEqual(find_validation(get, 42, TREE, "2026-01-01"), 123)
        self.assertEqual(find_coverage_sources(get, 42, TREE, "2026-01-01"), {"rust": 123, "frontend": 456})

    def test_missing_coverage_does_not_invalidate_tree(self):
        def get(path):
            if "/workflows/" in path:
                return {"workflow_runs": [run()]}
            if "/jobs?" in path:
                return {"jobs": jobs()}
            return {"artifacts": []}
        self.assertEqual(find_validation(get, 42, TREE, "2026-01-01"), 123)
        self.assertEqual(find_coverage_sources(get, 42, TREE, "2026-01-01"), {})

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
