# Sakr Agent (موكل صقر)

> Arabic-first, privacy-respecting, user-controlled AI agent harness for local software-development workflows.

A line-oriented CLI that talks to a local model, builds bounded context from explicit files and project instructions, runs deterministic policy on every action, and refuses to phone home by default. The product is specified end-to-end in [`AGENTS.md`](./AGENTS.md); this README is the entry point.

**Status:** pre-MVP. Milestones M0 (repo discovery) and M2 (read-only workspace CLI) are landed with tests green; M3 (local model adapter) is in progress; M4–M6 follow.

---

## Quick start

```bash
# Build (Rust 1.100.1, pinned via rust-toolchain.toml)
cargo build --release

# Run the three validation gates the spec requires
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run the CLI in one-shot mode
cargo run --release --bin sakr-cli -- oneshot \
    --workspace ./crates \
    --prompt "summarize the workspace tools crate"
```

The pinned toolchain is `1.100.1`; `rust-toolchain.toml` makes that automatic.

---

## Try it

The fastest way to exercise the agent today:

```bash
# 1. Build a release binary
cargo build --release

# 2. Default status (FakeProvider, default config, no network)
./target/release/sakr-cli status

# 3. Set up a throwaway workspace
mkdir -p /tmp/sakr-ws
echo 'fn main() { println!("hi"); }' > /tmp/sakr-ws/main.rs
echo 'Be terse. Do not leak secrets.' > /tmp/sakr-ws/SAKR.md

# 4. One-shot with bounded context assembly
./target/release/sakr-cli oneshot \
    --workspace /tmp/sakr-ws \
    --prompt "summarize main.rs and quote SAKR.md"

# 5. Validate the default config
./target/release/sakr-cli validate-config

# 6. Diagnostic snapshot (no request bodies, no endpoints)
./target/release/sakr-cli diagnostics

# 7. History (empty until you've actually run something)
./target/release/sakr-cli history
```

**What you'll see:**
- `status` and `oneshot` print `provider=Fake(fake-local) [LOCAL]` — the default `FakeProvider` per AC-F11.
- `oneshot` builds a `ContextBundle` (harness policy + your prompt + `SAKR.md`/`AGENTS.md` if present) and prints a preview; it does **not** call the model — that's the orchestrator surface, wired in M5+.
- `diagnostics` runs `redact_secrets` over a config snapshot.

**What requires more wiring (planned for step 9):** TOML config loading. Right now the binary constructs `SakrConfig::default()`, so the Ollama branch isn't reachable through `./target/release/sakr-cli` — it is, however, fully tested in the integration suite:

```bash
cargo test --test m3_local_provider_tests -p sakr-cli
# 6 tests, all pass — exercises Fake/Ollama dispatch, status label,
# non-loopback rejection at validation.
```

For a hands-on walkthrough (provider configs, workspace layouts, what each command actually does), see [`docs/usage-guide.md`](./docs/usage-guide.md).

---

## What it is

- **Local-only by default.** Telemetry is disabled; remote provider use requires explicit configuration; offline mode is enforced for non-loopback endpoints.
- **Deterministic policy.** Every action goes through `PolicyEngine` (`crates/sakr-core/src/lib.rs`) — `Plan` / `Ask` / `RestrictedAuto`. Approval is bound to the exact canonical digest of the action.
- **Bounded context.** `build_bounded_context` assembles only what's needed, trust-tags every item (`UserMessage`, `ProjectInstruction`, `FileContent`, `ToolOutput`, `HarnessPolicy`), and shows the user a preview before submission.
- **Workspace safety.** `WorkspaceGuard` enforces explicit roots, canonicalizes paths, blocks `..` and symlink escapes, and excludes secret-like filenames by default.
- **No silent fallback.** Local provider failure is a halt, not a switch to a remote endpoint.

The full product requirements are in [`AGENTS.md`](./AGENTS.md) (English/Arabic) and the same content is mirrored as [`CLAUDE.md`](./CLAUDE.md) for Claude Code; agent-context conventions (`SAKR.md`, `AGENTS.md`) are explained in [`docs/architecture.md`](./docs/architecture.md).

---

## Project layout

```
sakr-agent/
├── crates/
│   ├── sakr-core/         ← policy, state, types, redaction, audit events
│   ├── sakr-providers/    ← provider abstraction + FakeProvider + LocalHttpAdapter
│   ├── sakr-tools/        ← workspace boundary + bounded read/list/search
│   ├── sakr-storage/      ← TOML config + non-weakening merge + XDG + JSONL history
│   ├── sakr-agent/        ← orchestrator step + context + Arabic/English i18n + RTL
│   └── sakr-cli/          ← thin binary entry point (lib + main.rs)
├── docs/
│   ├── requirements-traceability.md   ← every requirement ID → status + tests
│   ├── decisions.md                   ← Section 13 architectural decisions
│   ├── threat-model.md                ← §5 security/privacy artifact
│   ├── architecture.md                ← one-page architecture overview
│   └── milestones/M3.md               ← local model adapter plan + acceptance
├── AGENTS.md            ← product spec (PRD)
├── CLAUDE.md            ← same spec, for Claude Code
├── SAKR.md              ← tool-usage policy for AI agents in this repo
├── Cargo.toml           ← workspace metadata
├── Cargo.lock           ← pinned dependency graph (committed for binaries)
├── rust-toolchain.toml  ← pins rustc 1.100.1
├── README.md
└── LICENSE              ← GNU GPL v3
```

---

## Documentation

| File | Purpose |
|---|---|
| [`AGENTS.md`](./AGENTS.md) | Complete product requirements (Sections 0–14). The single source of truth for *what* Sakr Agent is. |
| [`docs/requirements-traceability.md`](./docs/requirements-traceability.md) | Every requirement ID mapped to status (`not started` / `tested`) + tests + known limitations. |
| [`docs/decisions.md`](./docs/decisions.md) | The eleven architectural decisions required by §13, with rationale and alternatives. |
| [`docs/threat-model.md`](./docs/threat-model.md) | Assets, trust boundaries, threat actors, 17 attack scenarios, and the §5.4 acceptance test matrix. |
| [`docs/architecture.md`](./docs/architecture.md) | One-page architecture overview: crate responsibilities, data flow, integration points for future milestones. |
| [`docs/milestones/M3.md`](./docs/milestones/M3.md) | Detailed M3 plan + 18 acceptance criteria + implementation order. |

---

## Privacy stance

Sakr Agent is local-first. Concretely:

- No telemetry, no crash upload, no remote update checks. (`PRIV-001`)
- Offline mode is enforced at the validation layer when the provider endpoint is non-loopback. (`PRIV-002`, `MODEL-012`)
- `redact_secrets` masks common credential markers in audit events and diagnostics. Best-effort only — not a guarantee.
- Default logs are metadata-only (`include_full_content = false`); full content is opt-in.
- Run history supports `no-history`, list, export, delete-one, delete-all, retention prune.
- Configuration, history, and logs are stored under `$XDG_*_HOME/sakr` with `0700` / `0600` permissions on Unix.

The full threat model with attacker scenarios and mitigations is in [`docs/threat-model.md`](./docs/threat-model.md).

---

## Contributing

This repository is in an early state and is being driven by the spec in `AGENTS.md`. If you're an AI agent picking up work: read the spec first, then the traceability matrix, then the milestone plan that interests you.

If you're a human: open an issue describing the change you have in mind; the spec is the contract and changes that affect requirement IDs need a corresponding traceability update.

---

## License

GNU General Public License v3.0 — see [`LICENSE`](./LICENSE).

```
Sakr Agent (موكل صقر)
Copyright (C) 2026 Khaled Mahfouz
```

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.
