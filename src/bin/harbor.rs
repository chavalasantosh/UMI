//! Harbor's local account boundary. Direct and queued text use the independent Harbor signer.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, Uri},
    routing::{get, post},
    Json, Router,
};
use harbor_provider::{Fault, Harbor};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

use umi::outbox::{self, Provider};
struct Users {
    tokens: HashMap<String, String>,
    signers: HashMap<String, Harbor>,
    queue: Arc<outbox::Queue>,
}
fn fault(e: Fault) -> StatusCode {
    match e {
        Fault::Rejected(n) => StatusCode::from_u16(n).unwrap_or(StatusCode::BAD_GATEWAY),
        _ => StatusCode::BAD_GATEWAY,
    }
}
impl Provider for Users {
    fn queue(&self) -> Option<&outbox::Queue> {
        Some(&self.queue)
    }
    fn account(&self, headers: &HeaderMap) -> Result<String, StatusCode> {
        let mut auth = headers.get_all("authorization").iter();
        let me = auth
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(|token| self.tokens.get(token))
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if auth.next().is_some() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(me.clone())
    }
    async fn dispatch(&self, sender: &str, version: &str, event: &umi::Event) -> outbox::Reply {
        let user = self.signers.get(sender).ok_or(StatusCode::FORBIDDEN)?;
        user.dispatch(version, &event.id, &event.to, &event.text)
            .await
            .map(Json)
            .map_err(fault)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resolve {
    peer: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    peer: String,
    allow: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    id: String,
    to: String,
    text: String,
}

async fn request(
    State(users): State<Arc<Users>>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let address = users.account(&headers)?;
    let me = users
        .signers
        .get(&address)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let bad = StatusCode::BAD_REQUEST;
    if uri.query().is_some() {
        return Err(bad);
    }
    let empty = body.is_empty()
        || serde_json::from_slice::<Value>(&body).ok() == Some(serde_json::json!({}));
    let sequence = || {
        uri.path()
            .rsplit('/')
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|n| *n > 0)
            .ok_or(bad)
    };
    let result = match uri.path() {
        "/v1/accounts/register" if empty => me.register().await,
        "/v1/accounts/resolve" => {
            let r: Resolve = serde_json::from_slice(&body).map_err(|_| bad)?;
            me.resolve(&r.peer).await
        }
        "/v1/consent" => {
            let c: Consent = serde_json::from_slice(&body).map_err(|_| bad)?;
            me.consent(&c.peer, c.allow).await
        }
        "/v1/send" => {
            let m: Message = serde_json::from_slice(&body).map_err(|_| bad)?;
            me.send(&m.id, &m.to, &m.text).await
        }
        "/v1/identity" => {
            me.identity(serde_json::from_slice(&body).map_err(|_| bad)?)
                .await
        }
        "/v1/contacts" if body.is_empty() => me.contacts().await,
        "/v1/inbox" if body.is_empty() => me.inbox().await,
        p if p.starts_with("/v1/status/") && body.is_empty() => me.status(sequence()?).await,
        p if p.starts_with("/v1/ack/") && empty => me.ack(sequence()?).await,
        _ => return Err(bad),
    };
    let reply = result.map_err(fault)?;
    if matches!(uri.path(), "/v1/consent" | "/v1/accounts/resolve") {
        let queue = users.queue.clone();
        return tokio::task::spawn_blocking(move || {
            queue
                .observe(&address, uri.path(), &body, &reply)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            Ok(Json(reply))
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    Ok(Json(reply))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), &'static str> {
    let env = |k| std::env::var(k).map_err(|_| "Missing Harbor configuration");
    let key = std::fs::read(env("UMI_SIGNING_FILE")?).map_err(|_| "Key unavailable")?;
    let network = env("UMI_AUDIENCE")?;
    let name = env("UMI_PROVIDER")?;
    let switch = env("UMI_NETWORK_PORT")?
        .parse()
        .map_err(|_| "Invalid switch port")?;
    let accounts: Vec<(String, String)> =
        serde_json::from_str(&env("UMI_ACCOUNTS")?).map_err(|_| "Invalid accounts")?;
    let mut users = HashMap::new();
    let mut signers = HashMap::new();
    for (local, token) in accounts {
        let address = format!("{local}@{name}");
        let user =
            Harbor::new(switch, &network, &address, &key).map_err(|_| "Invalid Harbor identity")?;
        if !(32..=256).contains(&token.len())
            || !token.bytes().all(|b| b.is_ascii_graphic())
            || signers.insert(address.clone(), user).is_some()
            || users.insert(token, address).is_some()
        {
            return Err("Invalid credentials");
        }
    }
    if users.is_empty() {
        return Err("Missing accounts");
    }
    let queue =
        Arc::new(outbox::Queue::open(&name, &network).map_err(|_| "Cannot open Harbor queue")?);
    let users = Arc::new(Users {
        tokens: users,
        signers,
        queue: queue.clone(),
    });
    let app = Router::new()
        .route("/v1/accounts/resolve", post(request))
        .route("/v1/outbox", post(outbox::enqueue::<Users>))
        .route("/v1/outbox/{ticket}", get(outbox::status::<Users>))
        .route("/v1/outbox/{ticket}/retry", post(outbox::retry::<Users>))
        .route("/v1/accounts/register", post(request))
        .route("/v1/consent", post(request))
        .route("/v1/send", post(request))
        .route("/v1/identity", post(request))
        .route("/v1/contacts", get(request))
        .route("/v1/inbox", get(request))
        .route("/v1/ack/{seq}", post(request))
        .route("/v1/status/{seq}", get(request))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(users.clone());
    let port = env("UMI_PROVIDER_PORT")?
        .parse::<u16>()
        .map_err(|_| "Invalid listener port")?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|_| "Bind failed")?;
    for _ in 0..2 {
        tokio::spawn(outbox::work(users.clone(), queue.clone()));
    }
    let addr = listener.local_addr().map_err(|_| "Cannot read bound address")?;
    println!("{addr}");
    axum::serve(listener, app)
        .await
        .map_err(|_| "Server failed")
}
