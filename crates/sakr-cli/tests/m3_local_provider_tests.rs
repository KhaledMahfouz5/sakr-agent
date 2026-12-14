//! M3 integration tests: provider selection through `SakrConfig` and CLI
//! (`docs/milestones/M3.md` §4 — AC-F1, AC-F11, AC-F12, plus a structural check).

use sakr_cli::{parse_args, run_cli};
use sakr_storage::{ProviderCapabilitiesOverride, ProviderConfig, SakrConfig, StoragePaths};
use std::fs;
use std::path::PathBuf;

fn make_temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_paths() -> StoragePaths {
    StoragePaths::resolve(|_| Some("/tmp/sakr-m3-xdg".to_string()))
}

fn cfg_with_provider(provider: Option<ProviderConfig>) -> SakrConfig {
    SakrConfig {
        provider,
        ..Default::default()
    }
}

/// AC-F11: `provider = None` in TOML → defaults to Fake, no warnings.
#[test]
fn provider_field_absent_defaults_to_fake() {
    let ws = make_temp_dir("sakr-m3-none");
    fs::write(ws.join("README.md"), "test\n").unwrap();

    let cfg = SakrConfig::default(); // provider = None
    let args = parse_args([
        "sakr",
        "oneshot",
        "--workspace",
        ws.to_str().unwrap(),
        "--prompt",
        "check workspace",
    ])
    .unwrap();
    let paths = make_paths();

    let out = run_cli(&args, &cfg, &paths).expect("provider=None must succeed");

    // AC-F11 expectation: defaults to FakeProvider and produces the same
    // metadata shape as AC-F1's explicit `ProviderConfig::Fake`.
    assert!(out.contains("provider=Fake(fake-local)"), "got: {out}");
    assert!(out.contains("[LOCAL]"), "got: {out}");

    let _ = fs::remove_dir_all(&ws);
}

/// AC-F1: `provider = Fake` in TOML → behavior identical to M2.
#[test]
fn fake_provider_unchanged_when_explicitly_selected() {
    let ws = make_temp_dir("sakr-m3-fake");
    fs::write(ws.join("README.md"), "test\n").unwrap();

    let cfg = cfg_with_provider(Some(ProviderConfig::Fake));
    let args = parse_args([
        "sakr",
        "oneshot",
        "--workspace",
        ws.to_str().unwrap(),
        "--prompt",
        "check workspace",
    ])
    .unwrap();
    let paths = make_paths();

    let out = run_cli(&args, &cfg, &paths).expect("provider=Fake must succeed");

    // Same provider label as AC-F11: explicit and implicit `Fake` are
    // observationally identical (the whole point of AC-F1).
    assert!(out.contains("provider=Fake(fake-local)"), "got: {out}");
    assert!(out.contains("[LOCAL]"), "got: {out}");
    assert!(out.contains("Context Preview:"), "got: {out}");

    let _ = fs::remove_dir_all(&ws);
}

/// AC-F12: `status` shows the configured provider kind, model name, and
/// `LOCAL`/`REMOTE` label for an Ollama-backed config.
#[test]
fn status_command_shows_ollama_kind_model_and_local_label() {
    let cfg = cfg_with_provider(Some(ProviderConfig::Ollama {
        endpoint: "http://127.0.0.1:1".to_string(), // loopback (loopback check); not contacted
        model: "qwen2.5-coder:7b".to_string(),
        api_path: None,
        context_limit_tokens: None,
        request_timeout_seconds: None,
        capabilities: ProviderCapabilitiesOverride::default(),
    }));

    let args = parse_args(["sakr", "status"]).unwrap();
    let paths = make_paths();

    let out = run_cli(&args, &cfg, &paths).expect("status with Ollama provider must succeed");

    assert!(
        out.contains("provider=Ollama(qwen2.5-coder:7b)"),
        "got: {out}"
    );
    assert!(out.contains("[LOCAL]"), "got: {out}");
}

/// AC-F12 (complementary): `status` also reflects `provider = Fake` so the
/// CLI's surface is consistent across provider kinds.
#[test]
fn status_command_shows_fake_kind_when_provider_is_fake() {
    let cfg = cfg_with_provider(Some(ProviderConfig::Fake));
    let args = parse_args(["sakr", "status"]).unwrap();
    let paths = make_paths();

    let out = run_cli(&args, &cfg, &paths).expect("status with Fake provider must succeed");
    assert!(out.contains("provider=Fake(fake-local)"), "got: {out}");
    assert!(out.contains("[LOCAL]"), "got: {out}");
}

/// Oneshot with an Ollama-backed config: the provider label is reflected in
/// the summary even though no model turn is executed (one-shot CLI doesn't
/// call `step_provider` in M3 — that's wired by the orchestrator).
#[test]
fn oneshot_summary_uses_ollama_metadata_when_configured() {
    let ws = make_temp_dir("sakr-m3-oneshot-ollama");
    fs::write(ws.join("README.md"), "test\n").unwrap();

    let cfg = cfg_with_provider(Some(ProviderConfig::Ollama {
        endpoint: "http://127.0.0.1:1".to_string(),
        model: "qwen2.5-coder:7b".to_string(),
        api_path: Some("/v1/chat/completions".to_string()),
        context_limit_tokens: Some(8192),
        request_timeout_seconds: Some(30),
        capabilities: ProviderCapabilitiesOverride {
            supports_tools: Some(true),
            supports_streaming: Some(false),
        },
    }));

    let args = parse_args([
        "sakr",
        "oneshot",
        "--workspace",
        ws.to_str().unwrap(),
        "--prompt",
        "list files",
    ])
    .unwrap();
    let paths = make_paths();

    let out = run_cli(&args, &cfg, &paths).expect("Ollama-backed oneshot must succeed");
    assert!(
        out.contains("provider=Ollama(qwen2.5-coder:7b)"),
        "got: {out}"
    );
    assert!(out.contains("[LOCAL]"), "got: {out}");

    let _ = fs::remove_dir_all(&ws);
}

/// Non-loopback Ollama endpoint with `allow_remote_provider = false` is
/// rejected at `cfg.validate()` (which runs at the top of `run_cli`).
/// This is the AC-F5 surface at the CLI layer.
#[test]
fn non_loopback_ollama_with_allow_remote_false_is_rejected_at_validation() {
    let mut cfg = cfg_with_provider(Some(ProviderConfig::Ollama {
        endpoint: "http://203.0.113.1:11434".to_string(),
        model: "m".to_string(),
        api_path: None,
        context_limit_tokens: None,
        request_timeout_seconds: None,
        capabilities: ProviderCapabilitiesOverride::default(),
    }));
    cfg.privacy.allow_remote_provider = false;

    let args = parse_args(["sakr", "status"]).unwrap();
    let paths = make_paths();

    let err = run_cli(&args, &cfg, &paths).expect_err("non-loopback must be rejected");
    assert!(
        err.contains("not loopback") || err.contains("loopback"),
        "expected loopback-rejection error; got: {err}"
    );
}
