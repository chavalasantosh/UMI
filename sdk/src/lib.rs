#![doc = include_str!("../README.md")]
//! Typed client for applications calling their local UMI gateway.
//! Provider signing credentials belong to the gateway and never enter this client.

use reqwest::{Client, Method, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Failure {
    Configuration,
    Transport,
    Rejected(u16),
    MalformedResponse,
}
type Result<T> = std::result::Result<T, Failure>;
#[derive(Clone)]
pub struct Gateway {
    client: Client,
    base: String,
    token: String,
}
#[derive(Deserialize, Debug, PartialEq)]
pub struct Account {
    pub address: String,
    pub account_id: String,
}
#[derive(Deserialize, Debug)]
pub struct Directory {
    pub version: u32,
    pub providers: Vec<String>,
    pub features: Vec<String>,
    pub max_utf8_bytes: usize,
    pub e2ee: bool,
}
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Pending,
    Accepted,
    Cancelled,
}
#[derive(Debug, Deserialize, PartialEq)]
pub struct Receipt {
    pub seq: i64,
    pub state: State,
}
#[derive(Debug, Deserialize)]
struct Status {
    state: State,
}
#[derive(Debug, Deserialize, PartialEq)]
pub struct Contact {
    pub peer: String,
    pub mutual: bool,
}
impl Gateway {
    pub async fn identity(&self, command: Value) -> Result<Value> {
        self.call("identity", Some(command)).await
    }
    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        self.call("contacts", None).await
    }
    pub fn local(port: u16, token: String) -> Result<Self> {
        if port == 0 || !credential(&token) {
            return Err(Failure::Configuration);
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| Failure::Configuration)?;
        Ok(Self {
            client,
            base: format!("http://127.0.0.1:{port}/v1"),
            token,
        })
    }
    async fn call<T: DeserializeOwned>(&self, path: &str, data: Option<Value>) -> Result<T> {
        let method = if data.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let mut req = self
            .client
            .request(method, format!("{}/{}", self.base, path))
            .bearer_auth(&self.token);
        if let Some(body) = data {
            req = req.json(&body)
        }
        let r = req.send().await.map_err(|_| Failure::Transport)?;
        if r.status() != StatusCode::OK {
            return Err(Failure::Rejected(r.status().as_u16()));
        }
        r.json().await.map_err(|_| Failure::MalformedResponse)
    }
    pub async fn providers(&self) -> Result<Directory> {
        self.call("providers", None).await
    }
    pub async fn register(&self) -> Result<Account> {
        self.call("accounts/register", Some(json!({}))).await
    }
    pub async fn resolve(&self, peer: &str) -> Result<Account> {
        self.call("accounts/resolve", Some(json!({"peer":peer})))
            .await
    }
    /// A successful response acknowledges the request only. Resolve to check mutual consent.
    pub async fn consent(&self, peer: &str, allow: bool) -> Result<()> {
        self.call::<Value>("consent", Some(json!({"peer":peer,"allow":allow})))
            .await
            .map(|_| ())
    }
    /// Reuse the identical event ID and payload on ambiguous transport errors.
    pub async fn send(&self, event: &Event) -> Result<Receipt> {
        self.call("send", Some(json!(event))).await
    }
    pub async fn inbox(&self) -> Result<Vec<Delivery>> {
        self.call("inbox", None).await
    }
    pub async fn ack(&self, seq: i64) -> Result<()> {
        self.call::<Value>(&format!("ack/{seq}"), Some(json!({})))
            .await
            .map(|_| ())
    }
    pub async fn status(&self, seq: i64) -> Result<State> {
        Ok(self
            .call::<Status>(&format!("status/{seq}"), None)
            .await?
            .state)
    }
    /// Permanently reserve the caller's address and end all associated routes.
    pub async fn retire(&self, account_id: &str) -> Result<()> {
        self.call::<Value>("accounts/retire", Some(json!({"account_id":account_id})))
            .await
            .map(|_| ())
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: String,
    pub to: String,
    pub text: String,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Delivery {
    pub seq: i64,
    pub from: String,
    #[serde(flatten)]
    pub event: Event,
}
pub fn credential(key: &str) -> bool {
    (32..=256).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum QueueState {
    Queued,
    Submitted,
    Rejected,
    Cancelled,
    Uncertain,
}
#[derive(Debug, Deserialize)]
pub struct Ticket {
    pub ticket: i64,
    pub state: QueueState,
    pub seq: Option<i64>,
    pub attempts: u32,
}
impl Gateway {
    /// Persist an event on the local signed gateway. Resolve the approved peer online first.
    pub async fn enqueue(&self, event: &Event) -> Result<Ticket> {
        self.call("outbox", Some(json!(event))).await
    }
    /// Local status remains available while the switch is unreachable.
    pub async fn ticket(&self, id: i64) -> Result<Ticket> {
        self.call(&format!("outbox/{id}"), None).await
    }
}
impl Gateway {
    /// Start another retry window on an uncertain ticket without changing its ID or route.
    pub async fn retry_ticket(&self, id: i64) -> Result<Ticket> {
        self.call(&format!("outbox/{id}/retry"), Some(json!({})))
            .await
    }
}

mod live;
pub use live::Live;
pub mod one_id;
