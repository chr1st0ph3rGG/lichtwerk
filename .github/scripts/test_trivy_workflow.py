"""Regression checks for the independent Trivy report paths."""

from pathlib import Path
import re
import unittest


WORKFLOW = Path(__file__).resolve().parents[1] / "workflows" / "trivy.yml"


class TrivyWorkflowTests(unittest.TestCase):
    def setUp(self):
        # The workflow uses a flat list of named scan-job steps.
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.steps = re.split(r"^      - name: ", workflow, flags=re.MULTILINE)[1:]

    def step_containing(self, fragment):
        matches = [step for step in self.steps if fragment in step]
        self.assertEqual(len(matches), 1, fragment)
        return matches[0]

    def test_full_sarif_conversion_is_independent_of_filtering(self):
        raw = self.step_containing("Scan OS and application dependencies")
        full = self.step_containing("--output trivy-full.sarif trivy-results.json")
        filtering = self.step_containing("filter_trivy.py trivy-results.json")
        self.assertLess(self.steps.index(raw), self.steps.index(full))
        self.assertLess(self.steps.index(full), self.steps.index(filtering))
        self.assertIn("id: raw_scan", raw)
        self.assertIn(
            "trivy convert --format sarif --severity HIGH,CRITICAL "
            "--output trivy-full.sarif trivy-results.json",
            full,
        )
        self.assertNotIn("trivy-fixable.json", full)
        self.assertNotIn("if:", full)
        self.assertIn("steps.raw_scan.outcome == 'success'", filtering)

    def test_filtered_upload_requires_successful_filter_and_conversion(self):
        convert = self.step_containing("--output trivy-results.sarif trivy-fixable.json")
        upload = self.step_containing("Upload scan results to GitHub code scanning")
        artifact = self.step_containing("Keep scan reports")
        self.assertIn("steps.filter.outcome == 'success'", convert)
        self.assertIn("steps.fixable_sarif.outcome == 'success'", upload)
        self.assertIn("sarif_file: trivy-results.sarif", upload)
        self.assertIn("always() && hashFiles('trivy-results.json') != ''", artifact)
        self.assertIn("trivy-full.sarif", artifact)
        self.assertIn("trivy-results.json", artifact)
