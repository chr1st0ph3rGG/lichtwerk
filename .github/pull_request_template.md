## Summary

<!-- Describe the change and its outcome. Use "Closes #<issue number>" when this PR completes an issue. -->

## Issue completion

<!-- Complete each item before final review. See docs/development-harness.md. -->

- [ ] Documentation reviewed and updated where affected.
  <!-- List updated guidance or explain why the existing documentation still applies. -->
- [ ] Well-known problems use the established solution; any deviation records its reason and rejected standard alternative in a design note or module documentation.
  <!-- Link the design note under docs/superpowers/specs/ or explain why the standard approach applies. -->
- [ ] Development harness reviewed and updated where affected.
  <!-- List updated checks, fixtures, CI steps, or harness instructions. If no updates are needed, explain why the existing checks still apply. -->
- [ ] Results of the applicable checks recorded below.
  <!-- List the commands that ran and their outcomes. Do not mention checks that could not run locally. -->
- [ ] Tests assert observable behavior; no production code or formatting was reshaped only to raise a coverage metric, and coverage claims name the target files and method.
  <!-- See docs/development-harness.md #meaningful-tests when tests or coverage change. -->
- [ ] Errors crossing module boundaries are typed variants; the HTTP layer matches no error message string or database constraint name.
  <!-- See docs/development-harness.md #typed-errors-across-layers when error types or their mapping change. -->

## Verification

<!-- List commands that ran and their outcomes. Omit unavailable checks and local environment limitations. -->
