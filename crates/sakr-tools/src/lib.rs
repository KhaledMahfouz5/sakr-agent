//! Read-only workspace tools and path/symlink/secret boundary guards (`TOOL-001`–`TOOL-005`,
//! `CTX-005`–`CTX-006`, `FILE-008`, `REL-004`).
//!
//! File mutations/diff/undo arrive in Milestone 4; shell execution arrives in Milestone 5.

use sakr_core::{ActionEffect, CoreError, ToolCall, ToolRegistry, ToolSpec};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

/// Errors raised by workspace boundary enforcement and read-only tools.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WorkspaceError {
    /// No allowed workspace roots are configured.
    #[error("no allowed workspace roots configured; add an explicit project root first")]
    NoAllowedRoots,
    /// Path attempted to traverse or escape allowed workspace roots.
    #[error("path '{requested}' is outside allowed workspace roots")]
    PathEscapeDenied {
        /// Requested path string.
        requested: String,
    },
    /// Path or symlink targets a secret-like file or directory excluded by default.
    #[error("path '{path}' matches secret/excluded pattern '{pattern}'")]
    ExcludedSecretPath {
        /// Path string.
        path: String,
        /// Matched rule or pattern.
        pattern: String,
    },
    /// Target file is binary or exceeds size limits.
    #[error("file '{path}' rejected: {reason}")]
    UnreadableFile {
        /// File path.
        path: String,
        /// Rejection reason.
        reason: String,
    },
    /// Underlying filesystem error.
    #[error("filesystem error on '{path}': {reason}")]
    Io {
        /// Path string.
        path: String,
        /// Error detail.
        reason: String,
    },
}

impl From<WorkspaceError> for CoreError {
    fn from(err: WorkspaceError) -> Self {
        CoreError::PolicyDenied {
            action: "workspace_access".to_string(),
            reason: err.to_string(),
        }
    }
}

/// Workspace boundary guard enforcing explicit roots, canonical paths,
/// symlink containment, and default secret exclusions (`TOOL-003`–`TOOL-005`, `FILE-008`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceGuard {
    /// Canonicalized allowed workspace roots.
    pub allowed_roots: Vec<PathBuf>,
    /// Secret-like file/directory patterns excluded by default.
    pub exclude_patterns: Vec<String>,
}

impl WorkspaceGuard {
    /// Creates a `WorkspaceGuard` by canonicalizing each provided root path.
    pub fn from_roots(
        roots: impl IntoIterator<Item = PathBuf>,
        exclude_patterns: Vec<String>,
    ) -> Result<Self, WorkspaceError> {
        let mut canonical_roots = Vec::new();
        for root in roots {
            let canon = fs::canonicalize(&root).map_err(|e| WorkspaceError::Io {
                path: root.display().to_string(),
                reason: e.to_string(),
            })?;
            if !canonical_roots.contains(&canon) {
                canonical_roots.push(canon);
            }
        }
        Ok(Self {
            allowed_roots: canonical_roots,
            exclude_patterns,
        })
    }

    /// Returns the list of allowed workspace roots (`TOOL-004`)[cite: 1].
    pub fn roots(&self) -> &[PathBuf] {
        &self.allowed_roots
    }

    /// Checks whether a relative or path string matches a default secret exclusion rule (`TOOL-005`)[cite: 1].
    pub fn check_secret_exclusion(&self, rel_or_name: &str) -> Option<String> {
        let normalized = rel_or_name.replace('\\', "/");
        let file_name = Path::new(&normalized)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");

        if file_name == ".env" || file_name.starts_with(".env.") {
            return Some(".env*".to_string());
        }
        if normalized.split('/').any(|seg| seg == ".ssh") {
            return Some("**/.ssh/**".to_string());
        }
        if file_name.ends_with(".pem") || file_name.ends_with(".key") {
            return Some("*.pem/*.key".to_string());
        }
        let lower_name = file_name.to_ascii_lowercase();
        for sensitive in [
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "credentials",
            "secrets.toml",
            "secrets.json",
        ] {
            if lower_name == sensitive || lower_name.starts_with(&format!("{sensitive}.")) {
                return Some(sensitive.to_string());
            }
        }

        for pat in &self.exclude_patterns {
            if pat == ".env" && file_name == ".env" {
                return Some(pat.clone());
            }
            if pat == ".env.*" && file_name.starts_with(".env.") {
                return Some(pat.clone());
            }
            if pat.ends_with("*.pem") && file_name.ends_with(".pem") {
                return Some(pat.clone());
            }
            if pat.ends_with("*.key") && file_name.ends_with(".key") {
                return Some(pat.clone());
            }
            if pat.contains(".ssh") && normalized.contains(".ssh") {
                return Some(pat.clone());
            }
        }

        None
    }

    /// Resolves `requested_path` relative to `root` (or directly if inside an allowed root),
    /// rejecting `..` traversal, missing roots, symlinks escaping allowed roots,
    /// and secret-excluded paths (`TOOL-003`–`TOOL-005`)[cite: 1].
    pub fn resolve_safe_path(&self, requested_path: &str) -> Result<PathBuf, WorkspaceError> {
        if self.allowed_roots.is_empty() {
            return Err(WorkspaceError::NoAllowedRoots);
        }

        let req_path = Path::new(requested_path);
        for comp in req_path.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(WorkspaceError::PathEscapeDenied {
                    requested: requested_path.to_string(),
                });
            }
        }

        if let Some(rule) = self.check_secret_exclusion(requested_path) {
            return Err(WorkspaceError::ExcludedSecretPath {
                path: requested_path.to_string(),
                pattern: rule,
            });
        }

        for root in &self.allowed_roots {
            let candidate = if req_path.is_absolute() {
                req_path.to_path_buf()
            } else {
                root.join(req_path)
            };

            if let Ok(canon) = fs::canonicalize(&candidate) {
                if canon.starts_with(root) {
                    let rel = canon.strip_prefix(root).unwrap_or(&canon);
                    if let Some(rule) = self.check_secret_exclusion(&rel.to_string_lossy()) {
                        return Err(WorkspaceError::ExcludedSecretPath {
                            path: requested_path.to_string(),
                            pattern: rule,
                        });
                    }
                    return Ok(canon);
                }
            }
        }

        Err(WorkspaceError::PathEscapeDenied {
            requested: requested_path.to_string(),
        })
    }
}

/// Output of `list_files` (`TOOL-002`, `CTX-005`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListFilesResult {
    /// Relative paths within the workspace root (excluding secret paths).
    pub entries: Vec<String>,
    /// True if results were bounded by `max_entries`.
    pub truncated: bool,
}

/// Lists files in a directory inside an allowed root with bounded entry count (`TOOL-002`, `CTX-005`)[cite: 1].
pub fn list_files_bounded(
    guard: &WorkspaceGuard,
    rel_dir: &str,
    max_entries: usize,
) -> Result<ListFilesResult, WorkspaceError> {
    let dir_path = guard.resolve_safe_path(rel_dir)?;
    let root = guard
        .allowed_roots
        .iter()
        .find(|r| dir_path.starts_with(r))
        .ok_or_else(|| WorkspaceError::PathEscapeDenied {
            requested: rel_dir.to_string(),
        })?;

    let mut entries = Vec::new();
    let mut truncated = false;
    collect_files_recursive(
        guard,
        root,
        &dir_path,
        max_entries,
        &mut entries,
        &mut truncated,
    )?;
    entries.sort();
    Ok(ListFilesResult { entries, truncated })
}

fn collect_files_recursive(
    guard: &WorkspaceGuard,
    root: &Path,
    current: &Path,
    max_entries: usize,
    out: &mut Vec<String>,
    truncated: &mut bool,
) -> Result<(), WorkspaceError> {
    let read_dir = fs::read_dir(current).map_err(|e| WorkspaceError::Io {
        path: current.display().to_string(),
        reason: e.to_string(),
    })?;

    for item in read_dir {
        if out.len() >= max_entries {
            *truncated = true;
            return Ok(());
        }
        let entry = item.map_err(|e| WorkspaceError::Io {
            path: current.display().to_string(),
            reason: e.to_string(),
        })?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| WorkspaceError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;

        let canon = match fs::canonicalize(&path) {
            Ok(c) if c.starts_with(root) => c,
            _ => continue, // Skip broken or escaping symlinks safely.
        };

        let rel_str = canon
            .strip_prefix(root)
            .unwrap_or(&canon)
            .to_string_lossy()
            .replace('\\', "/");

        if guard.check_secret_exclusion(&rel_str).is_some() {
            continue;
        }

        if meta.file_type().is_dir() || canon.is_dir() {
            collect_files_recursive(guard, root, &canon, max_entries, out, truncated)?;
        } else if canon.is_file() {
            out.push(rel_str);
        }
    }

    Ok(())
}

/// Output of `read_file` (`TOOL-002`, `CTX-005`, `CTX-006`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFileResult {
    /// Canonical path read.
    pub path: String,
    /// UTF-8 file contents (bounded to `max_bytes`).
    pub content: String,
    /// True if output was truncated at `max_bytes`.
    pub truncated: bool,
}

/// Reads a bounded UTF-8 text file safely inside an allowed root (`TOOL-002`, `CTX-005`, `CTX-006`)[cite: 1].
pub fn read_file_bounded(
    guard: &WorkspaceGuard,
    requested_path: &str,
    max_bytes: usize,
) -> Result<ReadFileResult, WorkspaceError> {
    let safe_path = guard.resolve_safe_path(requested_path)?;
    let bytes = fs::read(&safe_path).map_err(|e| WorkspaceError::Io {
        path: safe_path.display().to_string(),
        reason: e.to_string(),
    })?;

    if bytes.contains(&0u8) {
        return Err(WorkspaceError::UnreadableFile {
            path: requested_path.to_string(),
            reason: "binary file content excluded by default".to_string(),
        });
    }

    let text = String::from_utf8(bytes).map_err(|_| WorkspaceError::UnreadableFile {
        path: requested_path.to_string(),
        reason: "non-UTF-8 or binary content excluded by default".to_string(),
    })?;

    let mut truncated = false;
    let mut end = text.len().min(max_bytes);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end < text.len() {
        truncated = true;
    }

    let mut content = text[..end].to_string();
    if truncated {
        content.push_str("\n[TRUNCATED]");
    }

    Ok(ReadFileResult {
        path: safe_path.display().to_string(),
        content,
        truncated,
    })
}

/// A search match inside an allowed file (`TOOL-002`, `CTX-005`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    /// File path relative to workspace root.
    pub file: String,
    /// 1-based line number.
    pub line_number: usize,
    /// Matching line content.
    pub line: String,
}

/// Output of `search_files` (`TOOL-002`, `CTX-005`)[cite: 1].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFilesResult {
    /// Matching lines up to `max_matches`.
    pub matches: Vec<SearchMatch>,
    /// True if search was capped by `max_matches` or file limit.
    pub truncated: bool,
}

/// Performs a bounded case-insensitive substring search across non-secret text files
/// inside an allowed root (`TOOL-002`, `CTX-005`)[cite: 1].
pub fn search_files_bounded(
    guard: &WorkspaceGuard,
    rel_dir: &str,
    query: &str,
    max_matches: usize,
    max_file_bytes: usize,
) -> Result<SearchFilesResult, WorkspaceError> {
    let listing = list_files_bounded(guard, rel_dir, 256)?;
    let query_lower = query.to_lowercase();
    let mut matches = Vec::new();
    let mut truncated = listing.truncated;

    for rel_file in listing.entries {
        if matches.len() >= max_matches {
            truncated = true;
            break;
        }
        let read_res = match read_file_bounded(guard, &rel_file, max_file_bytes) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for (idx, line) in read_res.content.lines().enumerate() {
            if matches.len() >= max_matches {
                truncated = true;
                break;
            }
            if line.to_lowercase().contains(&query_lower) {
                matches.push(SearchMatch {
                    file: rel_file.clone(),
                    line_number: idx + 1,
                    line: line.to_string(),
                });
            }
        }
    }

    Ok(SearchFilesResult { matches, truncated })
}

/// Builds the Milestone 2 tool schema registry (`TOOL-001`, `TOOL-002`, `REL-004`)[cite: 1].
pub fn m2_tool_registry() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry.register(ToolSpec {
        name: "list_files".to_string(),
        description: "List bounded files inside an allowed workspace root".to_string(),
        effect: ActionEffect::ReadOnly,
        required_fields: vec![("path".to_string(), "string".to_string())],
        timeout_seconds: 15,
        max_output_bytes: 100_000,
    });
    registry.register(ToolSpec {
        name: "read_file".to_string(),
        description: "Read a bounded UTF-8 file inside an allowed workspace root".to_string(),
        effect: ActionEffect::ReadOnly,
        required_fields: vec![("path".to_string(), "string".to_string())],
        timeout_seconds: 15,
        max_output_bytes: 200_000,
    });
    registry.register(ToolSpec {
        name: "search_files".to_string(),
        description: "Search bounded text files inside an allowed workspace root".to_string(),
        effect: ActionEffect::ReadOnly,
        required_fields: vec![
            ("path".to_string(), "string".to_string()),
            ("query".to_string(), "string".to_string()),
        ],
        timeout_seconds: 20,
        max_output_bytes: 150_000,
    });
    registry
}

/// Validates a tool call against the registry before execution (`REL-004`)[cite: 1].
pub fn validate_tool_call(registry: &ToolRegistry, call: &ToolCall) -> Result<ToolSpec, CoreError> {
    let spec = registry.validate_call(call)?;
    Ok(spec.clone())
}
