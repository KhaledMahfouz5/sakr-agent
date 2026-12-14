//! Line-oriented CLI for Sakr Agent (`sakr`) with interactive, one-shot,
//! diagnostics, history, and config validation subcommands (`CLI-001`–`CLI-007`, `PRIV-010`)[cite: 1].

use sakr_agent::{build_bounded_context, format_prose_output, localized_message, resolve_language};
use sakr_core::{redact_secrets, LanguageMode, PermissionMode};
use sakr_providers::{FakeProvider, LocalHttpAdapter, Provider, ProviderError};
use sakr_storage::{ProviderConfig, RunHistoryStore, SakrConfig, StoragePaths};
use sakr_tools::{list_files_bounded, read_file_bounded, search_files_bounded, WorkspaceGuard};
use std::path::PathBuf;

/// Parsed CLI invocation for Milestone 2 (`CLI-001`–`CLI-007`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    /// Subcommand or mode (`interactive`, `oneshot`, `status`, `diagnostics`, `history`, `validate-config`).
    pub command: String,
    /// Optional workspace path passed via `--workspace`.
    pub workspace: Option<PathBuf>,
    /// Optional prompt for one-shot mode (`--prompt`).
    pub prompt: Option<String>,
    /// Optional language override (`auto` | `ar` | `en`).
    pub language: Option<LanguageMode>,
    /// Optional permission mode override (`plan` | `ask` | `restricted-auto`).
    pub permission_mode: Option<PermissionMode>,
    /// Optional search query for context/search inspection.
    pub query: Option<String>,
    /// Optional run ID for history export/delete.
    pub run_id: Option<String>,
    /// Whether to disable RTL marks and use plain-text fallback (`LANG-005`)[cite: 1].
    pub plain_text: bool,
    /// Whether to disable history persistence (`PRIV-007`)[cite: 1].
    pub no_history: bool,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            command: "interactive".to_string(),
            workspace: None,
            prompt: None,
            language: None,
            permission_mode: None,
            query: None,
            run_id: None,
            plain_text: false,
            no_history: false,
        }
    }
}

/// Parses command-line arguments deterministically without external flag magic (`CLI-001`–`CLI-007`)[cite: 1].
pub fn parse_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let _bin = iter.next();
    let mut parsed = CliArgs::default();

    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "interactive" | "oneshot" | "status" | "diagnostics" | "history"
            | "validate-config" => {
                parsed.command = arg.as_ref().to_string();
            }
            "--workspace" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--workspace requires a path".to_string())?;
                parsed.workspace = Some(PathBuf::from(val.as_ref()));
            }
            "--prompt" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--prompt requires text".to_string())?;
                parsed.prompt = Some(val.as_ref().to_string());
            }
            "--lang" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--lang requires auto|ar|en".to_string())?;
                parsed.language = match val.as_ref() {
                    "auto" => Some(LanguageMode::Auto),
                    "ar" => Some(LanguageMode::Ar),
                    "en" => Some(LanguageMode::En),
                    other => return Err(format!("invalid --lang '{other}'")),
                };
            }
            "--mode" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--mode requires plan|ask|restricted-auto".to_string())?;
                parsed.permission_mode = match val.as_ref() {
                    "plan" => Some(PermissionMode::Plan),
                    "ask" => Some(PermissionMode::Ask),
                    "restricted-auto" => Some(PermissionMode::RestrictedAuto),
                    other => return Err(format!("invalid --mode '{other}'")),
                };
            }
            "--query" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--query requires a search string".to_string())?;
                parsed.query = Some(val.as_ref().to_string());
            }
            "--run-id" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--run-id requires an identifier".to_string())?;
                parsed.run_id = Some(val.as_ref().to_string());
            }
            "--plain-text" => {
                parsed.plain_text = true;
            }
            "--no-history" => {
                parsed.no_history = true;
            }
            "--help" | "-h" => {
                parsed.command = "help".to_string();
            }
            other => {
                return Err(format!("unknown argument '{other}'"));
            }
        }
    }

    Ok(parsed)
}

/// Executes a CLI command and returns clean output lines without mutating global state (`CLI-002`–`CLI-007`)[cite: 1].
pub fn run_cli(args: &CliArgs, cfg: &SakrConfig, paths: &StoragePaths) -> Result<String, String> {
    if args.command == "help" {
        return Ok(
            "sakr <interactive|oneshot|status|diagnostics|history|validate-config> [--workspace <DIR>] [--prompt <TEXT>] [--lang auto|ar|en] [--mode plan|ask|restricted-auto] [--query <STR>] [--run-id <ID>] [--plain-text] [--no-history]"
                .to_string(),
        );
    }

    cfg.validate().map_err(|e| redact_secrets(&e.to_string()))?;

    let mut effective_cfg = cfg.clone();
    if let Some(lang) = args.language {
        effective_cfg.language = lang;
    }
    if let Some(mode) = args.permission_mode {
        effective_cfg.default_permission_mode = mode;
    }
    if args.no_history {
        effective_cfg.history.enabled = false;
    }

    let mut roots = effective_cfg.workspace.roots.clone();
    if let Some(ws) = &args.workspace {
        roots.push(ws.clone());
    }

    let eff_lang = resolve_language(effective_cfg.language, args.prompt.as_deref().unwrap_or(""));
    let rtl_enabled = !args.plain_text;

    match args.command.as_str() {
        "validate-config" => Ok("Configuration is valid (schema_version=1).".to_string()),
        "status" => {
            let offline_label = if effective_cfg.privacy.offline_mode {
                localized_message(eff_lang, "offline_on")
            } else {
                localized_message(eff_lang, "offline_off")
            };
            let roots_display = if roots.is_empty() {
                localized_message(eff_lang, "no_roots").to_string()
            } else {
                roots
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            // Build the configured provider so status reflects real metadata.
            // `cfg.validate()` already ran at the top of `run_cli`, so a
            // non-loopback endpoint would have been rejected earlier.
            let provider =
                build_provider(&effective_cfg).map_err(|e| redact_secrets(&e.to_string()))?;
            let kind = match effective_cfg.provider {
                None | Some(ProviderConfig::Fake) => "Fake",
                Some(ProviderConfig::Ollama { .. }) => "Ollama",
            };
            let provider_label = format!("{kind}({})", provider.model_name());
            let raw = format!(
                "{}\nprovider={} [{}]\nlanguage={:?}\npermission_mode={}\n{}\nallowed_roots={}",
                localized_message(eff_lang, "session_start"),
                provider_label,
                provider.location_label(),
                effective_cfg.language,
                effective_cfg.default_permission_mode,
                offline_label,
                roots_display
            );
            Ok(format_prose_output(&raw, eff_lang, rtl_enabled))
        }
        "diagnostics" => {
            let report = format!(
                "diagnostics:\n  telemetry={}\n  offline_mode={}\n  allow_remote_provider={}\n  history_enabled={}\n  config_dir={}\n  state_dir={}\n  allowed_roots_count={}",
                effective_cfg.privacy.telemetry,
                effective_cfg.privacy.offline_mode,
                effective_cfg.privacy.allow_remote_provider,
                effective_cfg.history.enabled,
                paths.config_dir.display(),
                paths.state_dir.display(),
                roots.len()
            );
            Ok(redact_secrets(&report))
        }
        "history" => {
            let store = RunHistoryStore::new(paths.history_dir(), effective_cfg.history.clone());
            if let Some(id) = &args.run_id {
                let exported = store
                    .export_run_redacted(id)
                    .map_err(|e| redact_secrets(&e.to_string()))?;
                Ok(redact_secrets(&exported))
            } else {
                let runs = store
                    .list_runs()
                    .map_err(|e| redact_secrets(&e.to_string()))?;
                let lines = runs
                    .into_iter()
                    .map(|r| format!("run_id={} events={}", r.run_id, r.event_count))
                    .collect::<Vec<_>>();
                Ok(lines.join("\n"))
            }
        }
        "oneshot" | "interactive" => {
            let prompt = args
                .prompt
                .clone()
                .unwrap_or_else(|| "inspect workspace".to_string());

            if roots.is_empty() {
                return Err(localized_message(eff_lang, "no_roots").to_string());
            }

            let guard = WorkspaceGuard::from_roots(
                roots.clone(),
                effective_cfg.workspace.exclude_patterns.clone(),
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;

            let bundle = build_bounded_context(
                &guard,
                &prompt,
                &[],
                args.query.as_deref(),
                effective_cfg.limits.max_context_bytes,
                effective_cfg.limits.max_tool_output_bytes,
            );

            // Build the configured provider; the resulting metadata drives
            // the summary line. (`cfg.validate()` already enforced loopback
            // for non-`None` providers, so `build_provider` cannot fail here
            // for a config-level reason.)
            let provider =
                build_provider(&effective_cfg).map_err(|e| redact_secrets(&e.to_string()))?;
            let kind = match effective_cfg.provider {
                None | Some(ProviderConfig::Fake) => "Fake",
                Some(ProviderConfig::Ollama { .. }) => "Ollama",
            };
            let provider_label = format!("{kind}({})", provider.model_name());

            let summary = format!(
                "{}\nmode={}\nprovider={} [{}]\n{}",
                localized_message(eff_lang, "session_start"),
                effective_cfg.default_permission_mode,
                provider_label,
                provider.location_label(),
                bundle.preview()
            );
            Ok(format_prose_output(&summary, eff_lang, rtl_enabled))
        }
        other => Err(format!("unsupported command '{other}'")),
    }
}

/// Helper for bounded read-only file inspection used by tests and callers.
pub fn inspect_workspace_file(
    guard: &WorkspaceGuard,
    rel_path: &str,
    max_bytes: usize,
) -> Result<String, String> {
    read_file_bounded(guard, rel_path, max_bytes)
        .map(|r| r.content)
        .map_err(|e| redact_secrets(&e.to_string()))
}

/// Helper for bounded directory listing used by tests and callers.
pub fn inspect_workspace_dir(
    guard: &WorkspaceGuard,
    rel_dir: &str,
    max_entries: usize,
) -> Result<Vec<String>, String> {
    list_files_bounded(guard, rel_dir, max_entries)
        .map(|r| r.entries)
        .map_err(|e| redact_secrets(&e.to_string()))
}

/// Helper for bounded text search used by tests and callers.
pub fn search_workspace_text(
    guard: &WorkspaceGuard,
    rel_dir: &str,
    query: &str,
    max_matches: usize,
) -> Result<usize, String> {
    search_files_bounded(guard, rel_dir, query, max_matches, 64_000)
        .map(|r| r.matches.len())
        .map_err(|e| redact_secrets(&e.to_string()))
}

/// Constructs the configured provider from `SakrConfig` (`docs/milestones/M3.md`
/// §2.3, step 6). Defaults to `FakeProvider` when `provider` is `None` (per
/// AC-F11); maps `ProviderConfig::Ollama { .. }` fields one-to-one onto
/// `LocalHttpAdapter::new`. Construction errors (e.g. non-loopback endpoint
/// reaching this layer) are surfaced as `ProviderError`.
pub fn build_provider(cfg: &SakrConfig) -> Result<Box<dyn Provider>, ProviderError> {
    match cfg.provider.as_ref() {
        None => Ok(Box::new(FakeProvider::new("fake-local", Vec::new()))),
        Some(ProviderConfig::Fake) => Ok(Box::new(FakeProvider::new("fake-local", Vec::new()))),
        Some(ProviderConfig::Ollama {
            endpoint,
            model,
            api_path,
            context_limit_tokens,
            request_timeout_seconds,
            capabilities,
        }) => {
            let adapter = LocalHttpAdapter::new(
                endpoint.clone(),
                model.clone(),
                *request_timeout_seconds,
                capabilities.supports_tools,
                capabilities.supports_streaming,
                *context_limit_tokens,
                api_path.clone(),
            )?;
            Ok(Box::new(adapter))
        }
    }
}
