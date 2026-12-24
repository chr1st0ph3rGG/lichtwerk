# lichtwerk Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans.

**Goal:** Build a gallery for an existing media collection that runs with Docker Compose.

**Architecture:** A Rust workspace produces a binary with web, scan and worker entry points. PostgreSQL holds catalog and jobs. Svelte builds static assets served by Axum.

**Tech Stack:** Rust, Axum, Tokio, SQLx, PostgreSQL, Svelte, Vite, libvips and FFmpeg.

**Spec:** docs/superpowers/specs/2026-12-18-lichtwerk-design.md

## Global Constraints

Mount originals read-only, persist catalog and cache separately, and publish only the web port. The runtime image has no Node.js service. Retain manual classifications across scans.

## Review Focus

- An unavailable media mount or failed subtree must prevent the scan from marking older media missing.
- Duplicate scans and process crashes must preserve one active scan and resume its directory tasks.
- Imported file classifications and manual album memberships stay independent.
- Versioned image requests must resolve to the current file version, even after cache eviction.
- Large query results must use bounded pagination and indexed classification filters.

## Tasks

1. **Catalog and import** — Implement config in `main.rs`, schema in `migrations/0001_init.sql`, import in `scan.rs` and queries in `catalog.rs`. `scan::run(&State)` checks the media mounts and uses the PostgreSQL pool. Assert two repeat scans preserve IDs, a missing mount preserves availability, and root media and albums are indexed correctly.
2. **Media and HTTP** — Implement `media.rs` for preview jobs and streaming and `http.rs` for signed-in API clients. Assert anonymous requests fail, direct and album memberships are distinct, and byte-range requests return 206.
3. **Gallery and deployment** — Add `App.svelte`, stylesheet, Dockerfile and Compose. Assert frontend production build works, verify gallery and modal navigation in a headless browser, and run the test stack with disposable originals and database.
4. **Scale check** — Seed several million rows into the disposable catalog. Record filtered cursor-page latency with a representative tag distribution and state where measurements on the actual library remain necessary.
