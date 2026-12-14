# Architecture (`docs/architecture.md`)

One-page architecture overview for Sakr Agent. Companion to `AGENTS.md` §6, `docs/decisions.md`, and `docs/threat-model.md`. The intent is to give a new contributor (human or agent) a single read that locates every crate's responsibility, every data flow's boundary, and every place a future milestone plugs in.

The architectural choices referenced here are recorded with rationale in `docs/decisions.md`; this document describes *what* the architecture is, not *why* it is what it is.

---

## 1. Guiding principles

Per `AGENTS.md` §5.3 and §6:

- **Safety lives in deterministic harness code**, not in the model. The model proposes; the harness decides.
- **Trust boundaries are explicit.** Every cross-boundary data flow is tagged (see `docs/threat-model.md` §2).
- **Small, auditable surface.** Each crate has one responsibility; cross-crate dependencies form a DAG.
- **Pluggable at the edges.** Provider adapters, tool sources, storage backends are traits/structs with a single integration point, not deep inheritance.

---

## 2. Workspace layout

```
sakr-agent/                       (workspace root)
├── crates/
│   ├── sakr-core/                ← policy, state, types, redaction
│   ├── sakr-providers/           ← provider abstraction + FakeProvider
│   ├── sakr-tools/               ← workspace boundary + read tools
│   ├── sakr-storage/             ← config, XDG paths, history
│   ├── sakr-agent/               ← orchestrator + context + i18n
│   └── sakr-cli/                 ← thin binary entry point (lib + main.rs)
├── tests/                        (currently empty — integration tests live per-crate)
├── docs/                         ← this file + traceability + decisions + threat model
├── AGENTS.md                     ← product spec (vendored from ~/Downloads earlier)
├── SAKR.md                       ← tool-usage policy (Rust-docs MCP, etc.)
├── Cargo.toml                    ← workspace metadata + dep set
├── Cargo.lock
└── rust-toolchain.toml           ← pins rustc 1.100.1
```

---

## 3. Crate responsibilities

Each row: name, responsibility, depends on, depended on by. All crates depend on `sakr-core`.

| Crate | Responsibility | Key types | Outbound deps |
|---|---|---|---|
| `sakr-core` | Run state machine, deterministic policy engine, tool registry, schema validation, loop/budget guards, secret redaction, audit events, permission modes | `RunStateMachine`, `PolicyEngine`, `ToolRegistry`, `ToolSpec`, `RunGuards`, `RunLimits`, `AuditEvent`, `PermissionMode`, `ActionEffect`, `LanguageMode`, `TrustLevel`, `redact_secrets` | serde, serde_json, thiserror |
| `sakr-providers` | Provider abstraction, capability struct, `FakeProvider` for offline tests, typed `ProviderError` | `FakeProvider`, `FakeStep`, `ProviderCapabilities`, `ModelTurnOutput`, `ProviderError` | sakr-core, serde, thiserror |
| `sakr-tools` | Workspace boundary guard (canonicalization, symlink handling, secret exclusion), bounded read/list/search, `m2_tool_registry()` | `WorkspaceGuard`, `WorkspaceError`, `list_files_bounded`, `read_file_bounded`, `search_files_bounded`, `m2_tool_registry` | sakr-core, serde, thiserror |
| `sakr-storage` | TOML config schema + validation + non-weakening merge, XDG path resolution, restrictive permissions, append-only JSONL run history | `SakrConfig`, `PrivacyConfig`, `HistoryConfig`, `WorkspaceConfig`, `ShellConfig`, `StoragePaths`, `RunHistoryStore`, `append_audit_event_jsonl` | sakr-core, serde, thiserror, toml |
| `sakr-agent` | Orchestrator step function, bounded context assembly with trust tags, Arabic/English i18n + RTL formatting, language detection, system-prompt builder | `step_fake_provider`, `ContextBundle`, `ContextItem`, `StepOutcome`, `build_bounded_context`, `build_system_prompt`, `format_prose_output`, `localized_message`, `resolve_language` | sakr-core, sakr-providers, sakr-tools, serde, thiserror |
| `sakr-cli` | Argv parser (`parse_args`), command dispatcher (`run_cli`), workspace helper functions, `main()` | `CliArgs`, `parse_args`, `run_cli`, `inspect_workspace_file`, `inspect_workspace_dir`, `search_workspace_text` | all of the above |

The dependency DAG is acyclic and bottoms out at `sakr-core` and the three external crates (`serde`, `serde_json`, `thiserror`, `toml`).

---

## 4. Data flow — one bounded step

The canonical unit of work is a single bounded step (`step_fake_provider` in `sakr-agent`). Every other entry point (CLI, future TUI, future tests) goes through this shape.

```
                   ┌────────────────────────────────────────────┐
                   │              run_cli (sakr-cli)            │
                   │  parse args → resolve effective config →   │
                   │  build WorkspaceGuard → run_cli dispatch   │
                   └────────────────────┬───────────────────────┘
                                        │
                                        ▼
       ┌─────────────────────────────────────────────────────────────┐
       │              step_fake_provider (sakr-agent)                │
       │                                                             │
       │  1. State machine: Created → Planning → AwaitingModel       │
       │  2. provider.next_turn() ──────────────┐                    │
       │  3. registry.validate_call(call)        │                    │
       │  4. guards.record_tool_call(action)     │  ← quota / loop    │
       │  5. policy.evaluate(action) ───┐        │                    │
       │  6. match decision:            │        │                    │
       │       Allow  → ExecutingTool  │        │                    │
       │       Ask    → AwaitingApproval         │                    │
       │       Deny   → Failed + Halted│        │                    │
       └───────────────────────────────┼────────┼────────────────────┘
                                       │        │
            ┌──────────────────────────┘        └────────────────────┐
            ▼                                                        ▼
   ┌─────────────────────┐                              ┌──────────────────────┐
   │  PolicyEngine       │                              │  FakeProvider        │
   │  (sakr-core)        │                              │  (sakr-providers)    │
   │  deterministic;     │                              │  scripted steps,     │
   │  no model call      │                              │  zero network        │
   └─────────┬───────────┘                              └──────────┬───────────┘
             │                                                     │
             │  reads config from                                   │  replaces this
             │  SakrConfig                                          │  in M3 with
             ▼                                                     │  real adapter
   ┌─────────────────────┐                                          │
   │  SakrConfig         │                                          ▼
   │  (sakr-storage)     │                                ┌──────────────────────┐
   │  privacy, history,  │                                │  M3: Ollama /        │
   │  workspace, limits  │                                │  OpenAI-compatible   │
   └─────────────────────┘                                │  local provider      │
                                                          └──────────────────────┘
```

The numbered decisions in `step_fake_provider` are exactly the surface that `PolicyEngine` decides on; nothing in the model output influences allow/ask/deny.

For context assembly (the *other* main data flow), see `build_bounded_context`:

```
SakrConfig.effective ──► WorkspaceGuard roots
       │
       ▼
read_file_bounded ──► ContextItem{source, trust_level, why_included, content}
search_files_bounded ──► ContextItem{...}
SAKR.md / AGENTS.md read ──► ContextItem{trust=ProjectInstruction, "untrusted for policy"}
harness policy literal ──► ContextItem{trust=HarnessPolicy}
user task ──► ContextItem{trust=UserMessage}
       │
       ▼
ContextBundle { items, total_bytes, max_context_bytes, truncated }
       │
       ▼
bundle.preview() → user sees exactly what would be sent before the model request
```

Every context item is trust-tagged at construction; nothing downstream reads tags for permissions (only the policy engine reads `CanonicalAction`).

---

## 5. Integration points (where future milestones plug in)

This is the part most relevant for planning M3 onward.

| Future work | Plugs in here | File |
|---|---|---|
| Real local provider (Ollama first, OpenAI-compatible fallback) | New struct in `sakr-providers` implementing the same shape as `FakeProvider` (scripted `next_turn` + `ProviderCapabilities`) | `crates/sakr-providers/src/lib.rs` |
| Streaming | Provider method signature change → adapter returns `Iterator`/`Stream` of `ModelTurnOutput`. Requires `tokio` or std threads — see D-002 | `crates/sakr-providers/src/lib.rs` |
| Cancellation of in-flight provider request | New `cancel()` method on provider; `RunState::Cancelled` transition propagates | `crates/sakr-providers/src/lib.rs` |
| New tool (e.g., `shell_exec`, `edit_file`, `apply_patch`) | Register in `ToolRegistry` (`sakr-core`) + implement in `sakr-tools` (or new `sakr-shell` crate for shell, M5) | `crates/sakr-core/src/lib.rs`, `crates/sakr-tools/src/lib.rs` |
| Edit tool with transaction manifest | New module `sakr-core::transaction` (or new `sakr-edit` crate, M4) | TBD |
| Shell runner | New `sakr-shell` crate (proposed for M5) with `ShellRunner` trait, OS-confinement plumbing | new crate |
| OS confinement (`landlock`/`seccomp`) | Behind `cfg(target_os = "linux")` in the shell runner | `crates/sakr-shell/src/` (proposed) |
| MCP client (M7+) | New `sakr-mcp` crate that talks to MCP servers; tools it exposes register into the same `ToolRegistry` | new crate |
| TUI (post-M5) | Thin layer over `run_cli`; must fall back to line-based CLI when terminal capability is insufficient | `crates/sakr-cli/src/` |
| Persistent memory (M7+) | New `sakr-memory` crate; explicitly user-opt-in; same trust-tag + privacy discipline as context | new crate |

The principle: **new behavior goes in new crates or new impls behind the existing trait/struct shapes**. The existing modules grow by addition, not by modification.

---

## 6. What is intentionally not in the architecture

Per `docs/decisions.md`:

- **No async runtime** (D-002). Sync I/O throughout M0–M2; revisit at M3/M5 boundary.
- **No TUI library** (D-003). Line CLI only.
- **No real provider adapter** (D-004). `FakeProvider` only until M3.
- **No shell runner** (D-007). M5.
- **No edit/diff/undo transaction system** (D-008). M4.
- **No OS confinement** (D-007, §PERM-008). M5/M6.

These omissions are deliberate; none is an oversight. The cross-references in `docs/decisions.md` give the rationale and the alternatives that were considered.

---

## 7. How to use this document

- **Before adding a new tool**: confirm it fits in `ToolRegistry` + the appropriate `sakr-*` crate. If it touches a new trust boundary, also update `docs/threat-model.md` §2.
- **Before adding a new provider**: copy `FakeProvider` as a template; the scriptable `next_turn` interface is the shape all adapters must match.
- **Before touching `sakr-core`**: read §4 above and confirm the change doesn't break the deterministic-decision rule. Anything that reads model output to compute `PolicyDecision` is a regression.
- **Before adding a new crate**: check whether the responsibility could fit in an existing crate; prefer growth by addition over new modules (see `AGENTS.md` §6).
- **At each milestone boundary**: re-validate the DAG (§3) and the integration points (§5); update as needed.
