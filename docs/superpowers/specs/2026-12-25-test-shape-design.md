# Test shape and unit-testability design

Date: 2026-12-25

## Intent

The test suite is integration-heavy: 150 `#[sqlx::test]` integration tests against 47 database-free Rust unit tests, and 24 of 28 Vitest files mount a component or the whole app with mocked `fetch`. The stored catalog counters and their triggers (`0002_catalog_counters.sql`, added in #77) were introduced without the project owner's approval. The project owner accepts them as sound, but wants the direction toward more unit-testability recorded and acted on.

## Goals

- Record the decision: the database-resident catalog behavior (stored counters and triggers, `cover_priority`, set-based paged queries) stays and is covered by integration tests.
- State the rule for new work: decision logic that can be pure lives in pure Rust or frontend JavaScript functions with unit tests; set-based SQL, triggers, and transactional behavior keep integration tests.
- Grow the unit base with the pure logic that today only has indirect integration coverage:
  - Rust: `media/types.rs` variant mapping, `tag_media::valid_cover_jpeg`, `scan/plugin/library.rs` path validation, `catalog::pattern`, `media/profiles.rs` format and option validation.
  - Frontend: direct Vitest tests for `tagInput.js`, `selection.svelte.js`, and `theme.js`.

## Non-goals

- Moving the counters or `cover_priority` out of PostgreSQL; no schema or migration change.
- Changing production behavior.
- Reshaping production code or formatting for line coverage.

## Anti-goals

- A numeric quota or ratio between unit and integration tests.
- Replacing integration tests with mocked database calls.

## Constraints

- Feature branch plus pull request; the meaningful-test rules and the 90 % line gates apply.
- Documentation stays in English; the protected `AGENTS.md` stays unchanged, so the record lives in `docs/development-harness.md` and this design document.
- Existing module layout and tests stay in place; new unit tests sit next to the module under test as inline `mod tests` (Rust) or a direct `.test.js` file (frontend).

## Approaches

1. **Keep the database functions, record the rule, and grow the unit base (chosen).** Lowest risk, no schema churn, and it gives the direction a concrete first step.
2. **Move counters and `cover_priority` back to Rust.** Would make some decisions unit-testable but trades transactional consistency and query performance for test shape, and the set-based queries stay SQL either way.
3. **Add a unit-test ratio gate.** A number does not prove the tests are meaningful and would push mock-heavy pseudo-unit tests.

## What the change delivers

- `docs/development-harness.md`: a "Test shape and unit-testability" section with the recorded decision and the rule for new logic.
- Unit tests for the Rust pure functions and frontend modules listed under Goals, asserting returned values and boundaries.
- No production code change unless a decision helper has to be lifted out of a query-only function, in which case only a small pure helper moves.

## What is left to the builder

- Concrete test names, cases, and fixtures; keep them deterministic and assert observable results.
