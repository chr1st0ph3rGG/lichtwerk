# Frontend Quality Gates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the Svelte frontend the same quality net as the Rust backend: ESLint, Prettier, a 90 % line-coverage gate in CI, and tests that lift the three untested components off 0 %.

**Architecture:** Add flat ESLint and Prettier configuration plus npm scripts to `web/`, wire them into the existing `frontend` CI job, add Vitest component tests with stubbed browser APIs, and enforce `lines: 90` in the Vitest coverage config while excluding the `src/main.js` entry point.

**Tech Stack:** Node.js 22, npm, ESLint 10 (flat config, `eslint-plugin-svelte`, `eslint-config-prettier`), Prettier 3 (`prettier-plugin-svelte`), Vitest 5 + V8 coverage, `@testing-library/svelte`, jsdom.

**Spec:** `docs/superpowers/specs/2026-12-23-frontend-quality-gates-design.md`

## Global Constraints

- CI runs Node.js 22 and installs with `npm ci --prefix web`; commit the updated `web/package-lock.json`.
- Frontend tests use Vitest + jsdom and `vi.stubGlobal`; browser APIs missing in jsdom are stubbed in the individual tests.
- Coverage gate is `lines: 90` exactly like the backend's 90 % Rust line gate; do not add branch/function/statement thresholds.
- Keep `web/src/locales/en.js` copy unchanged; documentation stays in English.
- Never commit or push to `main`; work on `feat/frontend-quality-gates` and open a pull request.
- Report actual command results; do not skip checks.

## Review Focus

- Asset cover editor whose preview keeps answering 202 or a non-200 error: the editor must end with the unavailable error, clear its busy state, and stop polling when unmounted.
- Cover save when `canvas.toBlob` yields null or the API rejects without JSON: visible error, busy reset, editor still usable.
- `TagThumbnail` with non-image responses, fetch failures, or unmount during polling: placeholder stays, timer cleared, object URL revoked.
- `TagDirectory` search typing, load-more cursor, create errors, and pending cancel: aborted stale requests, appended pages, re-enabled controls after failure.
- `VideoPreview` touch pointer, missing/invalid duration header, and unsupported video fallback: no hover request on touch, duration ignored, fallback text shown.

---

### Task 1: ESLint and Prettier tooling with CI checks

**Files:**
- Modify: `web/package.json`, `web/package-lock.json`
- Create: `web/.prettierrc.json`, `web/.prettierignore`, `web/eslint.config.js`
- Modify: `.github/workflows/ci.yml`

**Interfaces:**
- Produces npm scripts `lint` (`eslint .`), `format` (`prettier --write .`), `format:check` (`prettier --check .`) in `web/package.json`.

- [ ] **Step 1: Install dev dependencies and add scripts**

Run:
```bash
npm install --prefix web --save-dev eslint @eslint/js eslint-plugin-svelte globals prettier prettier-plugin-svelte eslint-config-prettier
```
Add to `web/package.json` scripts: `"lint": "eslint ."`, `"format": "prettier --write ."`, `"format:check": "prettier --check ."`.

- [ ] **Step 2: Create Prettier config and ignore file**

`web/.prettierrc.json`:
```json
{
  "singleQuote": true,
  "semi": true,
  "printWidth": 120,
  "trailingComma": "none",
  "plugins": ["prettier-plugin-svelte"]
}
```
`web/.prettierignore`: `dist/`, `coverage/`, `node_modules/`, `package-lock.json`.

- [ ] **Step 3: Format existing files and verify behavior is unchanged**

Run:
```bash
npm run format --prefix web
npm test --prefix web
npm run build --prefix web
```
Expected: all 9 test files pass and the Vite build succeeds after formatting.

- [ ] **Step 4: Create ESLint flat config**

`web/eslint.config.js` uses `@eslint/js` recommended, `eslint-plugin-svelte` flat recommended, `eslint-config-prettier` and the Svelte prettier config (last), browser globals for sources, Node globals for `tests/**` and `*.config.js`, and ignores `dist/`, `coverage/`, `node_modules/`. Verify the plugin's exported config names (`svelte.configs['flat/recommended']`, `svelte.configs['flat/prettier']`); adjust only if the installed plugin differs.

Run `npm run lint --prefix web`. Fix findings in code rather than disabling rules; only narrow, justified rule settings (for example Svelte rune handling in tests) if the plugin requires them.

- [ ] **Step 5: Wire CI**

In `.github/workflows/ci.yml` frontend job, after `npm ci --prefix web`, add:
```yaml
      - run: npm run lint --prefix web
      - run: npm run format:check --prefix web
```
before `npm run check --prefix web`.

- [ ] **Step 6: Verify and commit**

Run:
```bash
npm run lint --prefix web && npm run format:check --prefix web && npm run check --prefix web && npm test --prefix web
```
Expected: all commands exit 0.
```bash
git add web/package.json web/package-lock.json web/eslint.config.js web/.prettierrc.json web/.prettierignore web/src web/tests web/index.html .github/workflows/ci.yml
git commit -m "chore: add ESLint and Prettier checks to the frontend"
```

### Task 2: Cover CoverEditor, TagEditor, AssignThumbnail, and TagOptionList

**Files:**
- Create: `web/tests/cover-editor.test.js`, `web/tests/tag-editor.test.js`, `web/tests/assign-thumbnail.test.js`, `web/tests/tag-option-list.test.js`

**Interfaces:**
- Consumes the props of `CoverEditor` (`asset`, `tagId`, `onsaved`, `onreset`, `children`), `TagEditor` (`tag`, `onupdate`, `revision`), `AssignThumbnail` (`asset`, `onclose`, `onsaved`), and `TagOptionList` (`tags`, `showSource`).

- [ ] **Step 1: Write `cover-editor.test.js`**

Stub `HTMLCanvasElement.prototype.getContext` with `{ fillStyle: '', fillRect: vi.fn(), drawImage: vi.fn() }`, `HTMLCanvasElement.prototype.toBlob` to emit a `Blob`, and `createImageBitmap` to resolve `{ width: 200, height: 100, close }`. Tests:
- Upload via `getByLabelText('Upload an image')` and save: POST `/api/tags/5/cover?`, headers `Content-Type: image/jpeg` + `X-Gallery-Request: 1`, body Blob, `onsaved(5)`.
- Crop save with checked `Crop image`, `Zoom=2`, horizontal 25, vertical 75: URL `crop` query equals `[187,375,250,500]` and `drawImage` receives source rect `(37.5, 37.5, 50, 50)`.
- API error `{ error: 'Too large' }` with status 400 shows alert and re-enables Save.
- Asset render `{ id: 8, version: 2 }`: preview URL `/api/preview/8/2/large`; a 202 followed by 200 shows the canvas after advancing 1400 ms and save adds `media_id=8`. A 404 shows `The photo is currently unavailable.`
- `onreset` callback runs on `Use automatic thumbnail` and clears the preview; rejection shows alert.
- Unmount aborts a pending request and closes the bitmap.

- [ ] **Step 2: Run and verify the new tests pass**

Run: `npm test --prefix web -- tests/cover-editor.test.js`
Expected: PASS.

- [ ] **Step 3: Write `tag-editor.test.js`**

Mock `fetch` for `GET /api/tags/3` returning `{ id: 3, name: 'Travel', namespace: 'theme', description: 'Old', manual_order: false }`. Tests:
- Description loads into a disabled-then-enabled textarea; editing and submitting posts `{ description: 'New' }` to `/api/tags/3` with method POST and `X-Gallery-Request: 1`, then calls `onupdate`.
- Failed description load shows the error alert and keeps the textarea disabled.
- A cover save (upload + Save thumbnail) posts `/api/tags/3/cover`, then reloads `/api/tags/3` and calls `onupdate`.
- `Use automatic thumbnail` posts `/api/tags/3/cover/reset` with `{}`, reloads the tag, and calls `onupdate`.

- [ ] **Step 4: Write `assign-thumbnail.test.js`**

Mock `GET /api/asset/8/label` returning `{ inferred_person: p, people: [p, ada], tags: [travel] }`. Tests:
- Dialog opens, shows deduplicated options including `theme::Travel`, selecting Travel and uploading a cover POSTs `/api/tags/12/cover?media_id=8`, calls `onsaved(12)`, and closes the dialog (`onclose`).
- Empty tag list shows `Assign a tag to this photo first.`
- Pending label request shows `Loading…`; a 500 shows the alert.

- [ ] **Step 5: Write `tag-option-list.test.js`**

Tests:
- Tag list `[theme::Travel, album::Trip, Outdoor, person::Ada]` renders optgroups `Album` and `Person` with plain options, and leaves `theme::Travel` and `Outdoor` as top-level options.
- `showSource` appends ` · /path` only when a tag has `source_path`; without `showSource` it stays hidden.

- [ ] **Step 6: Run tests, inspect coverage, commit**

Run: `npm test --prefix web -- tests/cover-editor.test.js tests/tag-editor.test.js tests/assign-thumbnail.test.js tests/tag-option-list.test.js`
Then run `npm run test:coverage --prefix web` and confirm the four files are no longer at 0 %.
```bash
git add web/tests/cover-editor.test.js web/tests/tag-editor.test.js web/tests/assign-thumbnail.test.js web/tests/tag-option-list.test.js
git commit -m "test: cover cover editor, tag editor, assign thumbnail, and tag options"
```

### Task 3: Cover remaining weak modules

**Files:**
- Create: `web/tests/ui-helpers.test.js`, `web/tests/media-viewer.test.js`, `web/tests/video-preview.test.js`, `web/tests/tag-thumbnail.test.js`, `web/tests/tag-directory.test.js`

- [ ] **Step 1: Write `ui-helpers.test.js`**

Cover `tagAppearance.js` and `i18n.js`:
- `tagNamespaceStyle` matches case-insensitively (`ReleaseDate` → blue), returns null for unknown/empty namespaces; `tagTone` and `tagNamespaceLabel` return expected tone/label and fall back to the namespace when a text key is missing.
- `tagOptionGroups` puts general tags in the first unlabeled group and groups styled namespaces in encounter order.
- `format('Hello {name}', { name: 'Ada' }) === 'Hello Ada'`; `countLabel({ one: '{count} item', other: '{count} items' }, 1) === '1 item'` and 2 → `'2 items'`, missing plural key falls back to `other`; `mediaTitle('photo.jpg') === 'photo'`, `mediaTitle('.hidden') === '.hidden'`, `mediaTitle('noext') === 'noext'`; `formatDuration(65) === '1:05'`, `formatDuration(3661) === '1:01:01'`.

- [ ] **Step 2: Write `media-viewer.test.js` and `photo-actions` coverage**

Stub fetch for `/api/asset/8/label` and `/api/asset/9/label` returning empty labels. Tests:
- Image item shows heading and download link; next/previous buttons call `onstep(±1)`; ArrowLeft/ArrowRight on the dialog do the same, modified keys and events from inputs are ignored; choosing `Set as tag thumbnail` calls `onthumbnail(item)`.
- Photo actions menu toggles aria-expanded, closes on focus leaving the wrapper, and returns focus to the trigger after choosing.
- Pointer down/up outside the dialog rect closes it (`onclose`); pointer up inside does not.
- Video item `clip.mp4` renders `<video>` with poster `/api/preview/9/1/grid` and src `/api/original/9`; firing `error` falls back to the preview and `This video cannot be played in your browser.`; `clip.avi` shows the fallback directly; missing previous/next hides the buttons.

- [ ] **Step 3: Write `video-preview.test.js`**

Capture every `IntersectionObserver` callback in an array and trigger all as intersecting; stub `fetch` to return 200 blob with `X-Video-Duration` header; trigger all observers and fire `load` on each rendered `<img>` to signal readiness. Tests:
- Before hover only `video-start` (with `?duration=1`) is requested; mouse pointer enter requests `video-middle` and `video-end`; `onduration` receives the parsed header (75); invalid headers (`abc`, `0`) do not call it.
- Touch pointer enter is ignored. With fake timers, once all three frames are ready the visible frame cycles 0→1→2→0 every 2000 ms; pointer leave resets to frame 0.

- [ ] **Step 4: Write `tag-thumbnail.test.js`**

Stub `IntersectionObserver`/`URL.createObjectURL` as in `preview.test.js`. Tests:
- No request before intersection; after intersection a 202 response followed by a 200 `image/jpeg` shows `<img src="blob:cover">` with URL `/api/tags/5/cover?revision=2`; unmount revokes the object URL and aborts the request.
- Non-image 200 keeps initials (`<strong>AB</strong>`), fetch rejection keeps the icon fallback, and `id=0` makes no request.

- [ ] **Step 5: Write `tag-directory.test.js`**

Mock `GET /api/tags?...` responses based on query params. Tests:
- Initial load renders person counts, album media count, theme namespace label, description, and source path title; clicking an entry calls `onopen`; scope tab click sends `scope=album`; sort change sends `sort`; `Load more` sends `cursor=...` and appends the next page.
- Search input debounces 220 ms (fake timers) and sends `q`; empty state distinguishes `No matching entries.`, `No people`, and `No tags`; load error shows alert.
- `Create tag` opens the form with the name input focused; whitespace-only name disables submit; submitting calls `oncreate` with the trimmed name and disables buttons while pending; rejection shows the alert and re-enables; Cancel closes the form.

- [ ] **Step 6: Run all new tests, check coverage, commit**

Run: `npm test --prefix web` and `npm run test:coverage --prefix web`.
Expected: all tests pass and overall line coverage is comfortably above 90 % (target ≥ 91 %). If it is below 91 %, add tests for the remaining uncovered paths named in the report before moving on.
```bash
git add web/tests/ui-helpers.test.js web/tests/media-viewer.test.js web/tests/video-preview.test.js web/tests/tag-thumbnail.test.js web/tests/tag-directory.test.js
git commit -m "test: raise frontend coverage above the 90 percent line gate"
```

### Task 4: Enforce the coverage gate, update documentation, verify, and open the PR

**Files:**
- Modify: `web/vitest.config.js`
- Modify: `docs/development-harness.md`, `AGENTS.md`

- [ ] **Step 1: Enable the coverage gate**

In `web/vitest.config.js` coverage config add `exclude: ['src/main.js']` and `thresholds: { lines: 90 }`.

- [ ] **Step 2: Update documentation**

- `docs/development-harness.md`: frontend check row adds `npm run lint --prefix web` and `npm run format:check --prefix web`; "Frontend tests and coverage" section documents the scripts, excludes `web/src/main.js`, and states CI requires at least 90 % frontend line coverage.
- `AGENTS.md` Verification section: add the frontend commands (`npm run lint --prefix web`, `npm run format:check --prefix web`, `npm run check --prefix web`, `npm run test:coverage --prefix web`, `npm run build --prefix web`) and the 90 % line requirement.

- [ ] **Step 3: Full verification**

Run:
```bash
npm ci --prefix web
npm run lint --prefix web
npm run format:check --prefix web
npm run check --prefix web
npm run test:coverage --prefix web
npm run build --prefix web
```
Expected: every command exits 0; coverage summary lines ≥ 90 %. Record actual numbers for the PR.

- [ ] **Step 4: Commit, push, and open the PR**

```bash
git add web/vitest.config.js docs/development-harness.md AGENTS.md
git commit -m "ci: enforce 90 percent frontend line coverage and document frontend checks"
git push -u origin feat/frontend-quality-gates
gh pr create --fill
```
Update the PR body with the summary, documentation and harness review answers from `.github/pull_request_template.md`, and the real verification results (including any local environment blockers such as no Chromium/Docker; note that CI runs those checks).
