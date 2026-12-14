# Architectural Decisions (`docs/decisions.md`)

This document records the architectural choices required by **Section 13** of `AGENTS.md`. Section 13 explicitly forbids silent decisions; every choice below cites the relevant spec section, the rationale, and the alternatives that were considered.

Status legend:
- **decided** — chosen and in the workspace; safe to rely on.
- **deferred** — intentionally postponed to a named milestone; tracked in the milestone plan.
- **pending** — choice not yet made; flagged for the next planning pass.

Date format: ISO-8601.

---

## D-001 — Implementation language

- **Status:** decided
- **Date:** 2026-12-01
- **Spec:** §13 (implementation language)
- **Decision:** Rust, MSRV `1.100`, pinned via `rust-toolchain.toml` (`channel = "1.100.1"`).
- **Rationale:** Workspace already exists in Rust; cargo workspace gives multi-crate isolation that matches the safety/perimeter story; static binaries simplify the Linux distribution path; tooling (cargo, clippy, rustfmt) covers the validation loop the spec requires (§10, §14).
- **Alternatives considered:** Go (single static binary, weaker type-level invariants for permission engine), Python (poor fit for the bounded workspace shell that must hold up under hostile inputs), Zig / Nim (immature ecosystem, no advantage here).
- **Impact:** All later decisions assume Rust. Async/runtime decision is split out as D-002.

## D-002 — Async / concurrency model

- **Status:** decided (sync), with one explicit deferred item
- **Date:** 2026-12-01
- **Spec:** §13 (async/concurrency model), §CLI-005 (cancel), §REL-005 (streaming)
- **Decision:** Synchronous I/O throughout the M0–M2 surface. No async runtime adopted yet. Process-group signal handling is the chosen path for tool cancellation in M5 (see D-007).
- **Rationale:** The current surface is bounded reads, list, search, and JSONL append — all naturally synchronous and trivially testable. Adopting `tokio`/`async-std` before a real provider (M3) or shell runner (M5) exists would add complexity without a real cancellation surface to test against.
- **Alternatives considered:** `tokio` from day one (premature; would still need to wire `tokio::process` properly to satisfy §CLI-005); `std::thread` per tool (overkill for the current surface).
- **Impact / deferred:** When M3 adds the local model adapter, re-evaluate: streaming (§REL-005) and cancellation of in-flight provider requests (§MODEL-008) will likely justify introducing `tokio` at the provider boundary only, keeping the core sync. Document the choice at that point.

## D-003 — CLI / TUI library and RTL strategy

- **Status:** decided (CLI), deferred (TUI)
- **Date:** 2026-12-01
- **Spec:** §3.1 ("interactive TUI if feasible without compromising accessibility"), §CLI-007, §LANG-005, §13
- **Decision:** Line-oriented CLI only for now (`crates/sakr-cli/src/lib.rs`). No TUI library adopted. RTL handled by inserting `RLM` (`U+200F`) before Arabic prose lines and `LRM` (`U+200E`) before code/path lines (`format_prose_output`), with `--plain-text` as an opt-out fallback (§LANG-005).
- **Rationale:** §CLI-007 explicitly requires a non-TUI fallback usable over SSH, screen readers, and limited terminals; the line-based CLI satisfies §CLI-001–007 today and matches the accessibility floor. Adopting a TUI library now would split effort between a TUI and a non-TUI fallback, both of which still have to be tested.
- **Alternatives considered:** `ratatui` (would need a separate non-TUI path anyway, doubling QA surface); `crossterm` raw mode (still no advantage given the accessibility constraint).
- **Impact / deferred:** Re-evaluate after M5 (shell approval UI). If approval prompts become too noisy on the line CLI, a `ratatui` panel that **falls back** to the line CLI on plain terminals may be worth adding — never replace the line CLI.

## D-004 — Provider adapter protocol and local-model compatibility

- **Status:** implemented (`LocalHttpAdapter` lands in M3 step 4; CLI dispatch + status/oneshot metadata in M3 step 6)
- **Date:** 2026-12-01 (decided); 2026-12-14 (first adapter implemented)
- **Spec:** §MODEL-001, §MODEL-002, §MODEL-011, §13
- **Decision:** Provider abstraction lives in `crates/sakr-providers/src/lib.rs` as `FakeProvider` + the `Provider` trait + the `ProviderCapabilities` struct (fields: `is_local`, `supports_tools`, `supports_streaming`, `context_limit_tokens`). Errors surface as `ProviderError` (`OfflineBlocked`, `MalformedResponse`, `RequestFailed`, `QueueExhausted`, `EndpointNotLocal`, `ConnectionFailed`, `HttpStatus`, `Timeout`, `ContextTooLarge`). The first real adapter is `LocalHttpAdapter` (Ollama `/api/chat` shape, also OpenAI-compatible at `/v1/chat/completions`). HTTP client is `ureq = "2.10"` (sync, MIT/Apache-2.0) with the `json` feature. Endpoint is `url::Url` parsed; loopback check covers `127.0.0.0/8`, `::1`, and the `localhost` domain. Construction refuses non-loopback endpoints (`ProviderError::EndpointNotLocal`) as defense in depth on top of `SakrConfig::validate`.
- **Rationale:** The fake provider already exercises the full error and capability surface (offline rejection, malformed responses, retry paths), which lets M3 add a real adapter without redesigning the loop. Keeping capabilities in a struct (not a trait method) avoids forcing every model wrapper to lie about capabilities it doesn't actually know. `ureq` was chosen over `reqwest` to honour D-002 (no async runtime yet); `mockito` matches the test surface (one-off JSON fixture exchange) and stays sync.
- **Alternatives considered:** Trait-based capability method (premature abstraction; would force every adapter to implement capabilities probing); per-provider `enum ProviderKind` (less flexible than the capability struct when multiple attributes vary independently); `reqwest` for the HTTP client (would force `tokio` and contradict D-002); `wiremock` for tests (async-only, unnecessary given the sync surface).
- **Impact / deferred:** `LocalHttpAdapter` is wired through `SakrConfig::provider` and the CLI's `build_provider` helper, so the dispatch path is exercised end-to-end at the CLI layer. **What is still not wired through the CLI:** `run_cli("oneshot")` does not yet invoke `step_provider` (the orchestrator surface lands in M5); config loading from `~/.config/sakr/config.toml` lands in M3 step 9. Until then, the Ollama branch is reachable from tests but not from `./target/release/sakr-cli` (the binary constructs `SakrConfig::default()`, which is `provider = None` → Fake). No cloud adapter in MVP.

## D-005 — Configuration format and migration/versioning approach

- **Status:** decided
- **Date:** 2026-12-01
- **Spec:** §EXT-001, §11 (illustrative), §13
- **Decision:** TOML on disk, parsed by `toml = "0.8"`. Config carries an explicit `schema_version: u32` (currently `1`, exposed as `CURRENT_CONFIG_SCHEMA_VERSION`). `SakrConfig::validate()` rejects any schema mismatch with a localized actionable error (§LANG-006).
- **Rationale:** TOML matches the illustrative example in §11 and is widely readable. An explicit schema version lets future migrations detect and refuse unknown configs safely instead of silently mis-parsing.
- **Alternatives considered:** JSON (less human-friendly for the privacy/workspace block the user edits), YAML (heavier parser, ambiguous edge cases), RON (no review tooling).
- **Impact:** Any future config field addition must bump `schema_version` and add a migration step; without that, old configs fail validation rather than silently degrading.

## D-006 — Run-history format and retention default

- **Status:** decided
- **Date:** 2026-12-01
- **Spec:** §PRIV-005, §PRIV-006, §LOG-001, §LOG-003, §13
- **Decision:** One JSONL file per run under `data_dir/history/<run_id>.jsonl` (`RunHistoryStore::run_file_path`). Default retention: 30 days, metadata-only (`include_full_content = false`); full-content storage is opt-in. No-history mode (`enabled = false`) is honored.
- **Rationale:** JSONL is append-only-friendly (matches §LOG-003 "append-only during a run; corrections are new events"). Per-run files keep `list_runs` cheap and let `delete_one` truncate cleanly. Defaulting to metadata-only matches the §PRIV-006 default ("Default logs are metadata-oriented and redacted") and reduces accidental secret persistence.
- **Alternatives considered:** SQLite (heavier dep, harder to inspect with shell tools), single append-only log file (forces `list_runs` to scan everything), full-content-by-default (violates §PRIV-006).
- **Impact:** Retention prune is currently wall-clock (`metadata().modified()`); if M3/M5 introduces cross-run search, an index may be added but must remain opt-in and locally inspectable.

## D-007 — Shell execution strategy and OS confinement

- **Status:** pending
- **Date:** — (M5)
- **Spec:** §TOOL-006, §TOOL-007, §TOOL-008, §TOOL-009, §PERM-008, §13
- **Decision:** **Not yet made.** Scheduled for M5 (approved shell execution).
- **Rationale for the placeholder shape:** When chosen, the runner must (a) use argument arrays (never shell string concatenation, §TOOL-006), (b) start from a documented minimal `environment_allowlist` (currently `[PATH, HOME, LANG, LC_ALL, TERM]` per §11 — note §11 itself flags `HOME` as worth re-evaluating for secret-leakage), (c) enforce timeouts + bounded stdout/stderr capture + process-group cancellation (§TOOL-008), and (d) where the host supports it, layer OS-level confinement (`landlock`, `seccomp`, namespaces, or platform equivalent — §PERM-008). The harness must always report which confinement backend is actually active; absence must be visible, not silent.
- **Alternatives to evaluate in M5:** `tokio::process` vs `std::process` + signal handling; `landlock-rs` on Linux; bubblewrap; a future Sakr-native sandbox.
- **Impact:** Blocks M5; not on the critical path for M3.

## D-008 — Diff / undo transaction implementation

- **Status:** pending
- **Date:** — (M4)
- **Spec:** §FILE-002, §FILE-003, §FILE-005, §FILE-006, §13
- **Decision:** **Not yet made.** Scheduled for M4 (controlled edits and Git review).
- **Rationale for the placeholder shape:** Must (a) detect pre-existing modifications and refuse to overwrite user work (§FILE-001), (b) produce reviewable diffs (§FILE-002), (c) write atomically where the platform allows (§FILE-003), (d) only undo Sakr's own edits via a transaction/backup manifest (§FILE-005), and (e) expose the manifest for inspection (§FILE-006). Git integration in MVP is detection only — no auto-commit, push, or reset (§FILE-004).
- **Alternatives to evaluate in M4:** Patch-based undo (storage-light, fragile across encoding changes), snapshot/copy-based undo (storage-heavy, robust), `git stash` based undo (simplest, but couples Sakr to Git and risks Git's own edge cases).
- **Impact:** Blocks M4; not on the critical path for M3.

## D-009 — Packaging / distribution strategy for target Linux distributions

- **Status:** pending
- **Date:** — (M6)
- **Spec:** §3.2, §6 (architecture), §13
- **Decision:** **Not yet made.** Scheduled for M6 (hardening and packaging).
- **Rationale for the placeholder shape:** Must respect §PRIV-001 (no hidden update checks), §PRIV-004 (XDG on Linux, restrictive perms), §PERM-008 (visible OS confinement). Must not phone home for updates. Should not require `sudo` to install for the average user.
- **Alternatives to evaluate in M6:** `cargo install` from source (simplest, exposes the toolchain to the user), single static binary tarball (no auto-update, user-driven), `.deb` / RPM via `cargo deb` and `cargo rpm` (clean OS integration, package-manager updates the user already trusts), Flatpak/Snap (broader reach but heavier sandbox story).
- **Impact:** Blocks M6; cannot begin release work without a chosen shape.

## D-010 — Minimum supported runtime and supported Linux environments

- **Status:** decided
- **Date:** 2026-12-01
- **Spec:** §13
- **Decision:** Minimum **rustc 1.100** (workspace `rust-version`). Build host validated on `x86_64-unknown-linux-gnu` (see `rust-toolchain.toml` `targets`). User-facing supported environments (Ubuntu LTS, Debian stable, Fedora stable, Arch current) — to be narrowed once M6 packaging lands.
- **Rationale:** 1.100 is the lowest toolchain on which the workspace currently passes `cargo clippy -D warnings` and `cargo test`. Pinning to the validated toolchain avoids shipping untested compiler-version combinations. The `targets` list is intentionally minimal so the install path is fast on the dominant Linux desktop/server arch.
- **Alternatives considered:** Lower MSRV (would require dropping the new clippy lints that prompted refactors); higher MSRV (premature; no user-visible feature requires it).
- **Impact:** A later decision may need to ship pre-built binaries for additional targets (aarch64 Linux). Not blocking for M3.

## D-011 — Project-instructions format

- **Status:** decided
- **Date:** 2026-12-01
- **Spec:** §3.1, §CTX-003, §CTX-004, §13
- **Decision:** Both **`SAKR.md`** and **`AGENTS.md`** are loaded from the project root, tagged with `TrustLevel::ProjectInstruction` (i.e., untrusted for policy escalation per §CTX-004). The context builder (`build_bounded_context`) reads whichever exist and emits them with explicit `source` labels so the user can see what was included.
- **Rationale:** `SAKR.md` is the project-specific convention; `AGENTS.md` is the cross-agent convention (Pi, Claude Code, OpenCode). Supporting both means a user authoring one file gets agent coverage everywhere, and a user authoring both can separate "what this project is" (`AGENTS.md`) from "how this project uses its tools" (`SAKR.md`). Trust tagging is what §CTX-003/004 actually require, and it would be wrong regardless of which filename was chosen.
- **Alternatives considered:** `SAKR.md` only (would silently ignore `AGENTS.md` authored by a user targeting Claude Code); `AGENTS.md` only (drops the project's own naming convention); single combined file (forces users to mix product spec and tool-usage policy, which makes both harder to maintain).
- **Impact:** Adding a third convention (e.g., `CLAUDE.md`) requires also adding it to the context builder; the principle (load + trust-tag, never elevate) is what generalizes, not the filename list.

---

## Deferred / open items

These are tracked here so they aren't lost between sessions; their resolution lives in the corresponding milestone.

| Item | Spec | Owner-milestone |
|---|---|---|
| Real provider adapter (Ollama first, then OpenAI-compatible) | §MODEL-002, §D-004 | M3 |
| Streaming + provider-side cancellation; possible `tokio` introduction | §D-002, §REL-005 | M3 / M5 |
| Process-group signal handling for shell + provider cancellation | §CLI-005, §D-007 | M3 / M5 |
| `ratatui` opt-in TUI that **falls back** to the line CLI | §D-003 | After M5 |
| Shell runner + `environment_allowlist` re-evaluation (drop `HOME`?) | §TOOL-007, §D-007 | M5 |
| OS confinement backend selection (`landlock` / `seccomp` / namespaces) | §PERM-008, §D-007 | M5 / M6 |
| Diff / undo transaction model (patch vs snapshot vs `git stash`) | §D-008 | M4 |
| Packaging shape (source install vs static tarball vs `.deb`/RPM vs Flatpak) | §D-009 | M6 |
| Threat model document (Section 5) | §5, §10 acceptance | Before MVP |
| `docs/decisions.md` updated whenever a new decision is made | §13, §14 | Continuous |
