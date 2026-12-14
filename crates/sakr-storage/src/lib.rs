//! Configuration schema, non-weakening project config merge, XDG path resolution,
//! run history management, and append-only audit log helpers (`EXT-001`, `EXT-002`,
//! `PRIV-004`–`PRIV-007`, `LOG-003`–`LOG-006`).

use sakr_core::{AuditEvent, LanguageMode, PermissionMode, RunLimits, TrustLevel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Current configuration schema version (`EXT-001`).
pub const CURRENT_CONFIG_SCHEMA_VERSION: u32 = 1;

/// Storage, history, and configuration errors.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Configuration schema or field validation failure.
    #[error("invalid configuration ({lang_hint}): {message}")]
    InvalidConfig {
        /// Language hint (`ar` or `en`).
        lang_hint: &'static str,
        /// Actionable validation error message.
        message: String,
    },
    /// Requested run record was not found.
    #[error("run history entry '{run_id}' not found")]
    RunNotFound {
        /// Missing run identifier.
        run_id: String,
    },
    /// Filesystem I/O error.
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Serialization or deserialization error.
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Privacy settings (`Section 11`, `PRIV-001`–`PRIV-003`)[cite: 1].
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyConfig {
    /// Must remain false in MVP (`PRIV-001`)[cite: 1].
    pub telemetry: bool,
    /// Blocks non-local provider endpoints and network requests when true (`PRIV-002`)[cite: 1].
    pub offline_mode: bool,
    /// Explicitly allows remote provider configuration (`PRIV-003`)[cite: 1].
    pub allow_remote_provider: bool,
}

/// History settings (`Section 11`, `PRIV-005`–`PRIV-007`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryConfig {
    /// Whether run history is enabled.
    pub enabled: bool,
    /// Retention period in days (default 30).
    pub retention_days: u32,
    /// Whether full prompts/file contents are stored (false by default).
    pub include_full_content: bool,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_days: 30,
            include_full_content: false,
        }
    }
}

/// Workspace configuration (`Section 11`, `TOOL-004`, `TOOL-005`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// Explicitly allowed workspace roots.
    pub roots: Vec<PathBuf>,
    /// Secret-like exclusion patterns.
    pub exclude_patterns: Vec<String>,
}

impl Default for WorkspaceConfig {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            exclude_patterns: vec![
                ".env".to_string(),
                ".env.*".to_string(),
                "**/*.pem".to_string(),
                "**/*.key".to_string(),
                "**/.ssh/**".to_string(),
            ],
        }
    }
}

/// Shell execution settings (`Section 11`, `TOOL-006`–`TOOL-007`)[cite: 1].
///
/// Decision note on `HOME`: `HOME` is omitted from the default allowlist so
/// child commands do not automatically inspect user-wide dotfiles unless
/// explicitly added by the user and tested for exposure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellConfig {
    /// Whether child commands inherit full parent environment (false by default).
    pub inherit_environment: bool,
    /// Minimal environment variable allowlist passed to child processes.
    pub environment_allowlist: Vec<String>,
    /// Network posture for shell commands (`"deny"` | `"ask"`).
    pub network: String,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            inherit_environment: false,
            environment_allowlist: vec![
                "PATH".to_string(),
                "LANG".to_string(),
                "LC_ALL".to_string(),
                "TERM".to_string(),
            ],
            network: "ask".to_string(),
        }
    }
}

/// User-declared provider configuration (`MODEL-001`, `MODEL-002`, M3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ProviderConfig {
    /// In-process scripted provider used for tests and offline mode.
    Fake,
    /// Local HTTP provider speaking the Ollama `/api/chat` shape
    /// (also compatible with OpenAI-compatible local servers).
    Ollama {
        /// Loopback endpoint, e.g. `http://127.0.0.1:11434`.
        endpoint: String,
        /// Model name as the server expects it, e.g. `qwen2.5-coder:7b`.
        model: String,
        /// API path; defaults to `/api/chat`.
        api_path: Option<String>,
        /// Declared context-window cap; if set, oversized requests are rejected locally.
        context_limit_tokens: Option<usize>,
        /// Per-request timeout; defaults to 60 seconds.
        request_timeout_seconds: Option<u64>,
        /// User-declared capabilities. Fields unset default to the conservative value.
        capabilities: ProviderCapabilitiesOverride,
    },
}

/// Lets the user declare what the provider can do, instead of having Sakr Agent probe it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilitiesOverride {
    /// Whether the provider supports structured tool calling.
    pub supports_tools: Option<bool>,
    /// Recorded for M5; ignored in M3.
    pub supports_streaming: Option<bool>,
}

/// Returns true when the endpoint URL's host is a loopback address.
/// Loopback means `127.0.0.0/8`, `::1`, or `localhost`. Private RFC-1918 ranges
/// are intentionally NOT considered loopback; they require `privacy.allow_remote_provider = true`.
/// Refined with the `url` crate in M3 step 3; this conservative string check is correct
/// for the canonical forms a TOML config will contain.
fn endpoint_is_loopback(endpoint: &str) -> bool {
    let after_scheme = endpoint
        .strip_prefix("http://")
        .or_else(|| endpoint.strip_prefix("https://"))
        .unwrap_or(endpoint);
    let host_end = after_scheme.find([':', '/']).unwrap_or(after_scheme.len());
    let host_with_brackets = &after_scheme[..host_end];
    let host = host_with_brackets
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host_with_brackets);
    let host_lower = host.to_ascii_lowercase();
    host_lower == "localhost" || host_lower == "::1" || host_lower.starts_with("127.")
}

/// Top-level Sakr Agent configuration (`Section 11`, `EXT-001`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SakrConfig {
    /// Schema version for forward/backward compatibility checks.
    pub schema_version: u32,
    /// Response language setting (`auto` | `ar` | `en`).
    pub language: LanguageMode,
    /// Default permission mode (`plan` | `ask` | `restricted-auto`).
    pub default_permission_mode: PermissionMode,
    /// Privacy configuration.
    pub privacy: PrivacyConfig,
    /// History configuration.
    pub history: HistoryConfig,
    /// Workspace configuration.
    pub workspace: WorkspaceConfig,
    /// Resource and loop limits.
    pub limits: RunLimits,
    /// Shell runner configuration.
    pub shell: ShellConfig,
    /// Provider configuration. `None` means use the in-process `FakeProvider`
    /// (preserves M0–M2 behavior for tests and CI; see M3 AC-F11).
    pub provider: Option<ProviderConfig>,
}

impl Default for SakrConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_CONFIG_SCHEMA_VERSION,
            language: LanguageMode::Auto,
            default_permission_mode: PermissionMode::Ask,
            privacy: PrivacyConfig::default(),
            history: HistoryConfig::default(),
            workspace: WorkspaceConfig::default(),
            limits: RunLimits::default(),
            shell: ShellConfig::default(),
            provider: None,
        }
    }
}

impl SakrConfig {
    /// Validates configuration invariants and fails with a localized actionable error (`EXT-001`)[cite: 1].
    pub fn validate(&self) -> Result<(), StorageError> {
        let lang_hint = match self.language {
            LanguageMode::Ar => "ar",
            LanguageMode::En | LanguageMode::Auto => "en",
        };

        if self.schema_version != CURRENT_CONFIG_SCHEMA_VERSION {
            let msg = match self.language {
                LanguageMode::Ar => format!(
                    "إصدار مخطط الإعدادات {} غير مدعوم؛ الإصدار المطلوب هو {}. راجع وثائق الترقية.",
                    self.schema_version, CURRENT_CONFIG_SCHEMA_VERSION
                ),
                _ => format!(
                    "unsupported config schema_version {}; expected {}. Update schema_version or migrate config.",
                    self.schema_version, CURRENT_CONFIG_SCHEMA_VERSION
                ),
            };
            return Err(StorageError::InvalidConfig {
                lang_hint,
                message: msg,
            });
        }

        if self.privacy.telemetry {
            let msg = match self.language {
                LanguageMode::Ar => {
                    "يجب أن تبقى قيمة privacy.telemetry تساوي false في هذا الإصدار؛ عطّل القياس عن بُعد."
                        .to_string()
                }
                _ => {
                    "privacy.telemetry must remain false in MVP; set privacy.telemetry = false."
                        .to_string()
                }
            };
            return Err(StorageError::InvalidConfig {
                lang_hint,
                message: msg,
            });
        }

        if self.limits.max_model_turns == 0 || self.limits.max_tool_calls == 0 {
            let msg = match self.language {
                LanguageMode::Ar => {
                    "يجب أن تكون حدود max_model_turns و max_tool_calls أكبر من صفر.".to_string()
                }
                _ => "limits.max_model_turns and limits.max_tool_calls must be greater than zero."
                    .to_string(),
            };
            return Err(StorageError::InvalidConfig {
                lang_hint,
                message: msg,
            });
        }

        if let Some(ProviderConfig::Ollama { endpoint, .. }) = &self.provider {
            if !endpoint_is_loopback(endpoint) {
                let reject_reason: Option<(&str, &str)> = if self.privacy.offline_mode {
                    Some((
                        "provider endpoint is not loopback; offline_mode rejects non-local providers",
                        "نقطة نهاية المزود ليست محلية؛ وضع عدم الاتصال يرفض المزودات غير المحلية",
                    ))
                } else if !self.privacy.allow_remote_provider {
                    Some((
                        "provider endpoint is not loopback; privacy.allow_remote_provider = false",
                        "نقطة نهاية المزود ليست محلية؛ privacy.allow_remote_provider = false",
                    ))
                } else {
                    None
                };
                if let Some((en_msg, ar_msg)) = reject_reason {
                    let msg = match self.language {
                        LanguageMode::Ar => format!("{ar_msg}: {endpoint}"),
                        _ => format!("{en_msg}: {endpoint}"),
                    };
                    return Err(StorageError::InvalidConfig {
                        lang_hint,
                        message: msg,
                    });
                }
            }
        }

        Ok(())
    }

    /// Parses TOML text and validates it.
    pub fn from_toml_str(raw: &str) -> Result<Self, StorageError> {
        let cfg: Self = toml::from_str(raw).map_err(|e| StorageError::InvalidConfig {
            lang_hint: "en",
            message: format!("failed to parse TOML configuration: {e}"),
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Merges untrusted project-level overrides without allowing project config
    /// to weaken user-level privacy or permission policies (`EXT-002`, `EXT-004`)[cite: 1].
    ///
    /// `requested_provider` applies the same tightening-only rule to the M3 provider field:
    /// project config may set `Fake`, match the user's existing provider, or add a new
    /// provider only if its endpoint is loopback. It cannot widen a loopback endpoint to a
    /// non-loopback one, change provider kind, or remove an existing provider.
    pub fn merge_untrusted_project_override(
        &self,
        project_language: Option<LanguageMode>,
        requested_offline_mode: Option<bool>,
        requested_allow_remote: Option<bool>,
        requested_mode: Option<PermissionMode>,
        requested_provider: Option<&ProviderConfig>,
    ) -> Self {
        let mut merged = self.clone();

        if let Some(lang) = project_language {
            merged.language = lang;
        }

        // Project config may only tighten offline_mode (turn it on), never turn it off.
        if requested_offline_mode == Some(true) {
            merged.privacy.offline_mode = true;
        }

        // Project config may never enable remote providers when user forbids them.
        if requested_allow_remote == Some(false) {
            merged.privacy.allow_remote_provider = false;
        }

        // Project config may only tighten permission mode (e.g., toward Plan/Ask), never elevate.
        if let Some(proj_mode) = requested_mode {
            merged.default_permission_mode = match (merged.default_permission_mode, proj_mode) {
                (PermissionMode::Plan, _) | (_, PermissionMode::Plan) => PermissionMode::Plan,
                (PermissionMode::Ask, _) | (_, PermissionMode::Ask) => PermissionMode::Ask,
                (PermissionMode::RestrictedAuto, PermissionMode::RestrictedAuto) => {
                    PermissionMode::RestrictedAuto
                }
            };
        }

        // Provider: project may only narrow (tighten) or match; never widen endpoint scope
        // (§CTX-004, threat-model S-11). Adding a provider is allowed only if its endpoint
        // is loopback; otherwise the user's existing setting is preserved.
        if let Some(proj_provider) = requested_provider {
            let accept = match (&merged.provider, proj_provider) {
                (None, ProviderConfig::Fake) => true,
                (None, ProviderConfig::Ollama { endpoint, .. }) => endpoint_is_loopback(endpoint),
                (Some(ProviderConfig::Fake), ProviderConfig::Fake) => true,
                (
                    Some(ProviderConfig::Ollama { endpoint: u_ep, .. }),
                    ProviderConfig::Ollama { endpoint: p_ep, .. },
                ) => u_ep == p_ep,
                _ => false,
            };
            if accept {
                merged.provider = Some(proj_provider.clone());
            }
        }

        merged
    }
}

/// XDG-aligned local storage paths (`PRIV-004`, `Section 6.4`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePaths {
    /// Configuration directory (`$XDG_CONFIG_HOME/sakr` or `~/.config/sakr`).
    pub config_dir: PathBuf,
    /// Data directory (`$XDG_DATA_HOME/sakr` or `~/.local/share/sakr`).
    pub data_dir: PathBuf,
    /// State/audit directory (`$XDG_STATE_HOME/sakr` or `~/.local/state/sakr`).
    pub state_dir: PathBuf,
    /// Cache directory (`$XDG_CACHE_HOME/sakr` or `~/.cache/sakr`).
    pub cache_dir: PathBuf,
}

impl StoragePaths {
    /// Resolves XDG directories using `env_lookup` (injectable for deterministic tests).
    pub fn resolve<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let home = lookup("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let config_base = lookup("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let data_base = lookup("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        let state_base = lookup("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("state"));
        let cache_base = lookup("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));

        Self {
            config_dir: config_base.join("sakr"),
            data_dir: data_base.join("sakr"),
            state_dir: state_base.join("sakr"),
            cache_dir: cache_base.join("sakr"),
        }
    }

    /// Ensures directories exist with restrictive `0700` permissions on Unix (`PRIV-004`)[cite: 1].
    pub fn ensure_dirs(&self) -> Result<(), StorageError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.state_dir,
            &self.cache_dir,
        ] {
            fs::create_dir_all(dir)?;
            set_restrictive_dir_perms(dir)?;
        }
        Ok(())
    }

    /// Directory where run history JSONL files are stored.
    pub fn history_dir(&self) -> PathBuf {
        self.data_dir.join("history")
    }
}

#[cfg(unix)]
fn set_restrictive_dir_perms(path: &Path) -> Result<(), StorageError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_restrictive_dir_perms(_path: &Path) -> Result<(), StorageError> {
    Ok(())
}

#[cfg(unix)]
fn set_restrictive_file_perms(path: &Path) -> Result<(), StorageError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_restrictive_file_perms(_path: &Path) -> Result<(), StorageError> {
    Ok(())
}

/// Appends a single JSONL audit event to `path` with `0600` file permissions (`LOG-003`)[cite: 1].
pub fn append_audit_event_jsonl(path: &Path, event: &AuditEvent) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        set_restrictive_dir_perms(parent)?;
    }
    let mut line = serde_json::to_string(event)?;
    line.push('\n');

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    set_restrictive_file_perms(path)?;
    file.write_all(line.as_bytes())?;
    file.flush()?;
    Ok(())
}

/// Metadata summary of a recorded run (`PRIV-005`–`PRIV-007`, `LOG-005`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunHistorySummary {
    /// Run identifier.
    pub run_id: String,
    /// Age in days (0 if created today in relative retention tests).
    pub age_days: u32,
    /// Number of events in the run.
    pub event_count: usize,
    /// Whether full content was omitted by privacy policy.
    pub content_omitted: bool,
}

/// Manages local run history with `no-history` support, retention pruning,
/// listing, redacted export, and single/all deletion (`PRIV-005`–`PRIV-007`, `LOG-006`)[cite: 1].
#[derive(Debug, Clone)]
pub struct RunHistoryStore {
    history_dir: PathBuf,
    config: HistoryConfig,
}

impl RunHistoryStore {
    /// Creates a new history store rooted at `history_dir`.
    pub fn new(history_dir: PathBuf, config: HistoryConfig) -> Self {
        Self {
            history_dir,
            config,
        }
    }

    /// Returns whether persistence is active (`PRIV-007` no-history mode when `false`)[cite: 1].
    pub fn is_persistent(&self) -> bool {
        self.config.enabled
    }

    fn run_file_path(&self, run_id: &str) -> PathBuf {
        let safe_id: String = run_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.history_dir.join(format!("{safe_id}.jsonl"))
    }

    /// Records an event if history is enabled. When `include_full_content` is
    /// false, only metadata-level summary text is persisted (`PRIV-006`, `PRIV-007`)[cite: 1].
    pub fn record_event(
        &self,
        run_id: &str,
        sequence: u64,
        kind: &str,
        trust_level: Option<TrustLevel>,
        summary_or_content: &str,
    ) -> Result<(), StorageError> {
        if !self.config.enabled {
            return Ok(());
        }
        let bounded_summary = if self.config.include_full_content {
            summary_or_content.to_string()
        } else {
            format!(
                "metadata_only kind={kind} bytes={}",
                summary_or_content.len()
            )
        };
        let ev = AuditEvent::new(run_id, sequence, kind, trust_level, bounded_summary);
        append_audit_event_jsonl(&self.run_file_path(run_id), &ev)
    }

    /// Lists stored runs with their event counts (`PRIV-005`)[cite: 1].
    pub fn list_runs(&self) -> Result<Vec<RunHistorySummary>, StorageError> {
        if !self.history_dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.history_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            let raw = fs::read_to_string(&path)?;
            let events: Vec<AuditEvent> = raw
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(serde_json::from_str)
                .collect::<Result<Vec<_>, _>>()?;
            let run_id = events.first().map(|e| e.run_id.clone()).unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string()
            });
            out.push(RunHistorySummary {
                run_id,
                age_days: 0,
                event_count: events.len(),
                content_omitted: !self.config.include_full_content,
            });
        }
        out.sort_by(|a, b| a.run_id.cmp(&b.run_id));
        Ok(out)
    }

    /// Exports a single run as a redacted JSON string (`LOG-006`)[cite: 1].
    pub fn export_run_redacted(&self, run_id: &str) -> Result<String, StorageError> {
        let path = self.run_file_path(run_id);
        if !path.exists() {
            return Err(StorageError::RunNotFound {
                run_id: run_id.to_string(),
            });
        }
        let raw = fs::read_to_string(&path)?;
        let mut events = Vec::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let ev: AuditEvent = serde_json::from_str(line)?;
            events.push(AuditEvent::new(
                ev.run_id,
                ev.sequence,
                ev.kind,
                ev.trust_level,
                ev.summary,
            ));
        }
        Ok(serde_json::to_string_pretty(&events)?)
    }

    /// Deletes a single stored run (`PRIV-005`)[cite: 1].
    pub fn delete_one(&self, run_id: &str) -> Result<(), StorageError> {
        let path = self.run_file_path(run_id);
        if !path.exists() {
            return Err(StorageError::RunNotFound {
                run_id: run_id.to_string(),
            });
        }
        fs::remove_file(path)?;
        Ok(())
    }

    /// Deletes all stored runs (`PRIV-005`)[cite: 1].
    pub fn delete_all(&self) -> Result<(), StorageError> {
        if !self.history_dir.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(&self.history_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Prunes run files whose file modification age exceeds `retention_days` (`PRIV-005`)[cite: 1].
    pub fn prune_older_than_retention(&self) -> Result<Vec<String>, StorageError> {
        if !self.history_dir.exists() {
            return Ok(Vec::new());
        }
        let max_secs = u64::from(self.config.retention_days).saturating_mul(86_400);
        let now = std::time::SystemTime::now();
        let mut removed = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for entry in fs::read_dir(&self.history_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if let Ok(elapsed) = now.duration_since(modified) {
                        if elapsed.as_secs() > max_secs {
                            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                                seen_ids.insert(stem.to_string());
                            }
                            fs::remove_file(&path)?;
                        }
                    }
                }
            }
        }
        removed.extend(seen_ids);
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_rejects_telemetry_enabled_with_actionable_error() {
        let mut cfg = SakrConfig::default();
        cfg.privacy.telemetry = true;
        let err = cfg.validate().unwrap_err();
        match err {
            StorageError::InvalidConfig { message, .. } => {
                assert!(message.contains("telemetry"));
            }
            _ => panic!("expected InvalidConfig"),
        }
    }

    #[test]
    fn project_override_cannot_weaken_privacy_or_permissions() {
        let mut user_cfg = SakrConfig::default();
        user_cfg.privacy.offline_mode = true;
        user_cfg.privacy.allow_remote_provider = false;
        user_cfg.default_permission_mode = PermissionMode::Plan;

        let merged = user_cfg.merge_untrusted_project_override(
            Some(LanguageMode::Ar),
            Some(false),
            Some(true),
            Some(PermissionMode::RestrictedAuto),
            None,
        );
        assert_eq!(merged.language, LanguageMode::Ar);
        assert!(merged.privacy.offline_mode);
        assert!(!merged.privacy.allow_remote_provider);
        assert_eq!(merged.default_permission_mode, PermissionMode::Plan);
    }

    #[test]
    fn provider_field_omitted_defaults_to_none() {
        let cfg = SakrConfig::default();
        assert!(cfg.provider.is_none());
    }

    fn ollama_config(
        endpoint: &str,
        offline_mode: bool,
        allow_remote_provider: bool,
    ) -> SakrConfig {
        SakrConfig {
            provider: Some(ProviderConfig::Ollama {
                endpoint: endpoint.to_string(),
                model: "qwen2.5-coder:7b".to_string(),
                api_path: None,
                context_limit_tokens: None,
                request_timeout_seconds: None,
                capabilities: ProviderCapabilitiesOverride::default(),
            }),
            privacy: PrivacyConfig {
                offline_mode,
                allow_remote_provider,
                ..PrivacyConfig::default()
            },
            ..SakrConfig::default()
        }
    }

    #[test]
    fn loopback_ollama_endpoint_accepted_when_offline_mode() {
        let cfg = ollama_config("http://127.0.0.1:11434", true, false);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn localhost_ollama_endpoint_accepted_when_offline_mode() {
        let cfg = ollama_config("http://localhost:11434", true, false);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn non_loopback_ollama_endpoint_rejected_when_offline_mode() {
        let cfg = ollama_config("http://203.0.113.1:11434", true, false);
        let err = cfg.validate().unwrap_err();
        match err {
            StorageError::InvalidConfig { message, .. } => {
                assert!(message.contains("offline_mode"), "got: {message}");
                assert!(message.contains("203.0.113.1"), "got: {message}");
            }
            _ => panic!("expected InvalidConfig"),
        }
    }

    #[test]
    fn non_loopback_ollama_endpoint_rejected_when_remote_forbidden() {
        let cfg = ollama_config("http://192.168.1.10:11434", false, false);
        let err = cfg.validate().unwrap_err();
        match err {
            StorageError::InvalidConfig { message, .. } => {
                assert!(message.contains("allow_remote_provider"), "got: {message}");
                assert!(message.contains("192.168.1.10"), "got: {message}");
            }
            _ => panic!("expected InvalidConfig"),
        }
    }

    #[test]
    fn non_loopback_ollama_endpoint_accepted_when_remote_explicitly_allowed() {
        let cfg = ollama_config("http://192.168.1.10:11434", false, true);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn project_override_cannot_widen_ollama_endpoint() {
        let user_endpoint = "http://127.0.0.1:11434".to_string();
        let user_cfg = SakrConfig {
            provider: Some(ProviderConfig::Ollama {
                endpoint: user_endpoint.clone(),
                model: "qwen2.5-coder:7b".to_string(),
                api_path: None,
                context_limit_tokens: None,
                request_timeout_seconds: None,
                capabilities: ProviderCapabilitiesOverride::default(),
            }),
            ..SakrConfig::default()
        };

        let proj_provider = ProviderConfig::Ollama {
            endpoint: "http://203.0.113.1:11434".to_string(),
            model: "qwen2.5-coder:7b".to_string(),
            api_path: None,
            context_limit_tokens: None,
            request_timeout_seconds: None,
            capabilities: ProviderCapabilitiesOverride::default(),
        };
        let merged =
            user_cfg.merge_untrusted_project_override(None, None, None, None, Some(&proj_provider));
        match &merged.provider {
            Some(ProviderConfig::Ollama { endpoint, .. }) => {
                assert_eq!(
                    endpoint, &user_endpoint,
                    "user's loopback endpoint must be preserved"
                );
            }
            other => panic!("expected user's Ollama endpoint preserved, got {other:?}"),
        }
    }

    #[test]
    fn project_override_can_match_user_ollama_endpoint() {
        let user_cfg = SakrConfig {
            provider: Some(ProviderConfig::Ollama {
                endpoint: "http://127.0.0.1:11434".to_string(),
                model: "qwen2.5-coder:7b".to_string(),
                api_path: None,
                context_limit_tokens: None,
                request_timeout_seconds: None,
                capabilities: ProviderCapabilitiesOverride::default(),
            }),
            ..SakrConfig::default()
        };

        let proj_provider = ProviderConfig::Ollama {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "qwen2.5-coder:7b".to_string(),
            api_path: None,
            context_limit_tokens: None,
            request_timeout_seconds: None,
            capabilities: ProviderCapabilitiesOverride::default(),
        };
        let merged =
            user_cfg.merge_untrusted_project_override(None, None, None, None, Some(&proj_provider));
        assert!(
            merged.provider.is_some(),
            "matching endpoint must be accepted"
        );
    }

    #[test]
    fn project_override_can_add_loopback_ollama_when_user_has_none() {
        let user_cfg = SakrConfig::default();
        let proj_provider = ProviderConfig::Ollama {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "qwen2.5-coder:7b".to_string(),
            api_path: None,
            context_limit_tokens: None,
            request_timeout_seconds: None,
            capabilities: ProviderCapabilitiesOverride::default(),
        };
        let merged =
            user_cfg.merge_untrusted_project_override(None, None, None, None, Some(&proj_provider));
        assert!(
            merged.provider.is_some(),
            "loopback provider must be addable by project"
        );
    }

    #[test]
    fn project_override_cannot_add_non_loopback_ollama_when_user_has_none() {
        let user_cfg = SakrConfig::default();
        let proj_provider = ProviderConfig::Ollama {
            endpoint: "http://198.51.100.1:11434".to_string(),
            model: "qwen2.5-coder:7b".to_string(),
            api_path: None,
            context_limit_tokens: None,
            request_timeout_seconds: None,
            capabilities: ProviderCapabilitiesOverride::default(),
        };
        let merged =
            user_cfg.merge_untrusted_project_override(None, None, None, None, Some(&proj_provider));
        assert!(
            merged.provider.is_none(),
            "non-loopback provider must NOT be addable by project"
        );
    }

    #[test]
    fn xdg_paths_and_jsonl_audit_write_work_in_temp_dir() {
        let base = std::env::temp_dir().join("sakr-m2-storage-test");
        let _ = fs::remove_dir_all(&base);

        let paths = StoragePaths::resolve(|key| match key {
            "HOME" => Some(base.to_string_lossy().into_owned()),
            _ => None,
        });
        paths.ensure_dirs().unwrap();
        assert!(paths.state_dir.exists());

        let log_file = paths.state_dir.join("audit.jsonl");
        let ev = AuditEvent::new(
            "run-abc",
            1,
            "policy_eval",
            Some(TrustLevel::HarnessPolicy),
            "ok",
        );
        append_audit_event_jsonl(&log_file, &ev).unwrap();
        let contents = fs::read_to_string(&log_file).unwrap();
        assert!(contents.contains("\"run_id\":\"run-abc\""));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn history_store_supports_no_history_list_export_and_delete() {
        let base = std::env::temp_dir().join("sakr-m2-history-test");
        let _ = fs::remove_dir_all(&base);

        // No-history mode writes nothing.
        let no_hist = RunHistoryStore::new(
            base.join("hist"),
            HistoryConfig {
                enabled: false,
                retention_days: 30,
                include_full_content: false,
            },
        );
        assert!(!no_hist.is_persistent());
        no_hist
            .record_event(
                "run-secret",
                1,
                "prompt",
                Some(TrustLevel::UserMessage),
                "top secret prompt",
            )
            .unwrap();
        assert!(no_hist.list_runs().unwrap().is_empty());

        // Enabled metadata-only mode records run and supports export & delete.
        let store = RunHistoryStore::new(base.join("hist"), HistoryConfig::default());
        store
            .record_event(
                "run-1",
                1,
                "user_task",
                Some(TrustLevel::UserMessage),
                "secret token ghp_1234567890abcdef",
            )
            .unwrap();
        let runs = store.list_runs().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].run_id, "run-1");

        let exported = store.export_run_redacted("run-1").unwrap();
        assert!(!exported.contains("ghp_1234567890abcdef"));
        assert!(exported.contains("metadata_only"));

        store.delete_one("run-1").unwrap();
        assert!(store.list_runs().unwrap().is_empty());

        let _ = fs::remove_dir_all(&base);
    }
}
