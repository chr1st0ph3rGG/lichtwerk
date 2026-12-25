# Test Shape and Unit-Testability Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record the test-shape decision (DB-resident catalog logic stays, unit-testability grows) and add database-free unit tests for the existing pure Rust and frontend decision logic.

**Architecture:** Documentation goes into `docs/development-harness.md`; the design record already lives in `docs/superpowers/specs/2026-12-25-test-shape-design.md`. Every implementation task adds regression tests next to the existing pure function (inline `#[cfg(test)] mod tests` in Rust, direct Vitest file under `web/tests/`) with no production code change.

**Tech Stack:** Rust 1.93 (`cargo test --locked --workspace`, no PostgreSQL), Vitest + jsdom (`npm test --prefix web`).

**Spec:** docs/superpowers/specs/2026-12-25-test-shape-design.md

## Global Constraints

- Work on the existing feature branch `test/unit-test-baseline`; never commit or push to `main`.
- Meaningful tests: assert returned values and boundaries, build preconditions, stay deterministic; do not add tautologies or SQL-text assertions.
- No production behavior, schema, migration, or formatting changes; do not reshape production code for line coverage.
- No new dependencies; `--locked` builds stay intact.
- Documentation stays in English; `AGENTS.md` stays unchanged.
- No numeric unit-to-integration ratio gate; the 90 % line gates stay as they are.

## Review Focus

1. `Variant::from_str` receives `"animated"`, an uppercase or padded value — it must be rejected, not mapped to a generatable variant (`crates/gallery/src/media/types.rs`).
2. `valid_cover_jpeg` receives a payload exactly at `COVER_MAX_BYTES` vs one byte over, and wrong or partial JPEG markers (`crates/gallery/src/tag_media.rs`).
3. Plugin library paths such as `../x`, `/abs.jpg`, `album//x`, a trailing slash, or a NUL byte — `components`/`validate_file_path` must reject them as `InvalidInput` before any filesystem access (`crates/gallery/src/scan/plugin/library.rs`).
4. Search text with LIKE metacharacters (`%`, `_`, `\`) or more than 120 characters — `pattern` must escape, trim, and cap by characters, not bytes (`crates/gallery/src/catalog/mod.rs`).
5. `suggestTags` with assigned IDs, case-only existing names, local vs remote pools, and `createSelection` extend ranges or Ctrl+A/Escape on an editable target — the first must exclude assigned tags and suppress the create offer for an existing tag, the second must honor the anchor range and ignore editable key events.

---

### Task 1: Record the test-shape rule in the harness guide

**Files:**
- Modify: `docs/development-harness.md`
- Reference: `docs/superpowers/specs/2026-12-25-test-shape-design.md`

**Interfaces:**
- Consumes: the approved design record.
- Produces: a `## Test shape and unit-testability` section before `## Rust tests and coverage`.

- [ ] **Step 1: Add the section before `## Rust tests and coverage`**

Insert this markdown exactly:

```markdown
## Test shape and unit-testability

The suite is integration-heavy by design. Stored tag counters and their triggers, the `cover_priority` expression, and the set-based catalog queries live in PostgreSQL, so `#[sqlx::test]` integration tests cover them; they stay and need a disposable database. Several frontend tests mount components or the whole application with a mocked `fetch`.

The direction is toward more unit-testability where the logic is pure:

- Decision logic that can be a pure function belongs in Rust or frontend JavaScript with database-free unit tests: an inline `#[cfg(test)] mod tests` next to the Rust module, or a direct Vitest `.test.js` file importing the module. `cargo test --locked --workspace` and `npm test --prefix web` run them without PostgreSQL, a browser, or FFmpeg.
- SQL, triggers, and set-based queries are for database behavior and keep integration tests. Adding decision logic there requires considering the role and recording the reason in the pull request or a design note.
- Do not add a numeric unit-to-integration ratio or replace database integration tests with mocked pools. The line coverage gates stay a floor, not a target.
```

- [ ] **Step 2: Check the document diff and whitespace**

Run: `git diff --check && git diff --stat`
Expected: only `docs/development-harness.md` changed, no whitespace errors.

- [ ] **Step 3: Commit**

```bash
git add docs/development-harness.md
git commit -m "docs: record test shape and unit-testability rule"
```

---

### Task 2: Unit tests for media variant mapping

**Files:**
- Modify: `crates/gallery/src/media/types.rs` (append `#[cfg(test)] mod tests` at end of file)

**Interfaces:**
- Consumes: `MediaKind` (`as_str`), `Variant` (`from_str`, `as_str`, `legacy_extension`, `profile`, `persistent`, `supports`, `video_frame_index`) in `crates/gallery/src/media/types.rs`.
- Produces: three unit tests in `media::types::tests`.

- [ ] **Step 1: Add the tests at the end of `crates/gallery/src/media/types.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::{MediaKind, Variant};
    use std::str::FromStr;

    #[test]
    fn parses_generatable_variants_and_rejects_other_names() {
        for (name, variant) in [
            ("grid", Variant::Grid),
            ("large", Variant::Large),
            ("video-start", Variant::VideoStart),
            ("video-middle", Variant::VideoMiddle),
            ("video-end", Variant::VideoEnd),
        ] {
            assert_eq!(Variant::from_str(name), Ok(variant), "{name}");
            assert_eq!(variant.as_str(), name);
        }
        for name in ["animated", "Grid", "", " grid"] {
            assert_eq!(Variant::from_str(name), Err(()), "{name:?}");
        }
        assert_eq!(MediaKind::Image.as_str(), "image");
        assert_eq!(MediaKind::Video.as_str(), "video");
    }

    #[test]
    fn matches_variant_support_to_media_kind() {
        let for_images = [Variant::Grid, Variant::Large];
        let for_videos = [
            Variant::Grid,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
        ];
        for variant in [
            Variant::Grid,
            Variant::Large,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert_eq!(
                variant.supports(MediaKind::Image),
                for_images.contains(&variant),
                "{variant:?}"
            );
            assert_eq!(
                variant.supports(MediaKind::Video),
                for_videos.contains(&variant),
                "{variant:?}"
            );
        }
    }

    #[test]
    fn maps_profile_extension_persistence_and_video_frame_index() {
        let profile = |variant: Variant| variant.profile();
        assert_eq!(profile(Variant::Large), "large");
        for variant in [
            Variant::Grid,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert_eq!(profile(variant), "grid", "{variant:?}");
        }
        assert_eq!(Variant::Animated.legacy_extension(), "webp");
        for variant in [
            Variant::Grid,
            Variant::Large,
            Variant::VideoStart,
            Variant::VideoMiddle,
            Variant::VideoEnd,
        ] {
            assert_eq!(variant.legacy_extension(), "jpg", "{variant:?}");
        }
        assert!(Variant::Grid.persistent());
        assert!(Variant::VideoStart.persistent());
        for variant in [
            Variant::Large,
            Variant::VideoMiddle,
            Variant::VideoEnd,
            Variant::Animated,
        ] {
            assert!(!variant.persistent(), "{variant:?}");
        }
        assert_eq!(Variant::VideoStart.video_frame_index(), Some(0));
        assert_eq!(Variant::VideoMiddle.video_frame_index(), Some(1));
        assert_eq!(Variant::VideoEnd.video_frame_index(), Some(2));
        for variant in [Variant::Grid, Variant::Large, Variant::Animated] {
            assert_eq!(variant.video_frame_index(), None, "{variant:?}");
        }
    }
}
```

- [ ] **Step 2: Run the targeted tests**

Run: `cargo test --locked --workspace media::types::tests`
Expected: 3 tests passed, 0 failed.

- [ ] **Step 3: Commit**

```bash
git add crates/gallery/src/media/types.rs
git commit -m "test(media): cover variant mapping with unit tests"
```

---

### Task 3: Unit tests for JPEG cover validation

**Files:**
- Modify: `crates/gallery/src/tag_media.rs` (append `#[cfg(test)] mod tests` at end of file)

**Interfaces:**
- Consumes: `tag_media::valid_cover_jpeg` and `tag_media::COVER_MAX_BYTES`.
- Produces: two unit tests in `tag_media::tests`.

- [ ] **Step 1: Add the tests at the end of `crates/gallery/src/tag_media.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::{COVER_MAX_BYTES, valid_cover_jpeg};

    fn jpeg_at_limit() -> Vec<u8> {
        let mut bytes = vec![0u8; COVER_MAX_BYTES];
        bytes[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        let end = bytes.len();
        bytes[end - 2..].copy_from_slice(&[0xff, 0xd9]);
        bytes
    }

    #[test]
    fn accepts_jpegs_up_to_the_cover_size_limit() {
        assert!(valid_cover_jpeg(&[0xff, 0xd8, 0xff, 0xe0, 0x00, 0xff, 0xd9]));
        assert!(valid_cover_jpeg(&jpeg_at_limit()));
    }

    #[test]
    fn rejects_wrong_markers_empty_and_oversized_payloads() {
        assert!(!valid_cover_jpeg(&[]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0xff]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0x00, 0xff, 0xd9]));
        assert!(!valid_cover_jpeg(&[0xff, 0xd8, 0xff, 0x00, 0xd9]));
        let mut oversized = jpeg_at_limit();
        oversized.push(0);
        assert!(!valid_cover_jpeg(&oversized));
    }
}
```

- [ ] **Step 2: Run the targeted test**

Run: `cargo test --locked --workspace tag_media::tests`
Expected: 2 tests passed, 0 failed.

- [ ] **Step 3: Commit**

```bash
git add crates/gallery/src/tag_media.rs
git commit -m "test(tag-media): cover JPEG cover validation boundaries"
```

---

### Task 4: Unit tests for Lua plugin library path validation

**Files:**
- Modify: `crates/gallery/src/scan/plugin/library.rs` (append `#[cfg(test)] mod tests` at end of file)

**Interfaces:**
- Consumes: `scan::plugin::library::{components, validate_file_path}`.
- Produces: three unit tests in `scan::plugin::library::tests`.

- [ ] **Step 1: Add the tests at the end of `crates/gallery/src/scan/plugin/library.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::{components, validate_file_path};
    use std::io::ErrorKind;

    #[test]
    fn splits_relative_library_paths_into_components() {
        assert_eq!(components(".").expect("root"), Vec::<&str>::new());
        assert_eq!(components("").expect("root"), Vec::<&str>::new());
        assert_eq!(
            components("album/cover.jpg").expect("nested file"),
            ["album", "cover.jpg"]
        );
    }

    #[test]
    fn rejects_paths_that_are_not_relative_to_the_library() {
        for path in [
            "/abs.jpg",
            "album/../cover.jpg",
            "album/./cover.jpg",
            "album//cover.jpg",
            "album/",
        ] {
            assert_eq!(
                components(path).expect_err("rejected").kind(),
                ErrorKind::InvalidInput,
                "{path:?}"
            );
            assert_eq!(
                validate_file_path(path).expect_err("rejected").kind(),
                ErrorKind::InvalidInput,
                "{path:?}"
            );
        }
    }

    #[test]
    fn validates_relative_file_paths_and_rejects_empty_or_nul_paths() {
        assert!(validate_file_path("cover.jpg").is_ok());
        assert!(validate_file_path("album/cover.jpg").is_ok());
        for path in ["", ".", "cover\0.jpg"] {
            assert_eq!(
                validate_file_path(path).expect_err("rejected").kind(),
                ErrorKind::InvalidInput,
                "{path:?}"
            );
        }
        assert_eq!(
            validate_file_path("album\0/cover.jpg")
                .expect_err("rejected")
                .kind(),
            ErrorKind::InvalidInput
        );
    }
}
```

- [ ] **Step 2: Run the targeted tests**

Run: `cargo test --locked --workspace scan::plugin::library::tests`
Expected: 3 tests passed, 0 failed.

- [ ] **Step 3: Commit**

```bash
git add crates/gallery/src/scan/plugin/library.rs
git commit -m "test(scan): cover Lua library path validation"
```

---

### Task 5: Unit tests for catalog search-pattern preparation

**Files:**
- Modify: `crates/gallery/src/catalog/mod.rs` (extend the existing `mod tests`)

**Interfaces:**
- Consumes: `catalog::pattern`.
- Produces: one new unit test in the existing `catalog::tests` module.

- [ ] **Step 1: Import `pattern` in the existing test module**

Change the existing import line `use super::Cursor;` inside `mod tests` to:

```rust
    use super::{Cursor, pattern};
```

- [ ] **Step 2: Add the test to the existing `mod tests` module**

```rust
    #[test]
    fn prepares_search_patterns_for_like_queries() {
        assert_eq!(pattern("  sun  "), "%sun%");
        assert_eq!(pattern("50%_off\\"), "%50\\%\\_off\\\\%");
        let long = "é".repeat(121);
        assert_eq!(pattern(&long), format!("%{}%", "é".repeat(120)));
    }
```

- [ ] **Step 3: Run the targeted tests**

Run: `cargo test --locked --workspace catalog::tests`
Expected: all tests in `catalog::tests` passed (2 existing cursor tests plus the new pattern test).

- [ ] **Step 4: Commit**

```bash
git add crates/gallery/src/catalog/mod.rs
git commit -m "test(catalog): cover search pattern escaping and length cap"
```

---

### Task 6: Unit tests for preview format and settings validation

**Files:**
- Modify: `crates/gallery/src/media/profiles.rs` (extend the existing `mod tests`)

**Interfaces:**
- Consumes: `Format` (`FromStr`, `extension`), `Options`, `Settings` (`valid`), `FieldOverrides`, `EnvOverrides` (`apply`, `view`), `DEFAULT_SETTINGS` in `crates/gallery/src/media/profiles.rs`.
- Produces: two new unit tests in the existing `media::profiles::tests` module.

- [ ] **Step 1: Extend the existing test imports**

Change the existing `use super::{DEFAULT_SETTINGS, Format, Options, progress};` line inside `mod tests` to:

```rust
    use super::{
        DEFAULT_SETTINGS, EnvOverrides, FieldOverrides, Format, Options, Settings, progress,
    };
    use std::str::FromStr;
```

- [ ] **Step 2: Add the tests to the existing `mod tests` module**

```rust
    #[test]
    fn parses_format_aliases_case_insensitively_and_maps_extensions() {
        for (text, format) in [
            ("jpg", Format::Jpeg),
            (" JPEG ", Format::Jpeg),
            ("WebP", Format::Webp),
            ("avif", Format::Avif),
        ] {
            assert_eq!(Format::from_str(text), Ok(format), "{text:?}");
        }
        for text in ["png", "", "jpeg2000"] {
            assert_eq!(Format::from_str(text), Err(()), "{text:?}");
        }
        assert_eq!(Format::Jpeg.extension(), "jpg");
        assert_eq!(Format::Webp.extension(), "webp");
        assert_eq!(Format::Avif.extension(), "avif");
    }

    #[test]
    fn validates_settings_and_applies_partial_environment_overrides() {
        let settings = Settings {
            grid: Options {
                format: Format::Webp,
                quality: 85,
            },
            large: Options {
                format: Format::Webp,
                quality: 92,
            },
        };
        assert!(settings.valid());
        let jpeg_large = Settings {
            large: Options {
                format: Format::Jpeg,
                quality: 92,
            },
            ..settings
        };
        assert!(!jpeg_large.valid());
        for quality in [0, 101] {
            let invalid_grid = Settings {
                grid: Options {
                    format: Format::Webp,
                    quality,
                },
                ..settings
            };
            assert!(!invalid_grid.valid(), "{quality}");
        }

        let overrides = EnvOverrides {
            grid: FieldOverrides {
                format: Some(Format::Avif),
                quality: None,
            },
            large: FieldOverrides {
                format: None,
                quality: Some(100),
            },
        };
        assert_eq!(
            overrides.apply(&settings),
            Settings {
                grid: Options {
                    format: Format::Avif,
                    quality: 85,
                },
                large: Options {
                    format: Format::Webp,
                    quality: 100,
                },
            }
        );
        let view = overrides.view();
        assert!(view.grid.format && !view.grid.quality);
        assert!(!view.large.format && view.large.quality);
    }
```

- [ ] **Step 3: Run the targeted tests**

Run: `cargo test --locked --workspace media::profiles::tests`
Expected: all tests in `media::profiles::tests` passed (3 existing plus the 2 new ones).

- [ ] **Step 4: Commit**

```bash
git add crates/gallery/src/media/profiles.rs
git commit -m "test(media): cover preview format and settings validation"
```

---

### Task 7: Frontend unit tests for tag input helpers

**Files:**
- Create: `web/tests/tag-input.test.js`
- Test target: `web/src/tagInput.js` (`splitTagInput`, `validNamespace`, `validTagInput`, `suggestTags`)

**Interfaces:**
- Consumes: the exports of `web/src/tagInput.js`.
- Produces: direct Vitest tests without mounting a component.

- [ ] **Step 1: Create `web/tests/tag-input.test.js`**

```js
import { expect, test } from 'vitest';
import { splitTagInput, suggestTags, validNamespace, validTagInput } from '../src/tagInput.js';

test('splits namespaced and plain tag input', () => {
  expect(splitTagInput('  person::  Ada  ')).toEqual({ namespaced: true, namespace: 'person', name: 'Ada' });
  expect(splitTagInput('  Outdoor ')).toEqual({ namespaced: false, namespace: '', name: 'Outdoor' });
});

test('validates namespace and tag input boundaries', () => {
  expect(validNamespace('person_2')).toBe(true);
  expect(validNamespace('a'.repeat(32))).toBe(true);
  expect(validNamespace('')).toBe(false);
  expect(validNamespace('a'.repeat(33))).toBe(false);
  expect(validNamespace('two words')).toBe(false);
  expect(validTagInput('person::Ada')).toBe(true);
  expect(validTagInput('Ada')).toBe(true);
  expect(validTagInput('a'.repeat(120))).toBe(true);
  expect(validTagInput('a'.repeat(121))).toBe(false);
  expect(validTagInput('person::a::b')).toBe(false);
  expect(validTagInput('two words::Ada')).toBe(false);
  expect(validTagInput('Ada\u0007')).toBe(false);
});

test('suggests matching tags, namespaces, remote pools, and create candidates', () => {
  const outdoor = { id: 3, namespace: '', name: 'Outdoor' };
  const sunset = { id: 4, namespace: '', name: 'Sunset' };
  const travel = { id: 2, namespace: 'theme', name: 'Travel' };
  const trail = { id: 5, namespace: 'theme', name: 'Trail' };
  const remote = { id: 9, namespace: '', name: 'Outlander' };
  const namespaces = ['person', 'theme', 'site'];

  expect(suggestTags('per', [], namespaces, new Set(), null)).toEqual({
    namespaces: ['person'],
    tags: [],
    create: 'per'
  });
  expect(suggestTags('out', [outdoor, sunset], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [outdoor],
    create: 'out'
  });
  expect(suggestTags('Outdoor', [outdoor], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [outdoor],
    create: null
  });
  expect(suggestTags('Outdoor', [outdoor], namespaces, new Set([3]), null)).toEqual({
    namespaces: [],
    tags: [],
    create: null
  });
  expect(suggestTags('out', [], namespaces, new Set(), [outdoor, remote])).toEqual({
    namespaces: [],
    tags: [outdoor, remote],
    create: 'out'
  });
  expect(suggestTags('theme::tr', [travel, trail], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [trail, travel],
    create: 'theme::tr'
  });
  expect(suggestTags('THEME::Travel', [travel], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [travel],
    create: null
  });
  expect(suggestTags('theme::x', [travel], namespaces, new Set([2]), null)).toEqual({
    namespaces: [],
    tags: [],
    create: 'theme::x'
  });
});

test('caps local suggestions while leaving remote pools uncapped', () => {
  const general = Array.from({ length: 25 }, (_, index) => ({ id: 100 + index, namespace: '', name: `Tag ${index}` }));
  const themed = Array.from({ length: 60 }, (_, index) => ({ id: 200 + index, namespace: 'theme', name: `Item ${index}` }));

  expect(suggestTags('tag', general, [], new Set(), null).tags).toHaveLength(20);
  expect(suggestTags('tag', [], [], new Set(), general).tags).toHaveLength(25);
  expect(suggestTags('theme::', themed, [], new Set(), null).tags).toHaveLength(50);
  expect(suggestTags('theme::', [], [], new Set(), themed).tags).toHaveLength(60);
});
```

- [ ] **Step 2: Run the targeted tests**

Run: `npm test --prefix web -- tests/tag-input.test.js`
Expected: 4 tests passed.

- [ ] **Step 3: Commit**

```bash
git add web/tests/tag-input.test.js
git commit -m "test(web): cover tag input helpers directly"
```

---

### Task 8: Frontend unit tests for gallery selection state

**Files:**
- Create: `web/tests/selection.test.js`
- Test target: `web/src/selection.svelte.js` (`createSelection`)

**Interfaces:**
- Consumes: `createSelection()` returning `active`, `ids`, `start`, `clear`, `stop`, `select`, `selectLoaded`, `handleKey`.
- Produces: direct Vitest tests without mounting a component.

- [ ] **Step 1: Create `web/tests/selection.test.js`**

```js
import { expect, test, vi } from 'vitest';
import { createSelection } from '../src/selection.svelte.js';

const items = [{ id: 1 }, { id: 2 }, { id: 3 }];

test('toggles items and records the anchor for extend selection', () => {
  const selection = createSelection();
  expect(selection.active).toBe(false);
  expect([...selection.ids]).toEqual([]);

  selection.start();
  expect(selection.active).toBe(true);
  selection.select(items, items[1], false);
  selection.select(items, items[2], false);
  expect([...selection.ids]).toEqual([2, 3]);
  selection.select(items, items[1], false);
  expect([...selection.ids]).toEqual([3]);

  selection.clear();
  selection.select(items, items[0], false);
  selection.select(items, items[2], true);
  expect([...selection.ids]).toEqual([1, 2, 3]);
});

test('selects loaded items and clears the whole selection on stop', () => {
  const selection = createSelection();
  selection.start();
  selection.selectLoaded(items);
  expect(selection.ids.has(1) && selection.ids.has(2) && selection.ids.has(3)).toBe(true);
  selection.stop();
  expect(selection.active).toBe(false);
  expect(selection.ids.size).toBe(0);
});

test('handles keyboard shortcuts only while active and outside editable fields', () => {
  const selection = createSelection();
  const event = { key: 'a', ctrlKey: true, metaKey: false, target: { closest: () => null }, preventDefault: vi.fn() };
  selection.handleKey(event, items);
  expect(selection.ids.size).toBe(0);
  expect(event.preventDefault).not.toHaveBeenCalled();

  selection.start();
  selection.handleKey(event, items);
  expect([...selection.ids]).toEqual([1, 2, 3]);
  expect(event.preventDefault).toHaveBeenCalled();

  const editable = {
    key: 'a',
    ctrlKey: true,
    metaKey: false,
    target: { closest: () => ({}) },
    preventDefault: vi.fn()
  };
  selection.clear();
  selection.handleKey(editable, items);
  expect(selection.ids.size).toBe(0);
  expect(editable.preventDefault).not.toHaveBeenCalled();

  selection.select(items, items[0], false);
  selection.handleKey({ key: 'Escape', target: { closest: () => null } }, items);
  expect(selection.active).toBe(false);
  expect(selection.ids.size).toBe(0);
});
```

- [ ] **Step 2: Run the targeted tests**

Run: `npm test --prefix web -- tests/selection.test.js`
Expected: 3 tests passed.

- [ ] **Step 3: Commit**

```bash
git add web/tests/selection.test.js
git commit -m "test(web): cover selection state directly"
```

---

### Task 9: Frontend unit tests for theme storage

**Files:**
- Create: `web/tests/theme.test.js`
- Test target: `web/src/theme.js` (`storedTheme`, `applyTheme`, `saveTheme`)

**Interfaces:**
- Consumes: the exports of `web/src/theme.js`; uses jsdom `localStorage` and `document`.
- Produces: direct Vitest tests without mounting `SettingsModal`.

- [ ] **Step 1: Create `web/tests/theme.test.js`**

```js
import { afterEach, expect, test, vi } from 'vitest';
import { applyTheme, saveTheme, storedTheme } from '../src/theme.js';

afterEach(() => {
  localStorage.clear();
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('data-accent');
  document.querySelectorAll('meta[name="theme-color"]').forEach((node) => node.remove());
});

function addThemeMeta() {
  const meta = document.createElement('meta');
  meta.name = 'theme-color';
  document.head.append(meta);
  return meta;
}

test('reads valid stored values and falls back to light and green', () => {
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  localStorage.setItem('lichtwerk.mode', 'sepia');
  localStorage.setItem('lichtwerk.accent', 'purple');
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  localStorage.setItem('lichtwerk.mode', 'dark');
  localStorage.setItem('lichtwerk.accent', 'blue');
  expect(storedTheme()).toEqual({ mode: 'dark', accent: 'blue' });
});

test('applies partial theme updates to the document and meta theme-color', () => {
  const meta = addThemeMeta();
  expect(applyTheme({ mode: 'dark' })).toEqual({ mode: 'dark', accent: 'green' });
  expect(document.documentElement.dataset.theme).toBe('dark');
  expect(document.documentElement.dataset.accent).toBe('green');
  expect(meta.getAttribute('content')).toBe('#171717');

  localStorage.setItem('lichtwerk.mode', 'dark');
  expect(applyTheme({ accent: 'orange' })).toEqual({ mode: 'dark', accent: 'orange' });
  expect(document.documentElement.dataset.accent).toBe('orange');
  expect(meta.getAttribute('content')).toBe('#171717');
});

test('saves the chosen theme and keeps working without a meta tag', () => {
  expect(saveTheme({ mode: 'dark', accent: 'red' })).toEqual({ mode: 'dark', accent: 'red' });
  expect(localStorage.getItem('lichtwerk.mode')).toBe('dark');
  expect(localStorage.getItem('lichtwerk.accent')).toBe('red');
  expect(applyTheme({ mode: 'light' })).toEqual({ mode: 'light', accent: 'red' });
  expect(document.documentElement.dataset.theme).toBe('light');
});

test('keeps working when storage is unavailable', () => {
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new Error('storage unavailable');
  });
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('storage unavailable');
  });
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  expect(saveTheme({ accent: 'blue' })).toEqual({ mode: 'light', accent: 'blue' });
  expect(document.documentElement.dataset.accent).toBe('blue');
});
```

- [ ] **Step 2: Run the targeted tests**

Run: `npm test --prefix web -- tests/theme.test.js`
Expected: 4 tests passed.

- [ ] **Step 3: Commit**

```bash
git add web/tests/theme.test.js
git commit -m "test(web): cover theme storage directly"
```

---

### Task 10: Run the full verification suite

**Files:**
- No file changes; verification only.

**Interfaces:**
- Consumes: all previous tasks.
- Produces: recorded check results for the pull request.

- [ ] **Step 1: Run Rust checks**

Run: `cargo fmt --all -- --check && cargo check --locked --workspace --all-targets && cargo clippy --locked --workspace --all-targets -- -D warnings && cargo test --locked --workspace`
Expected: all commands succeed; unit test count increased by 12 tests over the baseline 47 (59 passed).

- [ ] **Step 2: Run frontend checks**

Run: `npm run lint --prefix web && npm run format:check --prefix web && npm run check --prefix web && npm run test:coverage --prefix web && npm run build --prefix web`
Expected: all commands succeed; the 90 % line coverage threshold passes.

- [ ] **Step 3: Review the branch**

Run: `git log --oneline main..HEAD && git diff --stat main..HEAD`
Expected: the design doc commit, one commit per test task, only test/doc files changed, no production code changes.
