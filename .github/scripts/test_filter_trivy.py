import copy
import unittest

from filter_trivy import filter_report, summary


class FilterTrivyTests(unittest.TestCase):
    def setUp(self):
        self.report = {
            "SchemaVersion": 2,
            "Results": [
                {
                    "Class": "os-pkgs",
                    "Packages": [{"Name": "example"}],
                    "Vulnerabilities": [
                        {"Severity": "CRITICAL", "FixedVersion": ""},
                        {"Severity": "HIGH", "FixedVersion": "1.2.3"},
                        {"Severity": "HIGH", "FixedVersion": None},
                        {"Severity": "HIGH"},
                        {"Severity": "HIGH", "FixedVersion": "   "},
                    ],
                },
                {
                    "Type": "rustbinary",
                    "Vulnerabilities": [
                        {"Severity": "MEDIUM", "FixedVersion": "2.0.0"}
                    ],
                },
                {"Type": "other", "Vulnerabilities": None},
            ],
        }

    def test_keeps_only_fixable_findings_without_changing_original(self):
        original = copy.deepcopy(self.report)
        filtered = filter_report(self.report)
        self.assertEqual(self.report, original)
        self.assertEqual(filtered["SchemaVersion"], 2)
        self.assertEqual(filtered["Results"][0]["Packages"], [{"Name": "example"}])
        self.assertEqual(
            filtered["Results"][0]["Vulnerabilities"],
            [{"Severity": "HIGH", "FixedVersion": "1.2.3"}],
        )
        self.assertEqual(
            filtered["Results"][1]["Vulnerabilities"],
            [{"Severity": "MEDIUM", "FixedVersion": "2.0.0"}],
        )
        self.assertEqual(filtered["Results"][2]["Vulnerabilities"], [])

    def test_no_fix_keeps_target_for_empty_sarif(self):
        report = {"Results": [{"Type": "debian", "Vulnerabilities": [
            {"Severity": "CRITICAL"}
        ]}]}
        self.assertEqual(
            filter_report(report),
            {"Results": [{"Type": "debian", "Vulnerabilities": []}]},
        )

    def test_summary_counts_fixable_and_unfixed(self):
        result = summary(self.report)
        self.assertIn("| CRITICAL | 0 | 1 |", result)
        self.assertIn("| HIGH | 1 | 3 |", result)
        self.assertIn("| MEDIUM | 1 | 0 |", result)
