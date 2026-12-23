# Frontend quality gates design

Date: 2026-12-23

## Intent

The Rust backend has a safety net: formatting, linting, and a 90 % line-coverage gate enforced in CI. The Svelte frontend has none of it. Vitest reports coverage (currently 76.36 % lines) but never fails on it, there is no ESLint or Prettier configuration, and several interactive components have no tests at all, including `CoverEditor.svelte`, `TagEditor.svelte`, and `AssignThumbnail.svelte` (all at 0 %).

## Goals

- Add ESLint with a flat config for JavaScript, tests, and Svelte components, and Prettier formatting for the same files.
- Add `npm run lint`, `npm run format`, and `npm run format:check` scripts and run lint and format checks in the frontend CI job.
- Enforce at least 90 % line coverage for the frontend through the Vitest configuration, matching the backend line gate.
- Raise line coverage comfortably above 90 % by testing the three uncovered components, `TagOptionList.svelte`, and the remaining weak modules (`tagAppearance.js`, `i18n.js`, `PhotoActions.svelte`, `VideoPreview.svelte`, `TagThumbnail.svelte`, `MediaViewer.svelte`, `TagDirectory.svelte`).

## Non-goals

- No branch, function, or statement coverage thresholds; the backend also gates lines only.
- No changes to application behavior or UI copy.
- No refactoring of large components such as `App.svelte`.
- No changes to the Rust workspace.

## Anti-goals

- A gate that only reports or sits below the current gap, leaving the frontend with a weaker net than the backend.
- Disabling lint rules broadly to make existing code pass instead of fixing real findings.

## Constraints

- The frontend runs on Node.js 22 in CI and installs with `npm ci --prefix web`, so `web/package-lock.json` must be updated with the new dev dependencies.
- Tests use Vitest with jsdom, `@testing-library/svelte`, and `vi.stubGlobal` for browser APIs, following the existing test style.
- Browser APIs unavailable in jsdom (canvas, `createImageBitmap`, `IntersectionObserver`) are stubbed locally in the tests that need them.
- Documentation and diagnostics stay in English. Repository workflow: feature branch plus pull request, never direct pushes to `main`.

## Approaches

1. **Parity: 90 % line gate plus ESLint and Prettier (chosen).** Matches the backend's gate, closes every named gap, and keeps the threshold fixed from the start.
2. **Report-only or lower baseline gate.** Less work now, but the frontend stays weaker than the backend and the threshold needs a later follow-up.
3. **Per-file coverage thresholds.** More precise for hotspots, but adds maintenance per file and does not mirror the backend's single project-level line gate.

## Decisions

- ESLint 10 flat config in `web/eslint.config.js` using `@eslint/js` recommended rules, `eslint-plugin-svelte` flat recommended rules, browser and Node globals, and `eslint-config-prettier` last so formatting is owned by Prettier.
- Prettier 3 with `prettier-plugin-svelte` in `web/.prettierrc.json`: single quotes, semicolons, `printWidth` 120, `trailingComma: "none"` to match the existing style. A `.prettierignore` excludes `dist/`, `coverage/`, and `node_modules/`.
- One initial formatting pass over existing web sources and tests, committed separately from logic changes so the diff stays reviewable; the test suite must still pass afterwards.
- Coverage stays scoped to `src/**/*.{js,svelte}`, excluding the `src/main.js` entry point that only applies the theme and mounts the app. The threshold is `lines: 90` in `web/vitest.config.js`, so `npm run test:coverage` and the CI frontend job fail below it. The coverage report still shows all four metrics.
- New test files: `cover-editor.test.js`, `tag-editor.test.js`, `assign-thumbnail.test.js`, plus `tag-option-list.test.js` for the select options, and `ui-helpers.test.js`/`components.test.js`-style files for the remaining helpers and components. Existing tests gain cases where they already cover a component.
- The three named components are exercised through their public UI: upload, cropped save, reset, API failures, 202 polling, and abort on unmount, with a stubbed canvas and bitmap.
- Documentation updates in the same pull request: `docs/development-harness.md` frontend section and the frontend row of the check table, plus `AGENTS.md` verification rules. README needs no change because user-facing behavior is unchanged.

## Left to the builder

- Exact test cases and assertions for each component, including error and cancellation paths.
- Any narrow ESLint configuration needed for Svelte test globals; fix findings rather than disabling rules where practical.
- A final coverage margin above 90 % after Prettier reflows lines, adding tests for further `App.svelte` or `GalleryGrid.svelte` paths if the margin is too thin.
