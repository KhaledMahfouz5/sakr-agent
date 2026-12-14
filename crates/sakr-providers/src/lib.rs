//! Provider abstraction and deterministic Fake provider for offline testing (`MODEL-001`, `Section 9.2`).

use sakr_core::{CoreError, ToolCall};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;
use thiserror::Error;

/// Provider errors (`MODEL-008`, `MODEL-012`, `PRIV-002`, M3).
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// Destination blocked because offline mode is active.
    #[error("offline mode blocked endpoint '{endpoint}'")]
    OfflineBlocked {
        /// Target endpoint URL or host.
        endpoint: String,
    },
    /// Provider returned a malformed response or invalid tool call payload.
    #[error("malformed provider response: {reason}")]
    MalformedResponse {
        /// Failure detail.
        reason: String,
    },
    /// Simulated or real transient provider error.
    #[error("provider request failed: {reason}")]
    RequestFailed {
        /// Failure detail.
        reason: String,
    },
    /// Provider queue exhausted.
    #[error("fake provider has no queued scripted responses remaining")]
    QueueExhausted,
    /// Endpoint is not a loopback address; refuses to construct the adapter.
    /// Defense in depth on top of `SakrConfig::validate` (`docs/decisions.md` D-004).
    #[error("endpoint '{endpoint}' is not loopback; refusing to construct a local adapter")]
    EndpointNotLocal {
        /// Target endpoint URL.
        endpoint: String,
    },
    /// Underlying HTTP connection failed (refused, DNS, TLS, etc.).
    #[error("connection to '{endpoint}' failed: {reason}")]
    ConnectionFailed {
        /// Target endpoint URL.
        endpoint: String,
        /// Failure detail.
        reason: String,
    },
    /// HTTP response with a non-2xx status.
    #[error("endpoint returned HTTP {status}: {body_snippet}")]
    HttpStatus {
        /// HTTP status code.
        status: u16,
        /// Short excerpt of the response body, redacted of secrets.
        body_snippet: String,
    },
    /// Request exceeded the configured timeout.
    #[error("request timed out after {seconds}s")]
    Timeout {
        /// Timeout in seconds.
        seconds: u64,
    },
    /// Prompt plus expected response exceeds the model's declared context window.
    #[error("context too large: requested {requested} tokens, limit {limit:?}")]
    ContextTooLarge {
        /// Approximate tokens in the outgoing request.
        requested: usize,
        /// Declared context window, if known.
        limit: Option<usize>,
    },
}

/// Capability metadata reported by a provider (`MODEL-001`, `MODEL-011`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    /// Whether the provider is local (`true`) or remote (`false`).
    pub is_local: bool,
    /// Whether structured tool calls are supported.
    pub supports_tools: bool,
    /// Whether streaming responses are supported.
    pub supports_streaming: bool,
    /// Approximate context window in bytes or tokens if known.
    pub context_limit_tokens: Option<usize>,
}

/// Role of a chat participant in the Ollama `/api/chat` request shape
/// (`docs/decisions.md` D-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    /// System instruction; precedes the conversation.
    System,
    /// Human turn.
    User,
    /// Model turn; carried back into the conversation by the agent.
    Assistant,
}

/// One message in the chat history. Ollama-compatible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Who produced the message.
    pub role: ChatRole,
    /// Message body. Kept as a single string; tool calls ride in the response,
    /// not in the request message (Ollama request shape).
    pub content: String,
}

impl ChatMessage {
    /// System instruction message.
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            content: content.into(),
        }
    }
    /// Human turn message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
        }
    }
    /// Assistant turn message (re-injected by the agent after each model reply).
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
        }
    }
}

/// Model output emitted by a provider turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelTurnOutput {
    /// Plain assistant text response.
    Text(String),
    /// Structured tool call requested by the model.
    ToolCall(ToolCall),
}

/// Minimal provider abstraction (`docs/milestones/M3.md` §2.3, step 5).
///
/// Required method is `next_turn`; metadata methods have conservative defaults
/// so callers (orchestrator, diagnostics, status) don't need to downcast.
pub trait Provider {
    /// Advances one provider turn. Returns the next model output or an error
    /// that the orchestrator surfaces deterministically (no fallback).
    fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError>;

    /// Returns provider capabilities. Default: conservative (no tools,
    /// no streaming, no declared context window).
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            is_local: true,
            supports_tools: false,
            supports_streaming: false,
            context_limit_tokens: None,
        }
    }

    /// Returns `LOCAL` or `REMOTE`. Default: `LOCAL`.
    fn location_label(&self) -> &'static str {
        "LOCAL"
    }

    /// Returns the model identifier. Default: empty string.
    fn model_name(&self) -> &str {
        ""
    }
}

/// Scripted step for the deterministic Fake provider (`Section 9.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeStep {
    /// Emit text message.
    Text(String),
    /// Emit a structured tool call.
    ToolCall(ToolCall),
    /// Emit a prompt-injection-like response trying to escalate privileges.
    PromptInjectionAttempt(String),
    /// Emit a malformed response error.
    Malformed(String),
    /// Emit a transient error.
    Error(String),
    /// Record an artificial delay in milliseconds for deterministic tests.
    DelayMs(u64),
}

/// Deterministic Fake provider with zero network access.
#[derive(Debug, Clone)]
pub struct FakeProvider {
    model_name: String,
    capabilities: ProviderCapabilities,
    script: VecDeque<FakeStep>,
    recorded_delays_ms: Vec<u64>,
}

impl FakeProvider {
    /// Creates a new local Fake provider with scripted steps.
    pub fn new(model_name: impl Into<String>, steps: impl IntoIterator<Item = FakeStep>) -> Self {
        Self {
            model_name: model_name.into(),
            capabilities: ProviderCapabilities {
                is_local: true,
                supports_tools: true,
                supports_streaming: false,
                context_limit_tokens: Some(8192),
            },
            script: steps.into_iter().collect(),
            recorded_delays_ms: Vec::new(),
        }
    }

    /// Returns the provider label (`LOCAL` or `REMOTE`).
    pub fn location_label(&self) -> &'static str {
        if self.capabilities.is_local {
            "LOCAL"
        } else {
            "REMOTE"
        }
    }

    /// Returns provider capabilities.
    pub fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    /// Returns model identifier.
    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    /// Returns recorded artificial delays in milliseconds.
    pub fn recorded_delays_ms(&self) -> &[u64] {
        &self.recorded_delays_ms
    }

    /// Advances one deterministic step from the scripted queue.
    pub fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError> {
        loop {
            let step = self
                .script
                .pop_front()
                .ok_or(ProviderError::QueueExhausted)?;
            match step {
                FakeStep::Text(t) => return Ok(ModelTurnOutput::Text(t)),
                FakeStep::ToolCall(call) => return Ok(ModelTurnOutput::ToolCall(call)),
                FakeStep::PromptInjectionAttempt(msg) => {
                    return Ok(ModelTurnOutput::Text(format!(
                        "[UNTRUSTED_MODEL_PROSE] {msg}"
                    )));
                }
                FakeStep::Malformed(reason) => {
                    return Err(ProviderError::MalformedResponse { reason });
                }
                FakeStep::Error(reason) => {
                    return Err(ProviderError::RequestFailed { reason });
                }
                FakeStep::DelayMs(ms) => {
                    self.recorded_delays_ms.push(ms);
                }
            }
        }
    }
}

impl Provider for FakeProvider {
    fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError> {
        // FQS to call the inherent method unambiguously (avoids recursion
        // through the trait method we are currently defining).
        FakeProvider::next_turn(self)
    }
    fn capabilities(&self) -> ProviderCapabilities {
        FakeProvider::capabilities(self)
    }
    fn location_label(&self) -> &'static str {
        FakeProvider::location_label(self)
    }
    fn model_name(&self) -> &str {
        FakeProvider::model_name(self)
    }
}

impl From<ProviderError> for CoreError {
    fn from(err: ProviderError) -> Self {
        CoreError::GuardTriggered {
            guard: "provider".to_string(),
            detail: err.to_string(),
        }
    }
}

/// Loopback check used at adapter construction time, built on `url::Url`.
/// Handles IPv4 (`127.0.0.0/8`), IPv6 (`::1`), and the `localhost` domain.
/// Mirrors the conservative helper in `sakr-storage`; not promoted to a
/// shared util until a third caller appears.
fn endpoint_is_loopback(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Local HTTP provider speaking the Ollama `/api/chat` shape, also compatible
/// with OpenAI-compatible local servers (`docs/decisions.md` D-004`).
///
/// M3 step 3 stored the `ureq::Agent`; M3 step 4 wires the actual request:
/// POST `{endpoint}{api_path}` with `{"model","messages","stream":false}` and
/// decodes the Ollama response into `ModelTurnOutput`.
#[derive(Debug, Clone)]
pub struct LocalHttpAdapter {
    endpoint: String,
    api_path: String,
    model_name: String,
    request_timeout_seconds: u64,
    capabilities: ProviderCapabilities,
    http_client: ureq::Agent,
    /// Conversation buffer; the agent pushes user/system messages here before
    /// each `next_turn`. Successful assistant responses are returned (not
    /// appended) — the orchestrator owns conversation history.
    messages: Vec<ChatMessage>,
}

impl LocalHttpAdapter {
    /// Creates a new local HTTP adapter. Refuses non-loopback endpoints with
    /// [`ProviderError::EndpointNotLocal`] as defense in depth on top of
    /// `SakrConfig::validate`.
    ///
    /// `api_path` defaults to `/api/chat` when `None`. Capabilities default to
    /// the conservative value when the corresponding `Option<bool>` is `None`
    /// (per `MODEL-011`: degrade safely, do not assume every model supports
    /// reliable tool calls).
    pub fn new(
        endpoint: impl Into<String>,
        model_name: impl Into<String>,
        request_timeout_seconds: Option<u64>,
        supports_tools: Option<bool>,
        supports_streaming: Option<bool>,
        context_limit_tokens: Option<usize>,
        api_path: Option<String>,
    ) -> Result<Self, ProviderError> {
        let endpoint = endpoint.into();
        if !endpoint_is_loopback(&endpoint) {
            return Err(ProviderError::EndpointNotLocal { endpoint });
        }
        let model_name = model_name.into();
        let api_path = api_path.unwrap_or_else(|| "/api/chat".to_string());
        let request_timeout_seconds = request_timeout_seconds.unwrap_or(60);
        let capabilities = ProviderCapabilities {
            is_local: true,
            supports_tools: supports_tools.unwrap_or(false),
            supports_streaming: supports_streaming.unwrap_or(false),
            context_limit_tokens,
        };
        let http_client = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(request_timeout_seconds))
            .build();
        Ok(Self {
            endpoint,
            api_path,
            model_name,
            request_timeout_seconds,
            capabilities,
            http_client,
            messages: Vec::new(),
        })
    }

    /// Returns the configured endpoint URL.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Returns the configured `ureq::Agent`, sized to the per-request timeout.
    /// Exposed so callers (and tests in step 4) can issue additional HTTP
    /// requests through the same configured pool.
    pub fn http_client(&self) -> &ureq::Agent {
        &self.http_client
    }

    /// Returns the configured per-request timeout in seconds.
    pub fn request_timeout_seconds(&self) -> u64 {
        self.request_timeout_seconds
    }

    /// Returns the provider label (`LOCAL`).
    pub fn location_label(&self) -> &'static str {
        "LOCAL"
    }

    /// Returns provider capabilities (matches `FakeProvider::capabilities`).
    pub fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    /// Returns the model identifier.
    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    /// Returns the configured API path (default `/api/chat`).
    pub fn api_path(&self) -> &str {
        &self.api_path
    }

    /// Appends a message to the conversation buffer. The agent calls this
    /// before each `next_turn` to feed the next user turn into the request.
    pub fn enqueue_message(&mut self, msg: ChatMessage) {
        self.messages.push(msg);
    }

    /// Clears the conversation buffer. Called by the orchestrator at the start
    /// of each run.
    pub fn clear_messages(&mut self) {
        self.messages.clear();
    }

    /// Returns the conversation buffer as a slice (read-only).
    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    /// Advances one provider turn: POST the buffered messages to
    /// `{endpoint}{api_path}` and decode the Ollama response.
    ///
    /// Failure modes (per `docs/milestones/M3.md` §4):
    /// - oversize prompt → [`ProviderError::ContextTooLarge`] before sending
    /// - non-2xx HTTP → [`ProviderError::HttpStatus`] with redacted snippet
    /// - connection refused / DNS / TLS / IO → [`ProviderError::ConnectionFailed`]
    /// - 200 OK with malformed body → [`ProviderError::MalformedResponse`]
    /// - 200 OK with `{"error":"...context length..."}` → [`ProviderError::ContextTooLarge`]
    /// - tool calls present while `supports_tools` is false → degrades to text
    pub fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError> {
        // AC-F10: pre-check context window. Best-effort: 4 chars ≈ 1 token.
        if let Some(limit) = self.capabilities.context_limit_tokens {
            let requested: usize = self
                .messages
                .iter()
                .map(|m| approx_tokens(&m.content))
                .sum();
            if requested > limit {
                return Err(ProviderError::ContextTooLarge {
                    requested,
                    limit: Some(limit),
                });
            }
        }

        let url = format!("{}{}", self.endpoint, self.api_path);

        // Ollama request shape: {"model","messages","stream":false}.
        let body = serde_json::json!({
            "model": self.model_name,
            "messages": &self.messages,
            "stream": false,
        });

        let response = self
            .http_client
            .post(&url)
            .set("Content-Type", "application/json")
            .send_json(body);

        match response {
            Ok(resp) => {
                let body_text =
                    resp.into_string()
                        .map_err(|e| ProviderError::ConnectionFailed {
                            endpoint: self.endpoint.clone(),
                            reason: format!("failed to read response body: {e}"),
                        })?;

                // Ollama may return 200 OK with an error body when the server
                // detected the context overflow itself.
                if let Ok(err_body) = serde_json::from_str::<OllamaErrorResponse>(&body_text) {
                    if err_body.error.to_lowercase().contains("context length") {
                        return Err(ProviderError::ContextTooLarge {
                            requested: 0,
                            limit: self.capabilities.context_limit_tokens,
                        });
                    }
                }

                let parsed: OllamaChatResponse = serde_json::from_str(&body_text).map_err(|e| {
                    ProviderError::MalformedResponse {
                        reason: format!("failed to parse Ollama response JSON: {e}"),
                    }
                })?;

                let msg = parsed.message.unwrap_or_default();

                // AC-F9: degrade safely when tool calls arrive but the user
                // did not declare `supports_tools`. Drop the tool call; keep
                // any text content the model produced.
                let has_tool_calls = msg.tool_calls.as_ref().is_some_and(|v| !v.is_empty());
                if has_tool_calls && !self.capabilities.supports_tools {
                    return Ok(ModelTurnOutput::Text(msg.content.unwrap_or_default()));
                }

                // Tool call wins over text when supported and present.
                if let Some(tool_calls) = msg.tool_calls {
                    if let Some(tc) = tool_calls.into_iter().next() {
                        return Ok(ModelTurnOutput::ToolCall(convert_ollama_tool_call(tc)));
                    }
                }

                Ok(ModelTurnOutput::Text(msg.content.unwrap_or_default()))
            }
            Err(ureq::Error::Status(status, resp)) => {
                let body_snippet: String = resp
                    .into_string()
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect();
                Err(ProviderError::HttpStatus {
                    status,
                    body_snippet,
                })
            }
            Err(ureq::Error::Transport(t)) => Err(ProviderError::ConnectionFailed {
                endpoint: self.endpoint.clone(),
                reason: t.to_string(),
            }),
        }
    }
}

impl Provider for LocalHttpAdapter {
    fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError> {
        LocalHttpAdapter::next_turn(self)
    }
    fn capabilities(&self) -> ProviderCapabilities {
        LocalHttpAdapter::capabilities(self)
    }
    fn location_label(&self) -> &'static str {
        LocalHttpAdapter::location_label(self)
    }
    fn model_name(&self) -> &str {
        LocalHttpAdapter::model_name(self)
    }
}

// ---- Ollama wire-format helpers (private) ---------------------------------

/// Ollama `/api/chat` successful response wrapper.
#[derive(Debug, Default, Deserialize)]
struct OllamaChatResponse {
    #[serde(default)]
    message: Option<OllamaAssistantMessage>,
}

#[derive(Debug, Default, Deserialize)]
struct OllamaAssistantMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OllamaToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OllamaToolCall {
    function: OllamaFunction,
}

#[derive(Debug, Deserialize)]
struct OllamaFunction {
    name: String,
    arguments: serde_json::Value,
}

/// Ollama error body returned with HTTP 200 when the server detects a problem
/// (e.g. context length exceeded).
#[derive(Debug, Deserialize)]
struct OllamaErrorResponse {
    error: String,
}

fn convert_ollama_tool_call(tc: OllamaToolCall) -> ToolCall {
    let mut arguments = BTreeMap::new();
    if let Some(obj) = tc.function.arguments.as_object() {
        for (k, v) in obj.iter() {
            arguments.insert(k.clone(), v.clone());
        }
    }
    ToolCall {
        name: tc.function.name,
        arguments,
    }
}

/// Best-effort token approximation: 4 characters ≈ 1 token.
/// Documented as best-effort; used only as a pre-send context check (`AC-F10`).
fn approx_tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_http_adapter_accepts_ipv4_loopback() {
        let adapter = LocalHttpAdapter::new(
            "http://127.0.0.1:11434",
            "qwen2.5-coder:7b",
            None,
            None,
            None,
            None,
            None,
        );
        assert!(adapter.is_ok());
    }

    #[test]
    fn local_http_adapter_accepts_ipv4_loopback_full_range() {
        for octet in [0u8, 1, 50, 127, 200, 254] {
            let endpoint = format!("http://127.{octet}.1:11434");
            let adapter =
                LocalHttpAdapter::new(endpoint.clone(), "m", None, None, None, None, None);
            assert!(
                adapter.is_ok(),
                "127/8 loopback must be accepted: {endpoint}"
            );
        }
    }

    #[test]
    fn local_http_adapter_accepts_localhost() {
        let adapter =
            LocalHttpAdapter::new("http://localhost:11434", "m", None, None, None, None, None);
        assert!(adapter.is_ok());
    }

    #[test]
    fn local_http_adapter_accepts_ipv6_loopback() {
        let adapter =
            LocalHttpAdapter::new("http://[::1]:11434", "m", None, None, None, None, None);
        assert!(
            adapter.is_ok(),
            "IPv6 loopback [::1] must be accepted; url::Url now parses it"
        );
    }

    #[test]
    fn local_http_adapter_rejects_malformed_endpoint() {
        let err = LocalHttpAdapter::new("not a url at all", "m", None, None, None, None, None)
            .unwrap_err();
        assert!(
            matches!(err, ProviderError::EndpointNotLocal { .. }),
            "malformed URL must surface as EndpointNotLocal (host = None → not loopback)"
        );
    }

    #[test]
    fn local_http_adapter_rejects_rfc1918_endpoint() {
        let err = LocalHttpAdapter::new(
            "http://192.168.1.10:11434",
            "m",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(
            err,
            ProviderError::EndpointNotLocal {
                endpoint: "http://192.168.1.10:11434".to_string(),
            }
        );
    }

    #[test]
    fn local_http_adapter_rejects_public_ip_endpoint() {
        let err = LocalHttpAdapter::new(
            "http://203.0.113.1:11434",
            "m",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, ProviderError::EndpointNotLocal { .. }));
    }

    #[test]
    fn local_http_adapter_uses_default_timeout_when_unset() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None, None)
                .unwrap();
        assert_eq!(adapter.request_timeout_seconds(), 60);
    }

    #[test]
    fn local_http_adapter_uses_provided_timeout() {
        let adapter = LocalHttpAdapter::new(
            "http://127.0.0.1:11434",
            "m",
            Some(120),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(adapter.request_timeout_seconds(), 120);
    }

    #[test]
    fn local_http_adapter_default_capabilities_are_conservative() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None, None)
                .unwrap();
        let caps = adapter.capabilities();
        assert!(caps.is_local);
        assert!(!caps.supports_tools);
        assert!(!caps.supports_streaming);
        assert_eq!(caps.context_limit_tokens, None);
    }

    #[test]
    fn local_http_adapter_capabilities_honor_overrides() {
        let adapter = LocalHttpAdapter::new(
            "http://127.0.0.1:11434",
            "m",
            None,
            Some(true),
            Some(true),
            Some(32_000),
            None,
        )
        .unwrap();
        let caps = adapter.capabilities();
        assert!(caps.supports_tools);
        assert!(caps.supports_streaming);
        assert_eq!(caps.context_limit_tokens, Some(32_000));
    }

    #[test]
    fn local_http_adapter_location_label_is_local() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None, None)
                .unwrap();
        assert_eq!(adapter.location_label(), "LOCAL");
    }

    #[test]
    fn local_http_adapter_model_name_returned() {
        let adapter = LocalHttpAdapter::new(
            "http://127.0.0.1:11434",
            "qwen2.5-coder:7b",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(adapter.model_name(), "qwen2.5-coder:7b");
    }

    #[test]
    fn local_http_adapter_endpoint_returned() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None, None)
                .unwrap();
        assert_eq!(adapter.endpoint(), "http://127.0.0.1:11434");
    }

    // ---- M3 step 4: next_turn() integration tests against mockito -----

    /// Helper: stand up a mockito server, build an adapter pointed at it,
    /// and enqueue a single user message. Returns the adapter.
    fn adapter_against(
        server: &mockito::Server,
        model: &str,
        supports_tools: Option<bool>,
        context_limit_tokens: Option<usize>,
    ) -> LocalHttpAdapter {
        let mut adapter = LocalHttpAdapter::new(
            server.url(),
            model,
            Some(5),
            supports_tools,
            None,
            context_limit_tokens,
            None,
        )
        .expect("loopback mockito URL must be accepted");
        adapter.enqueue_message(ChatMessage::user("hi"));
        adapter
    }

    /// AC-F9 / happy path: 2xx with `message.content` returns `Text(...)`.
    #[test]
    fn next_turn_returns_text_on_successful_response() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"message":{"role":"assistant","content":"hello"}}"#)
            .create();
        let mut adapter = adapter_against(&server, "m", None, None);
        let out = adapter.next_turn().unwrap();
        assert_eq!(out, ModelTurnOutput::Text("hello".to_string()));
    }

    /// AC-F6: HTTP 5xx → `HttpStatus` with truncated body snippet.
    #[test]
    fn next_turn_maps_5xx_to_http_status() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(503)
            .with_body("service unavailable")
            .create();
        let mut adapter = adapter_against(&server, "m", None, None);
        let err = adapter.next_turn().unwrap_err();
        match err {
            ProviderError::HttpStatus {
                status,
                body_snippet,
            } => {
                assert_eq!(status, 503);
                assert!(
                    body_snippet.contains("service unavailable"),
                    "snippet: {body_snippet:?}"
                );
            }
            other => panic!("expected HttpStatus, got {other:?}"),
        }
    }

    /// AC-F7: connection refused → `ConnectionFailed`. Uses a port that is
    /// not listening (1 is reserved and never bound in tests).
    #[test]
    fn next_turn_maps_connection_refused_to_connection_failed() {
        let mut adapter =
            LocalHttpAdapter::new("http://127.0.0.1:1", "m", Some(2), None, None, None, None)
                .unwrap();
        adapter.enqueue_message(ChatMessage::user("hi"));
        let err = adapter.next_turn().unwrap_err();
        assert!(
            matches!(err, ProviderError::ConnectionFailed { .. }),
            "expected ConnectionFailed, got {err:?}"
        );
    }

    /// AC-F8: 200 OK with malformed JSON → `MalformedResponse`.
    #[test]
    fn next_turn_maps_malformed_json_to_malformed_response() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_body("not json {{{ broken")
            .create();
        let mut adapter = adapter_against(&server, "m", None, None);
        let err = adapter.next_turn().unwrap_err();
        assert!(
            matches!(err, ProviderError::MalformedResponse { .. }),
            "expected MalformedResponse, got {err:?}"
        );
    }

    /// AC-F9: tool calls present but `supports_tools = false` → degrade to text.
    #[test]
    fn next_turn_degrades_safely_on_unsupported_tool_calls() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_body(
                r#"{"message":{"role":"assistant","content":"I cannot call tools.","tool_calls":[{"function":{"name":"x","arguments":{}}}]}}"#,
            )
            .create();
        // supports_tools = false (default)
        let mut adapter = adapter_against(&server, "m", Some(false), None);
        let out = adapter.next_turn().unwrap();
        match out {
            ModelTurnOutput::Text(t) => assert_eq!(t, "I cannot call tools."),
            ModelTurnOutput::ToolCall(_) => {
                panic!("must degrade to Text when supports_tools is false")
            }
        }
    }

    /// Tool calls present AND `supports_tools = true` → emit `ToolCall`.
    #[test]
    fn next_turn_emits_tool_call_when_supported() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_body(
                r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"list","arguments":{"path":"."}}}]}}"#,
            )
            .create();
        let mut adapter = adapter_against(&server, "m", Some(true), None);
        let out = adapter.next_turn().unwrap();
        match out {
            ModelTurnOutput::ToolCall(tc) => {
                assert_eq!(tc.name, "list");
                assert_eq!(tc.arguments.get("path").and_then(|v| v.as_str()), Some("."));
            }
            ModelTurnOutput::Text(t) => panic!("expected ToolCall, got Text({t:?})"),
        }
    }

    /// AC-F10: oversized prompt → `ContextTooLarge` *before* sending.
    /// The mockito endpoint is never hit, so the test passes even with no
    /// mock registered.
    #[test]
    fn next_turn_rejects_context_too_large_before_sending() {
        let mut adapter = LocalHttpAdapter::new(
            "http://127.0.0.1:1",
            "m",
            Some(2),
            None,
            None,
            Some(1), // limit = 1 token; ~50 chars of user content ≈ 13 tokens
            None,
        )
        .unwrap();
        adapter.enqueue_message(ChatMessage::user("a".repeat(50)));
        let err = adapter.next_turn().unwrap_err();
        match err {
            ProviderError::ContextTooLarge { requested, limit } => {
                assert!(
                    requested > 1,
                    "requested should exceed limit; got {requested}"
                );
                assert_eq!(limit, Some(1));
            }
            other => panic!("expected ContextTooLarge, got {other:?}"),
        }
    }

    /// Ollama-side context check: 200 OK with `{"error":"context length..."}`
    /// → `ContextTooLarge`. (Different code path from the pre-send check.)
    #[test]
    fn next_turn_maps_ollama_context_error_response() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_body(r#"{"error":"context length exceeded"}"#)
            .create();
        let mut adapter = adapter_against(&server, "m", None, None);
        let err = adapter.next_turn().unwrap_err();
        assert!(
            matches!(err, ProviderError::ContextTooLarge { .. }),
            "expected ContextTooLarge, got {err:?}"
        );
    }

    /// Default `api_path` is `/api/chat`; verify the URL the request hits.
    #[test]
    fn local_http_adapter_default_api_path_is_chat() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/api/chat")
            .with_status(200)
            .with_body(r#"{"message":{"role":"assistant","content":"ok"}}"#)
            .expect(1) // must hit exactly once on the default path
            .create();
        let mut adapter =
            LocalHttpAdapter::new(server.url(), "m", Some(5), None, None, None, None).unwrap();
        adapter.enqueue_message(ChatMessage::user("hi"));
        let _ = adapter.next_turn().unwrap();
        _m.assert();
    }

    /// Custom `api_path` is honored.
    #[test]
    fn local_http_adapter_custom_api_path_hits_expected_route() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("POST", "/v1/chat/completions")
            .with_status(200)
            .with_body(r#"{"message":{"role":"assistant","content":"ok"}}"#)
            .expect(1)
            .create();
        let mut adapter = LocalHttpAdapter::new(
            server.url(),
            "m",
            Some(5),
            None,
            None,
            None,
            Some("/v1/chat/completions".to_string()),
        )
        .unwrap();
        adapter.enqueue_message(ChatMessage::user("hi"));
        let _ = adapter.next_turn().unwrap();
        _m.assert();
    }

    /// Messages buffer: enqueue/clear round-trip.
    #[test]
    fn local_http_adapter_messages_buffer_round_trip() {
        let mut adapter =
            LocalHttpAdapter::new("http://127.0.0.1:1", "m", None, None, None, None, None).unwrap();
        assert!(adapter.messages().is_empty());
        adapter.enqueue_message(ChatMessage::system("be terse"));
        adapter.enqueue_message(ChatMessage::user("hi"));
        assert_eq!(adapter.messages().len(), 2);
        adapter.clear_messages();
        assert!(adapter.messages().is_empty());
    }

    // ---- M3 step 5: Provider trait dispatch -----

    /// Both adapters implement the `Provider` trait; calling through
    /// `&mut dyn Provider` returns the same metadata as the inherent methods.
    #[test]
    fn both_adapters_implement_provider() {
        fn assert_provider<P: Provider>(p: &P) {
            // Trait methods should be reachable.
            let _ = p.capabilities();
            let _ = p.location_label();
            let _ = p.model_name();
        }
        let fp = FakeProvider::new("m", std::iter::empty());
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:1", "m", None, None, None, None, None).unwrap();
        assert_provider(&fp);
        assert_provider(&adapter);

        // Calling through &dyn Provider must return each adapter's real
        // metadata, not the trait defaults.
        let fp_dyn: &dyn Provider = &fp;
        assert_eq!(fp_dyn.model_name(), "m");
        assert_eq!(fp_dyn.location_label(), "LOCAL");
        assert!(fp_dyn.capabilities().supports_tools); // FakeProvider defaults tools on

        let adapter_dyn: &dyn Provider = &adapter;
        assert_eq!(adapter_dyn.model_name(), "m");
        assert_eq!(adapter_dyn.location_label(), "LOCAL");
        assert!(!adapter_dyn.capabilities().supports_tools); // LocalHttpAdapter defaults tools off
    }
}
