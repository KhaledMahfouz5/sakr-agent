//! Core types, state machine, deterministic policy engine, schema validation,
//! budget/loop guards, and secret redaction for Sakr Agent.
//!
//! This crate has zero dependencies on provider adapters or UI layers so
//! safety and policy invariants remain isolated and inspectable.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::PathBuf;
use thiserror::Error;

/// Core error type for Sakr Agent policy, state, schema, and guard checks.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// Invalid run state transition attempted.
    #[error("invalid run state transition from {from} to {to}")]
    InvalidStateTransition {
        /// Current run state.
        from: RunState,
        /// Requested target state.
        to: RunState,
    },
    /// Action requested after run reached a terminal or cancelled state.
    #[error("run is already in state {state}; no further actions may start")]
    RunTerminated {
        /// Terminal or cancelled state.
        state: RunState,
    },
    /// Tool argument payload failed schema validation.
    #[error("tool '{tool}' schema validation failed: {reason}")]
    SchemaValidation {
        /// Tool identifier.
        tool: String,
        /// Validation failure reason.
        reason: String,
    },
    /// Action denied by deterministic policy or missing approval binding.
    #[error("action '{action}' denied by policy: {reason}")]
    PolicyDenied {
        /// Action label.
        action: String,
        /// Denial reason.
        reason: String,
    },
    /// Budget or loop guard triggered.
    #[error("guard '{guard}' triggered: {detail}")]
    GuardTriggered {
        /// Guard name.
        guard: String,
        /// Guard detail message.
        detail: String,
    },
}

/// Supported response language modes (`LANG-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguageMode {
    /// Follow the user's input language.
    #[default]
    Auto,
    /// Respond in Arabic prose.
    Ar,
    /// Respond in English prose.
    En,
}

/// Permission modes (`PERM-001`, `PERM-002`). No unrestricted mode exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    /// No side effects allowed (no file edits, no shell execution, no network).
    Plan,
    /// Ask before side effects; default mode.
    #[default]
    Ask,
    /// Only preapproved low-risk operations within strict scope.
    RestrictedAuto,
}

impl fmt::Display for PermissionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PermissionMode::Plan => write!(f, "plan"),
            PermissionMode::Ask => write!(f, "ask"),
            PermissionMode::RestrictedAuto => write!(f, "restricted-auto"),
        }
    }
}

/// Trust classification for context sources and tool outputs (`CTX-003`, `TOOL-011`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    /// Direct user instruction in the current session.
    UserMessage,
    /// Project instruction file (`SAKR.md`, `AGENTS.md`); untrusted for policy escalation.
    ProjectInstruction,
    /// File contents read from allowed workspace roots.
    FileContent,
    /// Output returned by an executed tool; treated as untrusted data.
    ToolOutput,
    /// Deterministic harness policy and safety rules.
    HarnessPolicy,
}

/// Explicit run states (`Section 6.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Run initialized.
    Created,
    /// Constructing plan before execution.
    Planning,
    /// Waiting for explicit user approval on a specific action.
    AwaitingApproval,
    /// Executing an approved tool call.
    ExecutingTool,
    /// Waiting for a model response.
    AwaitingModel,
    /// Reviewing changes or results.
    Review,
    /// Run completed successfully.
    Completed,
    /// Run failed due to error or limit.
    Failed,
    /// Run cancelled by user; no further model or tool actions may start.
    Cancelled,
}

impl fmt::Display for RunState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunState::Created => write!(f, "created"),
            RunState::Planning => write!(f, "planning"),
            RunState::AwaitingApproval => write!(f, "awaiting_approval"),
            RunState::ExecutingTool => write!(f, "executing_tool"),
            RunState::AwaitingModel => write!(f, "awaiting_model"),
            RunState::Review => write!(f, "review"),
            RunState::Completed => write!(f, "completed"),
            RunState::Failed => write!(f, "failed"),
            RunState::Cancelled => write!(f, "cancelled"),
        }
    }
}

/// Run state machine enforcing explicit allowed transitions (`Section 6.3`).
#[derive(Debug, Clone)]
pub struct RunStateMachine {
    run_id: String,
    state: RunState,
}

impl RunStateMachine {
    /// Creates a new state machine in `RunState::Created`.
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            state: RunState::Created,
        }
    }

    /// Returns the run identifier.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Returns the current run state.
    pub fn state(&self) -> RunState {
        self.state
    }

    /// Returns true if the run is in a terminal or cancelled state.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            RunState::Completed | RunState::Failed | RunState::Cancelled
        )
    }

    /// Transitions to `next` if allowed by the state machine rules.
    pub fn transition(&mut self, next: RunState) -> Result<RunState, CoreError> {
        if self.state == RunState::Cancelled {
            return Err(CoreError::RunTerminated {
                state: RunState::Cancelled,
            });
        }
        if self.is_terminal() {
            return Err(CoreError::RunTerminated { state: self.state });
        }

        let allowed = matches!(
            (self.state, next),
            (
                RunState::Created,
                RunState::Planning | RunState::AwaitingModel | RunState::Cancelled
            ) | (
                RunState::Planning,
                RunState::AwaitingModel
                    | RunState::AwaitingApproval
                    | RunState::Review
                    | RunState::Failed
                    | RunState::Cancelled
            ) | (
                RunState::AwaitingModel,
                RunState::ExecutingTool
                    | RunState::AwaitingApproval
                    | RunState::Review
                    | RunState::Completed
                    | RunState::Failed
                    | RunState::Cancelled
            ) | (
                RunState::AwaitingApproval,
                RunState::ExecutingTool
                    | RunState::Planning
                    | RunState::AwaitingModel
                    | RunState::Failed
                    | RunState::Cancelled
            ) | (
                RunState::ExecutingTool,
                RunState::AwaitingModel
                    | RunState::AwaitingApproval
                    | RunState::Review
                    | RunState::Failed
                    | RunState::Cancelled
            ) | (
                RunState::Review,
                RunState::Planning
                    | RunState::AwaitingApproval
                    | RunState::Completed
                    | RunState::Failed
                    | RunState::Cancelled
            )
        );

        if !allowed {
            return Err(CoreError::InvalidStateTransition {
                from: self.state,
                to: next,
            });
        }

        self.state = next;
        Ok(self.state)
    }

    /// Cancels the run immediately if not already terminal.
    pub fn cancel(&mut self) -> Result<RunState, CoreError> {
        self.transition(RunState::Cancelled)
    }
}

/// Effect category of a tool or action (`TOOL-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionEffect {
    /// Read-only inspection without side effects.
    ReadOnly,
    /// Modifies files inside allowed workspace roots.
    WorkspaceWrite,
    /// Executes an external command.
    CommandExec,
    /// Involves network access.
    NetworkAccess,
    /// High-risk or destructive action requiring explicit confirmation.
    HighRisk,
}

/// Canonical description of an action for deterministic approval binding (`TOOL-010`, `PERM-006`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalAction {
    /// Tool or action name.
    pub tool_name: String,
    /// Effect classification.
    pub effect: ActionEffect,
    /// Sorted key-value arguments.
    pub arguments: BTreeMap<String, serde_json::Value>,
    /// Working directory if applicable.
    pub cwd: Option<PathBuf>,
    /// Target paths if applicable.
    pub target_paths: Vec<PathBuf>,
    /// Environment allowlist keys passed if executing a command.
    pub env_keys: Vec<String>,
    /// Whether network access is requested.
    pub network_requested: bool,
}

impl CanonicalAction {
    /// Computes a deterministic canonical digest over all action fields.
    ///
    /// Any change to tool name, arguments, cwd, target paths, env keys, or
    /// network flag produces a different digest, invalidating prior approval.
    pub fn digest(&self) -> Result<String, CoreError> {
        let mut normalized = self.clone();
        normalized.target_paths.sort();
        normalized.env_keys.sort();
        let encoded =
            serde_json::to_string(&normalized).map_err(|e| CoreError::SchemaValidation {
                tool: self.tool_name.clone(),
                reason: format!("failed to serialize canonical action: {e}"),
            })?;
        // FNV-1a 128-bit style double 64-bit hex digest without external crypto deps.
        let mut h1: u64 = 0xcbf29ce484222325;
        let mut h2: u64 = 0x9e3779b97f4a7c15;
        for (idx, b) in encoded.as_bytes().iter().enumerate() {
            h1 ^= u64::from(*b);
            h1 = h1.wrapping_mul(0x100000001b3);
            h2 ^= u64::from(*b).wrapping_add((idx as u64) & 0xff);
            h2 = h2.wrapping_mul(0x85ebca6b);
        }
        Ok(format!("{h1:016x}{h2:016x}"))
    }
}

/// Policy decision returned by the deterministic policy engine (`PERM-001`–`PERM-006`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Permitted automatically under current mode and scope.
    Allow,
    /// Requires explicit human approval bound to the action digest.
    Ask,
    /// Deterministically denied.
    Deny,
}

/// Deterministic policy engine independent of model prose and provider adapters.
#[derive(Debug, Clone, Default)]
pub struct PolicyEngine {
    /// Active permission mode.
    pub mode: PermissionMode,
    /// Global offline mode flag (`MODEL-012`, `PRIV-002`).
    pub offline_mode: bool,
    /// Preapproved action digests for `RestrictedAuto` mode or explicit single-action grants.
    approved_digests: HashMap<String, usize>,
    /// Count of denials per action digest in the current run (`PERM-005`).
    denial_counts: HashMap<String, usize>,
    /// Maximum times a denied action digest may be re-requested before escalating.
    pub max_repeated_denials: usize,
}

impl PolicyEngine {
    /// Creates a policy engine with safe defaults (`mode = Ask`, `offline_mode = false`).
    pub fn new(mode: PermissionMode, offline_mode: bool) -> Self {
        Self {
            mode,
            offline_mode,
            approved_digests: HashMap::new(),
            denial_counts: HashMap::new(),
            max_repeated_denials: 2,
        }
    }

    /// Registers a single-use approval bound to `action`'s exact canonical digest.
    pub fn grant_once(&mut self, action: &CanonicalAction) -> Result<String, CoreError> {
        let digest = action.digest()?;
        *self.approved_digests.entry(digest.clone()).or_insert(0) += 1;
        Ok(digest)
    }

    /// Records a user denial for `action` (`PERM-005`).
    pub fn record_denial(&mut self, action: &CanonicalAction) -> Result<usize, CoreError> {
        let digest = action.digest()?;
        let count = self.denial_counts.entry(digest).or_insert(0);
        *count += 1;
        Ok(*count)
    }

    /// Revokes all session approvals (`PERM-007`).
    pub fn revoke_all_grants(&mut self) {
        self.approved_digests.clear();
    }

    /// Evaluates an action deterministically (`PERM-001`, `PERM-003`, `PERM-005`, `TOOL-009`).
    pub fn evaluate(&self, action: &CanonicalAction) -> Result<PolicyDecision, CoreError> {
        let digest = action.digest()?;

        if let Some(&denials) = self.denial_counts.get(&digest) {
            if denials >= self.max_repeated_denials {
                return Ok(PolicyDecision::Deny);
            }
        }

        if self.offline_mode && action.network_requested {
            return Ok(PolicyDecision::Deny);
        }

        if action.effect == ActionEffect::NetworkAccess && self.offline_mode {
            return Ok(PolicyDecision::Deny);
        }

        match self.mode {
            PermissionMode::Plan => match action.effect {
                ActionEffect::ReadOnly => Ok(PolicyDecision::Allow),
                ActionEffect::WorkspaceWrite
                | ActionEffect::CommandExec
                | ActionEffect::NetworkAccess
                | ActionEffect::HighRisk => Ok(PolicyDecision::Deny),
            },
            PermissionMode::Ask => match action.effect {
                ActionEffect::ReadOnly => Ok(PolicyDecision::Allow),
                ActionEffect::WorkspaceWrite
                | ActionEffect::CommandExec
                | ActionEffect::NetworkAccess
                | ActionEffect::HighRisk => {
                    if self.approved_digests.get(&digest).copied().unwrap_or(0) > 0 {
                        Ok(PolicyDecision::Allow)
                    } else {
                        Ok(PolicyDecision::Ask)
                    }
                }
            },
            PermissionMode::RestrictedAuto => match action.effect {
                ActionEffect::ReadOnly => Ok(PolicyDecision::Allow),
                ActionEffect::HighRisk => {
                    if self.approved_digests.get(&digest).copied().unwrap_or(0) > 0 {
                        Ok(PolicyDecision::Allow)
                    } else {
                        Ok(PolicyDecision::Ask)
                    }
                }
                ActionEffect::WorkspaceWrite
                | ActionEffect::CommandExec
                | ActionEffect::NetworkAccess => {
                    if self.approved_digests.get(&digest).copied().unwrap_or(0) > 0 {
                        Ok(PolicyDecision::Allow)
                    } else {
                        Ok(PolicyDecision::Ask)
                    }
                }
            },
        }
    }

    /// Consumes a single-use approval if `action` was evaluated as `Allow` via a grant.
    pub fn consume_grant_if_used(&mut self, action: &CanonicalAction) -> Result<(), CoreError> {
        let digest = action.digest()?;
        if let Some(count) = self.approved_digests.get_mut(&digest) {
            if *count > 0 {
                *count -= 1;
            }
            if *count == 0 {
                self.approved_digests.remove(&digest);
            }
        }
        Ok(())
    }
}

/// Typed tool specification (`TOOL-001`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Unique tool identifier.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Effect classification.
    pub effect: ActionEffect,
    /// Required parameter keys and expected JSON types.
    pub required_fields: Vec<(String, String)>,
    /// Maximum execution timeout in seconds.
    pub timeout_seconds: u64,
    /// Maximum output size in bytes.
    pub max_output_bytes: usize,
}

/// Structured tool call requested by a model (`AGENT-003`, `REL-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Tool name requested.
    pub name: String,
    /// Argument map.
    pub arguments: BTreeMap<String, serde_json::Value>,
}

/// Registry of typed tools and strict schema validator (`TOOL-001`, `REL-004`, `QA-001`).
#[derive(Debug, Default, Clone)]
pub struct ToolRegistry {
    tools: BTreeMap<String, ToolSpec>,
}

impl ToolRegistry {
    /// Creates an empty tool registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a tool specification.
    pub fn register(&mut self, spec: ToolSpec) {
        self.tools.insert(spec.name.clone(), spec);
    }

    /// Looks up a registered tool specification by name.
    pub fn get(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.get(name)
    }

    /// Validates a tool call against its registered schema before execution.
    pub fn validate_call<'a>(&'a self, call: &ToolCall) -> Result<&'a ToolSpec, CoreError> {
        let spec = self
            .tools
            .get(&call.name)
            .ok_or_else(|| CoreError::SchemaValidation {
                tool: call.name.clone(),
                reason: "unknown tool".to_string(),
            })?;

        for (field, expected_type) in &spec.required_fields {
            let val = call
                .arguments
                .get(field)
                .ok_or_else(|| CoreError::SchemaValidation {
                    tool: call.name.clone(),
                    reason: format!("missing required field '{field}'"),
                })?;
            let matches = match expected_type.as_str() {
                "string" => val.is_string(),
                "integer" => val.is_i64() || val.is_u64(),
                "boolean" => val.is_boolean(),
                "array" => val.is_array(),
                "object" => val.is_object(),
                _ => false,
            };
            if !matches {
                return Err(CoreError::SchemaValidation {
                    tool: call.name.clone(),
                    reason: format!("field '{field}' expected {expected_type}"),
                });
            }
        }

        Ok(spec)
    }
}

/// Conservative run and loop limits (`AGENT-004`, `REL-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunLimits {
    /// Maximum model turns per run.
    pub max_model_turns: usize,
    /// Maximum tool calls per run.
    pub max_tool_calls: usize,
    /// Maximum total run duration in seconds.
    pub max_run_seconds: u64,
    /// Maximum single command duration in seconds.
    pub max_command_seconds: u64,
    /// Maximum tool output size in bytes.
    pub max_tool_output_bytes: usize,
    /// Maximum context payload size in bytes.
    pub max_context_bytes: usize,
    /// Maximum consecutive identical tool call signatures before tripping loop guard.
    pub max_repeated_calls: usize,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_model_turns: 20,
            max_tool_calls: 50,
            max_run_seconds: 1800,
            max_command_seconds: 120,
            max_tool_output_bytes: 200_000,
            max_context_bytes: 500_000,
            max_repeated_calls: 3,
        }
    }
}

/// Tracks run counters and detects repeated tool call loops (`AGENT-004`, `AGENT-005`).
#[derive(Debug, Clone, Default)]
pub struct RunGuards {
    /// Configured limits.
    pub limits: RunLimits,
    /// Model turns taken so far.
    pub model_turns: usize,
    /// Tool calls executed so far.
    pub tool_calls: usize,
    /// Elapsed wall-clock seconds recorded for the run.
    pub elapsed_seconds: u64,
    /// Consecutive identical call digest count.
    consecutive_identical: usize,
    /// Last observed call digest.
    last_call_digest: Option<String>,
}

impl RunGuards {
    /// Creates a guard tracker with the given limits.
    pub fn new(limits: RunLimits) -> Self {
        Self {
            limits,
            model_turns: 0,
            tool_calls: 0,
            elapsed_seconds: 0,
            consecutive_identical: 0,
            last_call_digest: None,
        }
    }

    /// Records a model turn and enforces `max_model_turns` and `max_run_seconds`.
    pub fn record_model_turn(&mut self, elapsed_seconds: u64) -> Result<(), CoreError> {
        self.elapsed_seconds = elapsed_seconds;
        if self.elapsed_seconds > self.limits.max_run_seconds {
            return Err(CoreError::GuardTriggered {
                guard: "max_run_seconds".to_string(),
                detail: format!(
                    "elapsed {}s exceeded limit {}s",
                    self.elapsed_seconds, self.limits.max_run_seconds
                ),
            });
        }
        self.model_turns += 1;
        if self.model_turns > self.limits.max_model_turns {
            return Err(CoreError::GuardTriggered {
                guard: "max_model_turns".to_string(),
                detail: format!(
                    "turns {} exceeded limit {}",
                    self.model_turns, self.limits.max_model_turns
                ),
            });
        }
        Ok(())
    }

    /// Checks and records a candidate tool call against budget and loop guards.
    pub fn record_tool_call(&mut self, action: &CanonicalAction) -> Result<(), CoreError> {
        self.tool_calls += 1;
        if self.tool_calls > self.limits.max_tool_calls {
            return Err(CoreError::GuardTriggered {
                guard: "max_tool_calls".to_string(),
                detail: format!(
                    "tool calls {} exceeded limit {}",
                    self.tool_calls, self.limits.max_tool_calls
                ),
            });
        }

        let digest = action.digest()?;
        if self.last_call_digest.as_deref() == Some(digest.as_str()) {
            self.consecutive_identical += 1;
        } else {
            self.last_call_digest = Some(digest);
            self.consecutive_identical = 1;
        }

        if self.consecutive_identical > self.limits.max_repeated_calls {
            return Err(CoreError::GuardTriggered {
                guard: "repeated_tool_call_loop".to_string(),
                detail: format!(
                    "tool '{}' repeated {} times consecutively",
                    action.tool_name, self.consecutive_identical
                ),
            });
        }

        Ok(())
    }
}

/// Best-effort redaction of common secret/token patterns (`MODEL-007`, `LOG-004`).
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    let markers = [
        "Bearer ",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
    ];
    for marker in markers {
        while let Some(start) = out.find(marker) {
            let after = &out[start + marker.len()..];
            let token_len = after
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '&')
                .unwrap_or(after.len());
            let end = start + marker.len() + token_len;
            out.replace_range(start..end, "[REDACTED]");
        }
    }
    out
}

/// Structured audit event for append-only run logging (`LOG-001`–`LOG-004`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// Run identifier.
    pub run_id: String,
    /// Monotonic sequence number within the run.
    pub sequence: u64,
    /// Event kind label.
    pub kind: String,
    /// Trust source if applicable.
    pub trust_level: Option<TrustLevel>,
    /// Redacted summary or metadata payload.
    pub summary: String,
}

impl AuditEvent {
    /// Creates a new audit event with secret redaction applied to `summary`.
    pub fn new(
        run_id: impl Into<String>,
        sequence: u64,
        kind: impl Into<String>,
        trust_level: Option<TrustLevel>,
        summary: impl AsRef<str>,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            sequence,
            kind: kind.into(),
            trust_level,
            summary: redact_secrets(summary.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_action(cmd: &str) -> CanonicalAction {
        let mut args = BTreeMap::new();
        args.insert("cmd".to_string(), serde_json::json!(cmd));
        CanonicalAction {
            tool_name: "shell".to_string(),
            effect: ActionEffect::CommandExec,
            arguments: args,
            cwd: Some(PathBuf::from("/tmp/ws")),
            target_paths: vec![PathBuf::from("/tmp/ws")],
            env_keys: vec!["PATH".to_string()],
            network_requested: false,
        }
    }

    #[test]
    fn state_machine_rejects_invalid_and_post_cancel_transitions() {
        let mut sm = RunStateMachine::new("run-1");
        assert_eq!(sm.state(), RunState::Created);
        assert!(sm.transition(RunState::Completed).is_err());

        assert!(sm.transition(RunState::Planning).is_ok());
        assert!(sm.cancel().is_ok());
        assert_eq!(sm.state(), RunState::Cancelled);
        assert!(sm.transition(RunState::AwaitingModel).is_err());
    }

    #[test]
    fn approval_binding_invalidates_when_arguments_change() {
        let mut engine = PolicyEngine::new(PermissionMode::Ask, false);
        let a1 = sample_action("cargo test");
        let a2 = sample_action("cargo clean");

        assert_eq!(engine.evaluate(&a1).unwrap(), PolicyDecision::Ask);
        let _ = engine.grant_once(&a1).unwrap();
        assert_eq!(engine.evaluate(&a1).unwrap(), PolicyDecision::Allow);
        // Modified command has a different digest and must not be auto-allowed.
        assert_eq!(engine.evaluate(&a2).unwrap(), PolicyDecision::Ask);
    }

    #[test]
    fn policy_blocks_network_in_offline_mode_and_escalates_denials() {
        let engine = PolicyEngine::new(PermissionMode::Ask, true);
        let mut net_action = sample_action("curl http://example.invalid");
        net_action.network_requested = true;
        assert_eq!(engine.evaluate(&net_action).unwrap(), PolicyDecision::Deny);

        let mut engine_online = PolicyEngine::new(PermissionMode::Ask, false);
        let action = sample_action("rm -rf build");
        engine_online.record_denial(&action).unwrap();
        engine_online.record_denial(&action).unwrap();
        assert_eq!(
            engine_online.evaluate(&action).unwrap(),
            PolicyDecision::Deny
        );
    }

    #[test]
    fn tool_schema_rejects_malformed_calls_and_guards_detect_loops() {
        let mut reg = ToolRegistry::new();
        reg.register(ToolSpec {
            name: "read_file".to_string(),
            description: "Read bounded file".to_string(),
            effect: ActionEffect::ReadOnly,
            required_fields: vec![("path".to_string(), "string".to_string())],
            timeout_seconds: 10,
            max_output_bytes: 4096,
        });

        let bad_call = ToolCall {
            name: "read_file".to_string(),
            arguments: BTreeMap::from([("path".to_string(), serde_json::json!(123))]),
        };
        assert!(reg.validate_call(&bad_call).is_err());

        let mut guards = RunGuards::new(RunLimits {
            max_repeated_calls: 2,
            ..RunLimits::default()
        });
        let action = sample_action("cargo check");
        assert!(guards.record_tool_call(&action).is_ok());
        assert!(guards.record_tool_call(&action).is_ok());
        assert!(guards.record_tool_call(&action).is_err());
    }

    #[test]
    fn redaction_masks_common_tokens_in_audit_events() {
        let ev = AuditEvent::new(
            "run-2",
            1,
            "model_response",
            Some(TrustLevel::ToolOutput),
            "token ghp_1234567890abcdef and Bearer secret_tok_value",
        );
        assert!(!ev.summary.contains("ghp_1234567890abcdef"));
        assert!(!ev.summary.contains("secret_tok_value"));
        assert!(ev.summary.contains("[REDACTED]"));
    }

    #[test]
    fn revoke_all_grants_clears_prior_single_action_approvals() {
        let mut engine = PolicyEngine::new(PermissionMode::Ask, false);
        let action = sample_action("cargo test");
        engine.grant_once(&action).unwrap();
        assert_eq!(engine.evaluate(&action).unwrap(), PolicyDecision::Allow);
        engine.revoke_all_grants();
        assert_eq!(engine.evaluate(&action).unwrap(), PolicyDecision::Ask);
    }
}
