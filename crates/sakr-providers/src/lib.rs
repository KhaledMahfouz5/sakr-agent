//! Provider abstraction and deterministic Fake provider for offline testing (`MODEL-001`, `Section 9.2`).

use sakr_core::{CoreError, ToolCall};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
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

/// Model output emitted by a provider turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelTurnOutput {
    /// Plain assistant text response.
    Text(String),
    /// Structured tool call requested by the model.
    ToolCall(ToolCall),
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
/// with OpenAI-compatible local servers (`docs/decisions.md` D-004).
///
/// In M3 step 2 this is a skeleton: construction validates the endpoint and
/// `next_turn` is unimplemented. M3 step 3 stores the `ureq::Agent` configured
/// with the per-request timeout; M3 step 4 wires the actual HTTP request.
#[derive(Debug, Clone)]
pub struct LocalHttpAdapter {
    endpoint: String,
    model_name: String,
    request_timeout_seconds: u64,
    capabilities: ProviderCapabilities,
    http_client: ureq::Agent,
}

impl LocalHttpAdapter {
    /// Creates a new local HTTP adapter. Refuses non-loopback endpoints with
    /// [`ProviderError::EndpointNotLocal`] as defense in depth on top of
    /// `SakrConfig::validate`.
    ///
    /// Capabilities default to the conservative value when the corresponding
    /// `Option<bool>` is `None` (per `MODEL-011`: degrade safely, do not assume
    /// every model supports reliable tool calls).
    pub fn new(
        endpoint: impl Into<String>,
        model_name: impl Into<String>,
        request_timeout_seconds: Option<u64>,
        supports_tools: Option<bool>,
        supports_streaming: Option<bool>,
        context_limit_tokens: Option<usize>,
    ) -> Result<Self, ProviderError> {
        let endpoint = endpoint.into();
        if !endpoint_is_loopback(&endpoint) {
            return Err(ProviderError::EndpointNotLocal { endpoint });
        }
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
            model_name: model_name.into(),
            request_timeout_seconds,
            capabilities,
            http_client,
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

    /// Advances one provider turn. Skeleton in M3 step 2; implemented in step 4.
    #[allow(clippy::unimplemented)] // intentional placeholder; replaced in M3 step 4
    pub fn next_turn(&mut self) -> Result<ModelTurnOutput, ProviderError> {
        unimplemented!("LocalHttpAdapter::next_turn is wired in M3 step 4")
    }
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
        );
        assert!(adapter.is_ok());
    }

    #[test]
    fn local_http_adapter_accepts_ipv4_loopback_full_range() {
        for octet in [0u8, 1, 50, 127, 200, 254] {
            let endpoint = format!("http://127.{octet}.1:11434");
            let adapter = LocalHttpAdapter::new(endpoint.clone(), "m", None, None, None, None);
            assert!(
                adapter.is_ok(),
                "127/8 loopback must be accepted: {endpoint}"
            );
        }
    }

    #[test]
    fn local_http_adapter_accepts_localhost() {
        let adapter = LocalHttpAdapter::new("http://localhost:11434", "m", None, None, None, None);
        assert!(adapter.is_ok());
    }

    #[test]
    fn local_http_adapter_accepts_ipv6_loopback() {
        let adapter = LocalHttpAdapter::new("http://[::1]:11434", "m", None, None, None, None);
        assert!(
            adapter.is_ok(),
            "IPv6 loopback [::1] must be accepted; url::Url now parses it"
        );
    }

    #[test]
    fn local_http_adapter_rejects_malformed_endpoint() {
        let err =
            LocalHttpAdapter::new("not a url at all", "m", None, None, None, None).unwrap_err();
        assert!(
            matches!(err, ProviderError::EndpointNotLocal { .. }),
            "malformed URL must surface as EndpointNotLocal (host = None → not loopback)"
        );
    }

    #[test]
    fn local_http_adapter_rejects_rfc1918_endpoint() {
        let err = LocalHttpAdapter::new("http://192.168.1.10:11434", "m", None, None, None, None)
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
        let err = LocalHttpAdapter::new("http://203.0.113.1:11434", "m", None, None, None, None)
            .unwrap_err();
        assert!(matches!(err, ProviderError::EndpointNotLocal { .. }));
    }

    #[test]
    fn local_http_adapter_uses_default_timeout_when_unset() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None).unwrap();
        assert_eq!(adapter.request_timeout_seconds(), 60);
    }

    #[test]
    fn local_http_adapter_uses_provided_timeout() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", Some(120), None, None, None)
                .unwrap();
        assert_eq!(adapter.request_timeout_seconds(), 120);
    }

    #[test]
    fn local_http_adapter_default_capabilities_are_conservative() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None).unwrap();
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
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None).unwrap();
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
        )
        .unwrap();
        assert_eq!(adapter.model_name(), "qwen2.5-coder:7b");
    }

    #[test]
    fn local_http_adapter_endpoint_returned() {
        let adapter =
            LocalHttpAdapter::new("http://127.0.0.1:11434", "m", None, None, None, None).unwrap();
        assert_eq!(adapter.endpoint(), "http://127.0.0.1:11434");
    }
}
