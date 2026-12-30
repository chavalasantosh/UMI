//! Standalone UMI v1 provider for one operator-bound account per instance.
//! Keys stay with the operator. This crate has no dependency on the UMI SDK.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as CODEC, Engine};
use reqwest::Client;
use ring::signature::Ed25519KeyPair;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, PartialEq)]
pub enum Fault {
    Setup,
    Transport,
    Rejected(u16),
    InvalidReply,
}
type Result<T> = std::result::Result<T, Fault>;
pub struct Harbor {
    client: Client,
    port: u16,
    network: String,
    address: String,
    signing: Ed25519KeyPair,
}
fn name(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn frame(fields: [&str; 6], payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"UMI-SWITCH/1\n".to_vec();
    for field in fields {
        bytes.extend_from_slice(field.as_bytes());
        bytes.push(10);
    }
    bytes.extend_from_slice(payload);
    bytes
}
impl Harbor {
    pub fn new(port: u16, network: &str, address: &str, key: &[u8]) -> Result<Self> {
        let (user, domain) = address.split_once('@').ok_or(Fault::Setup)?;
        if port == 0
            || !name(network)
            || !name(domain)
            || !(1..=128).contains(&user.len())
            || !user
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        {
            return Err(Fault::Setup);
        }
        Ok(Self {
            port,
            network: network.into(),
            address: address.into(),
            signing: Ed25519KeyPair::from_pkcs8(key).map_err(|_| Fault::Setup)?,
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
                .map_err(|_| Fault::Setup)?,
        })
    }
    async fn call(&self, path: &str, data: Option<Value>) -> Result<Value> {
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Fault::Setup)?
            .as_secs()
            .to_string();
        let unique = Uuid::new_v4().to_string();
        let url = format!("http://127.0.0.1:{}{}", self.port, path);
        let (verb, request, body) = match data {
            Some(v) => (
                "POST",
                self.client
                    .post(url)
                    .header("content-type", "application/json"),
                v.to_string().into_bytes(),
            ),
            None => ("GET", self.client.get(url), Vec::new()),
        };
        let raw = frame(
            [&self.network, &self.address, verb, path, &clock, &unique],
            &body,
        );
        let signature = CODEC.encode(self.signing.sign(&raw).as_ref());
        let response = request
            .header("x-umi-account", &self.address)
            .header("x-umi-time", clock)
            .header("x-umi-nonce", unique)
            .header("x-umi-signature", signature)
            .body(body)
            .send()
            .await
            .map_err(|_| Fault::Transport)?;
        if response.status().as_u16() != 200 {
            return Err(Fault::Rejected(response.status().as_u16()));
        }
        response.json().await.map_err(|_| Fault::InvalidReply)
    }
    pub async fn resolve(&self, peer: &str) -> Result<Value> {
        let v = self
            .call("/v1/accounts/resolve", Some(json!({"peer":peer})))
            .await?;
        if v["address"] != peer {
            return Err(Fault::InvalidReply);
        }
        Ok(v)
    }
    pub async fn dispatch(&self, version: &str, id: &str, to: &str, text: &str) -> Result<Value> {
        self.call(
            "/v1/dispatch",
            Some(json!({"route_version":version,"event":{"id":id,"to":to,"text":text}})),
        )
        .await
    }
    pub async fn register(&self) -> Result<Value> {
        self.call("/v1/accounts/register", Some(json!({}))).await
    }
    pub async fn consent(&self, peer: &str, allow: bool) -> Result<Value> {
        self.call("/v1/consent", Some(json!({ "allow":allow,"peer":peer })))
            .await
    }
    pub async fn send(&self, id: &str, to: &str, text: &str) -> Result<Value> {
        self.call("/v1/send", Some(json!({"id":id,"to":to,"text":text})))
            .await
    }
    pub async fn identity(&self, command: Value) -> Result<Value> {
        self.call("/v1/identity", Some(command)).await
    }
    pub async fn contacts(&self) -> Result<Value> {
        let v = self.call("/v1/contacts", None).await?;
        if !v.is_array() {
            return Err(Fault::InvalidReply);
        }
        Ok(v)
    }
    pub async fn inbox(&self) -> Result<Value> {
        let v = self.call("/v1/inbox", None).await?;
        if !v.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|m| m["to"] == self.address && m["seq"].as_i64().is_some_and(|n| n > 0))
        }) {
            return Err(Fault::InvalidReply);
        }
        Ok(v)
    }
    pub async fn ack(&self, seq: i64) -> Result<Value> {
        self.call(&format!("/v1/ack/{seq}"), Some(json!({}))).await
    }
    pub async fn status(&self, seq: i64) -> Result<Value> {
        self.call(&format!("/v1/status/{seq}"), None).await
    }
}
#[test]
fn signed_fixture() {
    let raw = frame(
        [
            "lab",
            "b@harbor",
            "POST",
            "/v1/send",
            "1700000000",
            "00000000-0000-4000-8000-000000000001",
        ],
        br#"{"id":"1","text":"hi","to":"a@orbit"}"#,
    );
    assert_eq!(raw, include_bytes!("../../docs/request-v1.txt"));
}
