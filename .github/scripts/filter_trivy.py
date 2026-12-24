"""Keep the full Trivy report and produce a separate fixable-only report."""

import argparse
from collections import Counter
import json
from pathlib import Path


SEVERITIES = ("CRITICAL", "HIGH", "MEDIUM", "LOW", "UNKNOWN")


def has_fix(vulnerability):
    return bool((vulnerability.get("FixedVersion") or "").strip())


def filter_report(report):
    """Preserve targets and package metadata; do not mutate the source report."""
    return {
        **report,
        "Results": [
            {
                **result,
                "Vulnerabilities": [
                    vulnerability
                    for vulnerability in (result.get("Vulnerabilities") or [])
                    if has_fix(vulnerability)
                ],
            }
            for result in report["Results"]
        ],
    }


def summary(report):
    counts = Counter(
        (v.get("Severity", "UNKNOWN"), has_fix(v))
        for result in report["Results"]
        for v in (result.get("Vulnerabilities") or [])
    )
    lines = [
        "",
        "### Vulnerability report",
        "",
        "GitHub code scanning receives fixable HIGH and CRITICAL findings only.",
        "Review unfixed findings and potential mitigations in the full scan artifact.",
        "",
        "| Severity | Fix available | No fix available |",
        "| --- | ---: | ---: |",
    ]
    for severity in SEVERITIES:
        lines.append(
            f"| {severity} | {counts[severity, True]} | {counts[severity, False]} |"
        )
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    report = json.loads(args.source.read_text(encoding="utf-8"))
    args.output.write_text(json.dumps(filter_report(report)), encoding="utf-8")
    print(summary(report))


if __name__ == "__main__":
    main()
