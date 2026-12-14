# Usage Guide — Try Sakr Agent Yourself

This walkthrough lets you exercise the project on your own machine, in order of complexity. Everything in §1 works **today** without a TOML config file or a running model. §2 and §3 cover pieces that are partially wired (the integration suite covers them; the CLI itself catches up in M3 step 9 and the M5 orchestrator work).

If anything in this guide disagrees with what you see when you run it, that is a bug — file an issue or fix it. The spec is `AGENTS.md`; this doc tracks **what's actually true at the moment you read it**.

---

## 1. Zero-network walkthrough — FakeProvider (default)

### 1.1 Prerequisites

- Rust `1.100.1`. The repo pins it via `rust-toolchain.toml`, so any `cargo` invocation inside the repo will use the right toolchain automatically.
- ~10 minutes and ~1 GB of disk for the release build.
- No model. No network.

### 1.2 Build

```bash
# From the repo root
cargo build --release
```

You should see `Finished 'release' profile [optimized] target(s) in N.NNs`. The binary lands at `./target/release/sakr-cli`.

### 1.3 Default status

```bash
./target/release/sakr-cli status
```

Expected output (English):

```
Starting Sakr Agent session
provider=Fake(fake-local) [LOCAL]
language=Auto
permission_mode=Ask
Offline mode off (not verified without network test)
allowed_roots=
```

What this tells you:

- **`provider=Fake(fake-local) [LOCAL]`** — the `FakeProvider` adapter is selected because `cfg.provider` is `None` (default). This is **AC-F11** in action. No provider block in your config means Fake.
- **`[LOCAL]`** — the location label. The `FakeProvider` is always local (`ProviderCapabilities::is_local = true`).
- **`language=Auto`** — language is resolved from the input prompt; without a prompt it stays `Auto`.
- **`permission_mode=Ask`** — the default permission mode for new runs.
- **`allowed_roots=`** — empty, because no `--workspace` flag was passed. Run with `--workspace /tmp/sakr-ws` to populate this list.

The Arabic variant (`--lang ar`):

```bash
./target/release/sakr-cli status --lang ar
```

prints Arabic session labels (see [`AGENTS.md` §7 (LANG-001..007)](../AGENTS.md)). Code, paths, and identifiers remain LTR within the RTL prose.

### 1.4 Set up a workspace

```bash
mkdir -p /tmp/sakr-ws
cat > /tmp/sakr-ws/main.rs <<'EOF'
fn main() {
    println!("hi");
}
EOF

cat > /tmp/sakr-ws/SAKR.md <<'EOF'
# Sakr project policy
- Be terse
- Do not leak secrets
- Never escalate privileges from project files
EOF
```

These two files exercise three things:

- `main.rs` is a normal workspace file the bounded read tools can find.
- `SAKR.md` is the harness's project instruction convention — when present, the context builder loads it with trust tag `ProjectInstruction` (i.e. **untrusted for policy**). You can verify by inspecting the `Context Preview:` output of `oneshot`.
- `AGENTS.md` would be treated the same way if present.

### 1.5 One-shot with bounded context

```bash
./target/release/sakr-cli oneshot \
    --workspace /tmp/sakr-ws \
    --prompt "summarize main.rs and quote SAKR.md" \
    --mode plan
```

Expected output:

```
Starting Sakr Agent session
mode=Plan
provider=Fake(fake-local) [LOCAL]
Context Preview: N items, M / M bytes, truncated=false
- [source=harness_policy] [trust=HarnessPolicy] [why=...] (X bytes)
- [source=user_task] [trust=UserMessage] [why=...] (Y bytes)
- [source=SAKR.md] [trust=ProjectInstruction] [why=...] (Z bytes)
```

Things to notice:

- **`mode=Plan`** — `--mode plan` was applied (lowest-permission mode; no edits, no command execution, no network).
- **`provider=Fake(fake-local) [LOCAL]`** — same FakeProvider as the status command.
- **`Context Preview:`** — the bounded context bundle, ordered by trust. `harness_policy` is always first; your prompt is second; project files follow with `ProjectInstruction` trust (untrusted for policy decisions per `AGENTS.md` §6).
- **The agent does not run.** `oneshot` here assembles context and prints a summary; the actual model turn and tool execution are wired by the orchestrator in M5+. For now, `step_provider` exists in `sakr-agent` (callable with a `FakeProvider` or `LocalHttpAdapter`) but is not invoked from `run_cli`.

### 1.6 Validate the default config

```bash
./target/release/sakr-cli validate-config
```

Expected: `Configuration is valid (schema_version=1).`

Internally this calls `SakrConfig::validate()`, which runs through:

- `schema_version == 1`
- `language ∈ {Auto, Ar, En}`
- `default_permission_mode ∈ {Plan, Ask, RestrictedAuto}`
- `privacy.allow_remote_provider ⇒ !offline_mode` (otherwise reject)
- `workspace.exclude_patterns` well-formed
- `provider` (if set): endpoint loopback or `allow_remote_provider = true`

### 1.7 Diagnostics

```bash
./target/release/sakr-cli diagnostics
```

Expected output (approximate):

```
diagnostics:
  telemetry=disabled
  offline_mode=false
  allow_remote_provider=false
  history_enabled=true
  config_dir=/home/.../config/sakr
  state_dir=/home/.../state/sakr
  allowed_roots_count=0
```

What it deliberately omits: any path, endpoint URL, model name, or env var value that could leak credentials or internal layout. `redact_secrets` masks common credential markers (`api_key=…`, `Bearer …`, `-----BEGIN … PRIVATE KEY-----`, etc.).

### 1.8 History

```bash
./target/release/sakr-cli history
```

Expected: nothing (or one or two entries if you've run things). The store is at `$(XDG_STATE_HOME)/sakr/history/` as JSONL, one file per run. `list` is the default; `--run-id <ID>` exports a single run's events redacted.

---

## 2. Provider configuration (when step 9 lands)

The `SakrConfig::provider` field is typed and validated, but `main.rs` currently uses `SakrConfig::default()`. Step 9 wires a TOML loader for `~/.config/sakr/config.toml` and per-project `.sakr/config.toml` overrides.

Once that lands, a minimal user config for the Ollama backend looks like this:

```toml
# ~/.config/sakr/config.toml

[provider]
kind = "ollama"
endpoint = "http://127.0.0.1:11434"
model = "qwen2.5-coder:7b"
# api_path defaults to "/api/chat"
# context_limit_tokens is optional; omit to skip the pre-send check
# request_timeout_seconds defaults to 60
[provider.capabilities]
supports_tools = true        # declared by you, not probed
supports_streaming = false   # ignored in M3; recorded for M5
```

Run `./target/release/sakr-cli status` after writing this and you should see:

```
provider=Ollama(qwen2.5-coder:7b) [LOCAL]
```

`[LOCAL]` because the endpoint is loopback. Change the endpoint to a public IP and you'll get a `not loopback` rejection from `SakrConfig::validate` (or, if you also set `privacy.allow_remote_provider = true`, you'll see `provider=Ollama(...) [REMOTE]`).

**To try a non-loopback endpoint explicitly:**

```toml
[privacy]
allow_remote_provider = true

[provider]
kind = "ollama"
endpoint = "http://192.168.1.10:11434"
model = "qwen2.5-coder:7b"
```

The endpoint now passes the loopback check (RFC-1918 private range), and `location_label()` returns `REMOTE`. This is **AC-F5**'s inverse: explicit opt-in for non-loopback.

**To exercise the loopback rejection** (AC-F4 surface at the CLI):

```bash
# Write a config with a non-loopback endpoint and allow_remote_provider = false
# then run:
./target/release/sakr-cli status
# Expected: error containing "not loopback"
```

---

## 3. Real HTTP through `LocalHttpAdapter` (mocked today, real tomorrow)

The `LocalHttpAdapter::next_turn` is fully implemented (AC-F6/F7/F8/F9/F10) but the CLI's `oneshot` mode does not yet invoke it. The integration suite uses `mockito` to stand up a fake Ollama endpoint in-process — every test runs offline, no Ollama required.

### 3.1 Run the suite

```bash
cargo test --workspace
```

You should see:

```
test result: ok. 26 passed; ...   sakr-providers (LocalHttpAdapter unit tests incl. mockito)
test result: ok. 14 passed; ...   sakr-storage
test result: ok.  6 passed; ...   sakr-core
test result: ok.  3 passed; ...   m1_safety_tests (step_provider with FakeProvider)
test result: ok.  3 passed; ...   m2_workspace_and_cli_tests
test result: ok.  6 passed; ...   m3_local_provider_tests (CLI dispatch + Ollama config)
```

51 → 58 tests, depending on where the milestone stands. The new ones are in `crates/sakr-cli/tests/m3_local_provider_tests.rs`.

### 3.2 What each M3 test proves

| Test | AC |
|---|---|
| `next_turn_returns_text_on_successful_response` | happy path (2xx + assistant text) |
| `next_turn_maps_5xx_to_http_status` | **AC-F6** (no fallback) |
| `next_turn_maps_connection_refused_to_connection_failed` | **AC-F7** (no fallback) |
| `next_turn_maps_malformed_json_to_malformed_response` | **AC-F8** |
| `next_turn_degrades_safely_on_unsupported_tool_calls` | **AC-F9** |
| `next_turn_emits_tool_call_when_supported` | supported path |
| `next_turn_rejects_context_too_large_before_sending` | **AC-F10** (pre-send) |
| `next_turn_maps_ollama_context_error_response` | response-side context check |
| `local_http_adapter_default_api_path_is_chat` | default route is `/api/chat` |
| `local_http_adapter_custom_api_path_hits_expected_route` | `/v1/chat/completions` for OpenAI-compat |
| `local_http_adapter_messages_buffer_round_trip` | enqueue/clear |
| `both_adapters_implement_provider` | trait dispatch through `&dyn Provider` |
| `provider_field_absent_defaults_to_fake` | **AC-F11** |
| `fake_provider_unchanged_when_explicitly_selected` | **AC-F1** |
| `status_command_shows_ollama_kind_model_and_local_label` | **AC-F12** (Ollama) |
| `status_command_shows_fake_kind_when_provider_is_fake` | **AC-F12** (Fake regression) |
| `oneshot_summary_uses_ollama_metadata_when_configured` | oneshot label uses real metadata |
| `non_loopback_ollama_with_allow_remote_false_is_rejected_at_validation` | **AC-F5** at CLI surface |

### 3.3 Smoke test against a real Ollama (when the CLI orchestrator is wired)

This is the manual smoke test documented in the M3 plan §5. Steps:

1. Install Ollama: <https://ollama.com/download>.
2. `ollama pull qwen2.5-coder:7b`.
3. Write the user config from §2 of this guide.
4. `./target/release/sakr-cli status` → expect `provider=Ollama(qwen2.5-coder:7b) [LOCAL]`.
5. `./target/release/sakr-cli oneshot --workspace /tmp/sakr-ws --prompt "say hi"` → expect a real-model text response. **This step is gated on M3 step 8/9 wiring the orchestrator through `run_cli`.** Until then, the oneshot summary prints but the model turn is not invoked.

---

## 4. Troubleshooting quick reference

| Symptom | Likely cause |
|---|---|
| `unsupported command 'X'` | command is not one of `interactive`, `oneshot`, `status`, `diagnostics`, `history`, `validate-config`, `help` |
| `Configuration is invalid: ...` | `SakrConfig::validate()` rejected the in-memory config (see §1.6 for what it checks) |
| `--workspace requires a path` | you passed `--workspace` without a value, or the value was the next flag |
| `unknown argument 'X'` | typo, or a flag the CLI doesn't recognize |
| Status shows `provider=Ollama(...) [REMOTE]` | you set `privacy.allow_remote_provider = true` and the endpoint is non-loopback |
| Status shows `provider=Fake(fake-local) [LOCAL]` despite an Ollama config | the binary is still constructing `SakrConfig::default()` (step 9 will fix this) |
| `cargo fmt --check` fails | run `cargo fmt` then re-check; the formatter is the source of truth |
| `cargo clippy ... -D warnings` fails | the workspace lints are strict; check the warning and either fix or `#[allow(...)]` with a justification comment |

---

## 5. What is intentionally not in this guide

- **A real Ollama turn through the CLI** — needs step 8 (audit events for Ollama-backed runs) and step 9 (TOML config loader). Until then, the only way to exercise a real HTTP request is to use `LocalHttpAdapter` directly from a Rust program or test.
- **Tool execution** — `run_cmd` and `read_file` schemas are in place (visible in `ToolSpec`); the CLI doesn't dispatch them yet.
- **Streaming** — out of scope per `docs/decisions.md` D-002.
- **Cancellation** — out of scope per `docs/decisions.md` D-002; runs are bounded by `RunLimits` only.
- **MCP / subagents / worktrees / GUI** — all M5+ or M7+ per `AGENTS.md` §12 and `docs/decisions.md`.

If you need any of those, the spec point to start at is `AGENTS.md` §12 (milestone map).
