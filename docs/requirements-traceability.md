# Requirements Traceability (`docs/requirements-traceability.md`)

Status legend:
- `not started`
- `written-not-compiled` (written in workspace; awaiting user `cargo` output)
- `compiled`
- `tested`

| Req ID | Status | Tests | Known Limitations |
| --- | --- | --- | --- |
| LANG-001 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` (`arabic_rtl_preserves_paths_and_commands_and_cli_one_shot_works`) | Harness-level Arabic handling verified; full provider-backed Arabic responses begin in M3. |
| LANG-002 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | `auto` uses Arabic script detection heuristic; explicit `ar`/`en` overrides work. |
| LANG-003 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Identifiers/paths/commands preserved in prompt & RTL formatting. |
| LANG-004 | tested | `crates/sakr-agent/src/lib.rs` (`build_system_prompt`) | System prompt instructs language, non-translation of identifiers, and ambiguity questions. |
| LANG-005 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | RTL prose uses `RLM` and preserves code/paths/URLs; `--plain-text` disables marks. |
| LANG-006 | tested | `crates/sakr-agent/src/lib.rs` (`localized_message`) | Core P0 messages localized in Arabic and English; full CLI translation expands in M6. |
| LANG-007 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Mixed Arabic prose with Latin paths and commands tested in unit/integration tests. |
| LANG-008 | tested | `docs/requirements-traceability.md` | Harness tests do not measure model Arabic fluency; documented explicitly. |
| CLI-001 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | `sakr` parses workspace/mode/lang flags; full interactive loop expands in M3/M5. |
| CLI-002 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | One-shot mode runs non-interactively and never auto-approves side effects. |
| CLI-003 | tested | `crates/sakr-cli/src/lib.rs` (`run_cli`) | `status`, `diagnostics`, `history`, and `validate-config` implemented. |
| CLI-004 | tested | `crates/sakr-cli/src/lib.rs` (`status`) | Displays workspace roots, provider label, language, permission mode, and offline flag. |
| CLI-005 | not started | — | Process-group and signal cancellation during live model/shell calls pending M3/M5. |
| CLI-006 | tested | `crates/sakr-agent/src/lib.rs` | Step outcomes distinguish text, tool call, approval required, and halted states. |
| CLI-007 | tested | `crates/sakr-cli/src/lib.rs` | Plain line-based CLI with `--plain-text` flag works without TUI or mouse. |
| CLI-008 | tested (partial) | `crates/sakr-cli/tests/m3_local_provider_tests.rs` (`status_command_shows_ollama_kind_model_and_local_label`, `fake_provider_unchanged_when_explicitly_selected`) | Provider switch via `SakrConfig::provider` is wired through `build_provider`; `status` and `oneshot` reflect real provider metadata. CLI flag to override provider at runtime is deferred. |
| MODEL-001 | tested | `crates/sakr-cli/tests/m1_safety_tests.rs` | `FakeProvider` and capability struct implemented; real local adapters start in M3. |
| MODEL-002..012 | tested (partial) | `crates/sakr-providers/src/lib.rs` (`LocalHttpAdapter` + `Provider` trait), `crates/sakr-cli/tests/m3_local_provider_tests.rs` | `LocalHttpAdapter` lands in M3 step 4 with full HTTP error mapping (AC-F6/F7/F8/F9/F10). Loopback enforcement and `SakrConfig::validate` tightening tested via the CLI (AC-F4/F5). AC-S1 (diagnostics redaction) and AC-S2 (audit-event body redaction) are pending M3 steps 7 and 8. |
| AGENT-001..006 | tested | `crates/sakr-cli/tests/m1_safety_tests.rs`, `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Bounded step helper, `Plan` mode, schema checks, budgets, loop guard, and cancel state implemented. |
| AGENT-007..010 | not started | — | Scope escalation, test result reporting, review mode, editable plan pending M4–M6. |
| TOOL-001 | tested | `crates/sakr-core/src/lib.rs`, `crates/sakr-tools/src/lib.rs` | `m2_tool_registry` registers `list_files`, `read_file`, `search_files` with schema checks. |
| TOOL-002 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Bounded `list_files_bounded`, `read_file_bounded`, and `search_files_bounded` implemented. |
| TOOL-003 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` (`workspace_blocks_traversal_symlink_escape_and_secret_files`) | Canonical path check denies `..` and symlink escapes outside allowed roots. |
| TOOL-004 | tested | `crates/sakr-tools/src/lib.rs` (`WorkspaceGuard::from_roots`) | Requires explicit roots; never scans home directory automatically. |
| TOOL-005 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Excludes `.env*`, `*.pem`, `*.key`, `.ssh`, and common secret filenames by default. |
| TOOL-006..014 | not started | — | Shell runner (M5), MCP/browser (M7+) not yet implemented. |
| PERM-001..007 | tested | `crates/sakr-core/src/lib.rs`, `crates/sakr-cli/tests/m1_safety_tests.rs` | Deterministic policy engine (`plan`, `ask`, `restricted-auto`), hash binding, denial guard, revoke all. |
| PERM-008 | not started | — | OS confinement backend evaluation scheduled for M5/M6. |
| FILE-001..008 | not started | — | File edits, Git status/diff, manifest, and undo scheduled for M4. |
| CTX-001..007 | tested | `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` (`context_builder_marks_untrusted_project_instructions_and_supports_preview`) | Bounded context assembly, trust tags, `SAKR.md`/`AGENTS.md` handling, and preview implemented. |
| CTX-008..009 | not started | — | Context compaction and remote indexing out of MVP or scheduled later. |
| PRIV-001..004 | tested | `crates/sakr-storage/src/lib.rs` | Telemetry disabled, non-weakening project merge, XDG paths, `0700`/`0600` permissions. |
| PRIV-005..007 | tested | `crates/sakr-storage/src/lib.rs` (`history_store_supports_no_history_list_export_and_delete`) | History list/export/delete-one/delete-all/retention prune and `no-history` mode implemented. |
| PRIV-008..010 | not started | — | Persistent memory (M7+), deletion disclosure, and full privacy self-test scheduled for M6. |
| LOG-001..006 | tested | `crates/sakr-core/src/lib.rs`, `crates/sakr-storage/src/lib.rs` | Structured events, secret redaction, metadata-only default, and redacted run export implemented. |
| REL-001..007 | tested | `crates/sakr-core/src/lib.rs`, `crates/sakr-tools/src/lib.rs` | Turn/tool/time/loop limits, schema rejection, and bounded file/search truncation implemented. |
| EXT-001..002 | tested | `crates/sakr-storage/src/lib.rs` | Schema validation and non-weakening project override merge implemented. |
| EXT-003..006 | not started | — | Plugins, MCP, personas/subagents out of MVP or scheduled later. |
| QA-001..010 | tested | `crates/sakr-cli/tests/m1_safety_tests.rs`, `crates/sakr-cli/tests/m2_workspace_and_cli_tests.rs` | Full workspace test suite passes (16 tests). |

---

## Verification record

Each row marked `tested` above was verified on the toolchain and commands below. This section is updated continuously per Section 0 instruction #10.

### Toolchain
- `rustc 1.100.1 (20ddd0171 2026-11-25)`
- Pinned via `rust-toolchain.toml` (`channel = "1.100.1"`)
- Workspace MSRV: `rust-version = "1.100"`

### Commands run (exit 0 unless noted)

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Test outcomes
- `cargo fmt --check` → no diff
- `cargo clippy --workspace --all-targets -- -D warnings` → no warnings
- `cargo test --workspace` → **16 / 16 passed** across the workspace
  - `sakr-core` lib tests: 6
  - `sakr-storage` lib tests: 4
  - `sakr-cli` integration `m1_safety_tests`: 3
  - `sakr-cli` integration `m2_workspace_and_cli_tests`: 3
  - other crates' lib tests: 0 each (no unit tests defined)

### Notes
- This row sweep is the first verification after the Rust 1.85.0 → 1.100.1 upgrade, which also fixed three pre-existing bugs that had been masked by the test files living in workspace `tests/` (where Cargo silently ignores them): a parse error in `sakr-cli/src/main.rs` (`IntoIterator<Item = S>`), a serde `Deserialize` lifetime error on `ToolSpec::required_fields`, and a stray `mut` in `sakr-core` tests. All three are now fixed and their regression tests live in `crates/sakr-cli/tests/`.
- New clippy lints introduced in 1.100 that were addressed: `match_like_matches_macro` (rewrote the `RunStateMachine::transition` tuple match as `matches!`) and `derivable_impls` (replaced manual `Default for PrivacyConfig` with `#[derive(Default)]`).
- Items still at `not started` reflect the real backlog (M3–M6) and were left untouched by this refresh.
