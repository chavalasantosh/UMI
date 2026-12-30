use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use umi::{address, credential, provider_id, Adapter, Error, JsonAdapter, Network};

struct Service {
    members: bool,
    tokens: HashMap<String, String>,
    db: Mutex<Network>,
}
type App = Arc<Service>;
type Reply = Result<Json<Value>, StatusCode>;
impl Service {
    fn identity<'a>(&'a self, h: &'a HeaderMap) -> Result<&'a str, StatusCode> {
        let principal = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(|k| self.tokens.get(k))
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if !self.members {
            return Ok(principal);
        }
        let user = h
            .get("x-umi-account")
            .and_then(|v| v.to_str().ok())
            .ok_or(StatusCode::FORBIDDEN)?;
        if !address(user) || user.split_once('@').map(|(_, id)| id) != Some(principal.as_str()) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(user)
    }
    fn known(&self, name: &str) -> bool {
        if !address(name) {
            return false;
        }
        let key = if self.members {
            name.split_once('@').unwrap().1
        } else {
            name
        };
        self.tokens.values().any(|x| x == key)
    }
}
async fn directory(State(p): State<App>, h: HeaderMap) -> Reply {
    p.identity(&h)?;
    let names: std::collections::BTreeSet<_> = p
        .tokens
        .values()
        .map(|s| s.split_once('@').map_or(s.as_str(), |v| v.1))
        .collect();
    Ok(Json(
        json!({"version":1,"providers":names,"features":["text","consent","ack","status"],"max_utf8_bytes":4096,"e2ee":false}),
    ))
}
fn run(p: App, h: HeaderMap, f: impl FnOnce(&mut Network, &str) -> Result<Value, Error>) -> Reply {
    let me = p.identity(&h)?.to_owned();
    let mut db = p.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    f(&mut db, &me).map(Json).map_err(|e| match e {
        Error::Denied => StatusCode::FORBIDDEN,
        Error::Invalid => StatusCode::BAD_REQUEST,
        Error::Conflict => StatusCode::CONFLICT,
        Error::Storage => StatusCode::INTERNAL_SERVER_ERROR,
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    peer: String,
    allow: bool,
}
async fn consent(State(p): State<App>, h: HeaderMap, Json(g): Json<Grant>) -> Reply {
    let known = p.known(&g.peer);
    run(p, h, |db, me| {
        if !known && g.allow {
            return Err(Error::Denied);
        }
        db.consent(me, &g.peer, g.allow)?;
        Ok(json!({"allow":g.allow}))
    })
}
async fn submit(State(p): State<App>, h: HeaderMap, Json(v): Json<Value>) -> Reply {
    p.identity(&h)?;
    let event = JsonAdapter
        .normalize(v)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if !p.known(&event.to) {
        return Err(StatusCode::FORBIDDEN);
    }
    run(p, h, |db, me| {
        let (seq, state) = db.submit(me, event)?;
        Ok(json!({"seq":seq,"state":state}))
    })
}
async fn inbox(State(p): State<App>, h: HeaderMap) -> Reply {
    run(p, h, |db, me| {
        Ok(Value::Array(
            db.inbox(me)?
                .iter()
                .map(|v| JsonAdapter.render(v))
                .collect::<Result<_, _>>()?,
        ))
    })
}
async fn ack(State(p): State<App>, h: HeaderMap, Path(seq): Path<i64>) -> Reply {
    run(p, h, |db, me| {
        db.ack(me, seq)?;
        Ok(json!({"accepted":true}))
    })
}
async fn status(State(p): State<App>, h: HeaderMap, Path(seq): Path<i64>) -> Reply {
    run(p, h, |db, me| Ok(json!({"state":db.status(me,seq)?})))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), &'static str> {
    let (members, raw) = match (std::env::var("UMI_MEMBERS"), std::env::var("UMI_ENDPOINTS")) {
        (Ok(s), Err(_)) => (true, s),
        (Err(_), Ok(s)) => (false, s),
        _ => return Err("Set exactly one of UMI_MEMBERS or UMI_ENDPOINTS"),
    };
    let entries: Vec<(String, String)> =
        serde_json::from_str(&raw).map_err(|_| "Invalid registry")?;
    let mut tokens = HashMap::new();
    for (name, key) in entries {
        if !(if members {
            provider_id(&name)
        } else {
            address(&name)
        }) || !credential(&key)
            || tokens.values().any(|s| s == &name)
            || tokens.insert(key, name).is_some()
        {
            return Err("Invalid or duplicate endpoint");
        }
    }
    if tokens.len() < 2 {
        return Err("Configure at least two endpoints");
    }
    let mut db = Network::open(if members {
        "switch.sqlite"
    } else {
        "network.sqlite"
    })
    .map_err(|_| "Database unavailable")?;
    if members {
        db.reconcile(tokens.values().map(String::as_str))
            .map_err(|_| "Cannot apply provider registry")?;
    }
    let service = Arc::new(Service {
        members,
        tokens,
        db: Mutex::new(db),
    });
    let app = Router::new()
        .route("/v1/providers", get(directory))
        .route("/v1/consent", post(consent))
        .route("/v1/send", post(submit))
        .route("/v1/inbox", get(inbox))
        .route("/v1/ack/{seq}", post(ack))
        .route("/v1/status/{seq}", get(status))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(service);
    let port = std::env::var("UMI_NETWORK_PORT")
        .unwrap_or_else(|_| "8790".into())
        .parse::<u16>()
        .map_err(|_| "Bad port")?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|_| "Cannot bind")?;
    println!("{}", listener.local_addr().unwrap());
    axum::serve(listener, app)
        .await
        .map_err(|_| "Server stopped")
}
