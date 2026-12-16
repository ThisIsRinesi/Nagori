use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Ollama,
    OpenaiCompatible,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NarrationConfig {
    pub enabled: bool,
    pub provider: Provider,
    pub endpoint: String,
    pub model: String,
    pub temperature: f64,
    pub max_tokens: u16,
    pub seed: u32,
    pub timeout_seconds: u64,
}
impl Default for NarrationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: Provider::Ollama,
            endpoint: "http://127.0.0.1:11434".into(),
            model: String::new(),
            temperature: 0.2,
            max_tokens: 192,
            seed: 42,
            timeout_seconds: 8,
        }
    }
}
#[derive(Debug)]
pub struct Endpoint {
    pub address: SocketAddr,
    pub host: String,
    pub base: String,
}
impl NarrationConfig {
    pub fn validate(&self) -> Result<()> {
        self.local_endpoint()?;
        ensure!(
            self.model.len() <= 128 && !self.model.chars().any(char::is_control),
            "invalid model"
        );
        ensure!(
            self.temperature.is_finite()
                && (0.0..=0.5).contains(&self.temperature)
                && (64..=2048).contains(&self.max_tokens)
                && (1..=10).contains(&self.timeout_seconds),
            "generation bounds exceeded"
        );
        Ok(())
    }
    pub fn local_endpoint(&self) -> Result<Endpoint> {
        ensure!(
            self.endpoint.len() <= 256
                && !self
                    .endpoint
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace() || "@?#\\".contains(c)),
            "invalid local endpoint"
        );
        let raw = self
            .endpoint
            .strip_prefix("http://")
            .ok_or_else(|| anyhow::anyhow!("only local HTTP is supported"))?;
        let (authority, path) = raw.split_once('/').unwrap_or((raw, ""));
        let authority = if let Some(port) = authority.strip_prefix("localhost:") {
            format!("127.0.0.1:{port}")
        } else {
            authority.to_owned()
        };
        let address: SocketAddr = authority.parse()?;
        ensure!(
            address.ip().is_loopback() && address.port() > 0,
            "nonlocal endpoints require separate approval and are unsupported"
        );
        ensure!(
            !matches!(address.ip(),IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some()),
            "mapped addresses unsupported"
        );
        let base = path.trim_end_matches('/');
        ensure!(
            base.is_empty()
                || matches!(
                    (self.provider, base),
                    (Provider::Ollama, "api") | (Provider::OpenaiCompatible, "v1")
                ),
            "unsupported API prefix"
        );
        Ok(Endpoint {
            address,
            host: authority,
            base: if base.is_empty() {
                match self.provider {
                    Provider::Ollama => "/api".into(),
                    Provider::OpenaiCompatible => "/v1".into(),
                }
            } else {
                format!("/{base}")
            },
        })
    }
}
