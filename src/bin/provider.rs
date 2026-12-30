//! Member gateway. Local account tokens are never sent to the switch.
#[path = "provider/live.rs"]
mod live;
use umi::outbox;
impl outbox::Provider for Gateway {
    fn queue(&self) -> Option<&outbox::Queue> {
        self.queue.as_deref()
    }
    fn account(&self, h: &HeaderMap) -> Result<String, StatusCode> {
        account(self, h).cloned()
    }
    async fn dispatch(&self, sender: &str, version: &str, event: &umi::Event) -> outbox::Reply {
        if !self.accounts.values().any(|v| v == sender) {
            return Err(StatusCode::FORBIDDEN);
        }
        let body = serde_json::json!({"route_version":version,"event":event}).to_string();
        send(
            self,
            sender,
            Method::POST,
            "/v1/dispatch",
            Bytes::from(body),
        )
        .await
    }
}
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    routing::{get, post},
    Json, Router,
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};
use umi::{address, credential, provider_id};

use ring::signature::Ed25519KeyPair;
use umi::membership::{now, Request};
enum Identity {
    Legacy(String),
    Signed(String, Ed25519KeyPair),
}
use std::sync::atomic::{AtomicUsize, Ordering};
struct Gateway {
    accounts: HashMap<String, String>,
    client: reqwest::Client,
    switches: Vec<String>,
    preferred: AtomicUsize,
    identity: Identity,
    queue: Option<Arc<outbox::Queue>>,
}
async fn forward(
    State(p): State<Arc<Gateway>>,
    h: HeaderMap,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let user = account(&p, &h)?;
    // Rebuild the entire request. No untrusted account headers or alternate destinations.
    if uri.query().is_some() || uri.path().contains('%') || uri.path().contains("..") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let result = send(&p, user, method, uri.path(), body.clone()).await?;
    if let Some(queue) = &p.queue {
        if matches!(
            uri.path(),
            "/v1/accounts/resolve" | "/v1/consent" | "/v1/accounts/retire"
        ) {
            let queue = queue.clone();
            let user = user.clone();
            let reply = result.0.clone();
            tokio::task::spawn_blocking(move || queue.observe(&user, uri.path(), &body, &reply))
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }
    Ok(result)
}
fn account<'a>(p: &'a Gateway, h: &HeaderMap) -> Result<&'a String, StatusCode> {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|k| p.accounts.get(k))
        .ok_or(StatusCode::UNAUTHORIZED)
}
async fn send(
    p: &Gateway,
    user: &str,
    method: Method,
    path: &str,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let first = p.preferred.load(Ordering::Relaxed);
    let attempts = async {
        for offset in 0..p.switches.len() {
            let i = (first + offset) % p.switches.len();
            match send_to(p, &p.switches[i], user, method.clone(), path, body.clone()).await {
                Ok(reply) => {
                    if i != first {
                        let _ = p.preferred.compare_exchange(
                            first,
                            i,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        );
                    }
                    return Ok(reply);
                }
                Err((status, unconnected)) => {
                    if offset + 1 == p.switches.len()
                        || !retryable(&method, path, status, unconnected)
                    {
                        return Err(status);
                    }
                }
            }
        }
        Err(StatusCode::SERVICE_UNAVAILABLE)
    };
    tokio::time::timeout(Duration::from_secs(7), attempts)
        .await
        .unwrap_or(Err(StatusCode::GATEWAY_TIMEOUT))
}

fn retryable(method: &Method, path: &str, status: StatusCode, unconnected: bool) -> bool {
    status.is_server_error()
        && (unconnected
            || method == Method::GET
            || matches!(path, "/v1/send" | "/v1/dispatch" | "/v1/accounts/resolve")
            || path.starts_with("/v1/ack/"))
}

fn endpoints(raw: &str, signed: bool) -> Result<Vec<String>, &'static str> {
    let mut urls = Vec::new();
    for part in raw.split(',') {
        let port = part
            .trim()
            .parse::<std::num::NonZeroU16>()
            .map_err(|_| "Invalid switch port")?;
        let url = format!("http://127.0.0.1:{port}");
        if urls.contains(&url) || urls.len() >= 3 || (!signed && !urls.is_empty()) {
            return Err("Invalid switch list");
        }
        urls.push(url);
    }
    Ok(urls)
}

// A connection failure before submission is distinct from a lost response.
async fn send_to(
    p: &Gateway,
    base: &str,
    user: &str,
    method: Method,
    path: &str,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, bool)> {
    let mut req = p
        .client
        .request(method.clone(), format!("{base}{path}"))
        .header("x-umi-account", user);
    req = match &p.identity {
        Identity::Legacy(key) => req.bearer_auth(key),
        Identity::Signed(audience, key) => {
            let nonce = uuid::Uuid::new_v4().to_string();
            let event = Request {
                audience,
                account: user,
                method: method.as_str(),
                path,
                timestamp: now(),
                nonce: &nonce,
                body: &body,
            };
            req.header("x-umi-time", event.timestamp)
                .header("x-umi-nonce", &nonce)
                .header("x-umi-signature", event.sign(key))
        }
    };
    if !body.is_empty() {
        req = req.header("content-type", "application/json").body(body)
    }
    let response = req
        .send()
        .await
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.is_connect()))?;
    if !response.status().is_success() {
        return Err((response.status(), false));
    }
    response
        .json::<Value>()
        .await
        .map(Json)
        .map_err(|_| (StatusCode::BAD_GATEWAY, false))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), &'static str> {
    let name = std::env::var("UMI_PROVIDER").map_err(|_| "Missing provider")?;
    if !provider_id(&name) {
        return Err("Invalid provider");
    }
    let identity = match (
        std::env::var("UMI_MEMBER_KEY"),
        std::env::var("UMI_SIGNING_FILE"),
    ) {
        (Ok(k), Err(_)) if credential(&k) => Identity::Legacy(k),
        (Err(_), Ok(path)) => {
            let audience = std::env::var("UMI_AUDIENCE").map_err(|_| "Missing switch name")?;
            if !provider_id(&audience) {
                return Err("Invalid audience");
            }
            let key =
                Ed25519KeyPair::from_pkcs8(&std::fs::read(path).map_err(|_| "Key unavailable")?)
                    .map_err(|_| "Invalid signing key")?;
            Identity::Signed(audience, key)
        }
        _ => return Err("Choose one gateway authentication mode"),
    };
    let mut accounts = HashMap::new();
    let raw = std::env::var("UMI_ACCOUNTS").map_err(|_| "Missing local users")?;
    for (id, key) in
        serde_json::from_str::<Vec<(String, String)>>(&raw).map_err(|_| "Invalid local users")?
    {
        let user = format!("{id}@{name}");
        if !address(&user)
            || !credential(&key)
            || matches!(&identity,Identity::Legacy(k) if k==&key)
            || accounts.values().any(|x| x == &user)
            || accounts.insert(key, user).is_some()
        {
            return Err("Invalid or duplicate local user");
        }
    }
    if accounts.is_empty() {
        return Err("No accounts");
    }
    let parse = |var: &str, default: &str| {
        std::env::var(var)
            .unwrap_or_else(|_| default.into())
            .parse::<u16>()
            .map_err(|_| "Invalid port")
    };
    let ports = match std::env::var("UMI_SWITCH_PORTS") {
        Ok(v) => v,
        Err(std::env::VarError::NotPresent) => parse("UMI_NETWORK_PORT", "8790")?.to_string(),
        Err(_) => return Err("Invalid switch list"),
    };
    let switches = endpoints(&ports, matches!(&identity, Identity::Signed(..)))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "HTTP unavailable")?;
    let queue = match &identity {
        Identity::Signed(audience, _) => Some(Arc::new(
            outbox::Queue::open(&name, audience).map_err(|_| "Cannot open provider queue")?,
        )),
        Identity::Legacy(_) => None,
    };
    let provider = Arc::new(Gateway {
        accounts,
        client,
        switches,
        preferred: AtomicUsize::new(0),
        identity,
        queue,
    });
    let app = Router::new()
        .route("/v1/live", get(live::upgrade))
        .route("/v1/outbox", post(outbox::enqueue::<Gateway>))
        .route("/v1/outbox/{ticket}/retry", post(outbox::retry::<Gateway>))
        .route("/v1/outbox/{ticket}", get(outbox::status::<Gateway>))
        .route("/v1/providers", get(forward))
        .route("/v1/accounts/register", post(forward))
        .route("/v1/accounts/resolve", post(forward))
        .route("/v1/accounts/retire", post(forward))
        .route("/v1/consent", post(forward))
        .route("/v1/send", post(forward))
        .route("/v1/identity", post(forward))
        .route("/v1/contacts", get(forward))
        .route("/v1/inbox", get(forward))
        .route("/v1/ack/{seq}", post(forward))
        .route("/v1/status/{seq}", get(forward))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(provider.clone());
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", parse("UMI_PROVIDER_PORT", "0")?))
        .await
        .map_err(|_| "Cannot bind")?;
    if let Some(q) = &provider.queue {
        for _ in 0..2 {
            tokio::spawn(outbox::work(provider.clone(), q.clone()));
        }
    }
    println!("{}", listener.local_addr().unwrap());
    axum::serve(listener, app)
        .await
        .map_err(|_| "Gateway stopped")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn port_rules() {
        assert_eq!(endpoints("12, 13", true).unwrap().len(), 2);
        for raw in ["", "0", "22,022", "1,2,3,4", "127.0.0.1:90", "1,", "65536"] {
            assert!(endpoints(raw, true).is_err())
        }
        assert!(endpoints("1,2", false).is_err());
    }
    #[test]
    fn retry_policy() {
        for path in [
            "/v1/consent",
            "/v1/accounts/register",
            "/v1/accounts/retire",
        ] {
            assert!(!retryable(
                &Method::POST,
                path,
                StatusCode::SERVICE_UNAVAILABLE,
                false
            ));
            assert!(retryable(
                &Method::POST,
                path,
                StatusCode::SERVICE_UNAVAILABLE,
                true
            ));
        }
        for path in [
            "/v1/send",
            "/v1/dispatch",
            "/v1/ack/3",
            "/v1/accounts/resolve",
        ] {
            assert!(retryable(
                &Method::POST,
                path,
                StatusCode::BAD_GATEWAY,
                false
            ));
            for status in [403, 409, 429] {
                assert!(!retryable(
                    &Method::POST,
                    path,
                    StatusCode::from_u16(status).unwrap(),
                    false
                ))
            }
        }
    }
}
