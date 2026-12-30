//! Disposable loopback-only learning console. One operator controls both accounts.
#[path = "lab/archive.rs"]
mod archive;
#[path = "lab/history.rs"]
mod history;
#[path = "lab/setup.rs"]
mod setup;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
    Json, Router,
};

use serde_json::{json, Value};
use setup::*;
use std::sync::Arc;
use umi::{
    sdk::{Failure, Gateway},
    Event,
};
struct Session {
    archive_gate: Arc<tokio::sync::Semaphore>,
    a: Gateway,
    lab: tokio::sync::Mutex<Lab>,
    token: String,
    host: String,
    histories: [tokio::sync::Mutex<history::History>; 2],
    grants: tokio::sync::Mutex<[bool; 2]>,
}
#[derive(serde::Deserialize)]
struct Action {
    side: String,
    op: String,
    allow: Option<bool>,
    id: Option<String>,
    text: Option<String>,
    seq: Option<i64>,
}
fn code(n: u16) -> StatusCode {
    StatusCode::from_u16(n).unwrap_or(StatusCode::BAD_GATEWAY)
}
fn gateway_error(e: Failure) -> StatusCode {
    match e {
        Failure::Rejected(n) => code(n),
        _ => StatusCode::BAD_GATEWAY,
    }
}
fn authorize(s: &Session, headers: &HeaderMap) -> Result<(), StatusCode> {
    if headers.get("host").is_none_or(|h| h != s.host.as_str())
        || headers.get("x-lab").is_none_or(|h| h != s.token.as_str())
    {
        return Err(code(403));
    }
    Ok(())
}
async fn archive_api(
    State(s): State<Arc<Session>>,
    headers: HeaderMap,
    Json(r): Json<archive::Request>,
) -> Result<Json<Value>, StatusCode> {
    authorize(&s, &headers)?;
    let permit = s
        .archive_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| code(429))?;
    let lines = if r.action == "save" {
        let a = s.histories[0].lock().await;
        let b = s.histories[1].lock().await;
        Some([a.snapshot(), b.snapshot()])
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        archive::run(r, lines).map(Json)
    })
    .await
    .map_err(|_| code(500))?
}
async fn api(
    State(s): State<Arc<Session>>,
    headers: HeaderMap,
    Json(v): Json<Action>,
) -> Result<Json<Value>, StatusCode> {
    authorize(&s, &headers)?;
    let a = match v.side.as_str() {
        "a" => true,
        "b" => false,
        _ => return Err(code(400)),
    };
    let history = &s.histories[usize::from(!a)];
    if v.op == "history" {
        return Ok(Json(json!(history.lock().await.snapshot())));
    }
    if v.op == "switch" {
        let mut lab = s.lab.lock().await;
        match v.allow {
            Some(true) => lab.start_switch().map_err(|_| code(503))?,
            Some(false) if lab.switch_online() => {
                let b = lab.active().ok_or(code(409))?;
                s.a.resolve(B).await.map_err(gateway_error)?;
                b.resolve(A).await.map_err(gateway_error)?;
                lab.stop_switch();
            }
            _ => {}
        }
        return Ok(Json(json!({"online":lab.switch_online()})));
    }
    if v.op == "permission" {
        return Ok(Json(
            json!({"allow":s.grants.lock().await[usize::from(!a)],"online":a||s.lab.lock().await.active().is_some()}),
        ));
    }
    if !a && v.op == "power" {
        let online = v.allow.ok_or(code(400))?;
        let mut lab = s.lab.lock().await;
        if online {
            if lab.active().is_none() {
                lab.start_harbor();
            }
        } else {
            lab.stop_harbor();
        }
        return Ok(Json(json!({"online":lab.active().is_some()})));
    }
    let (gateway, peer) = if a {
        (s.a.clone(), B)
    } else {
        (s.lab.lock().await.active().ok_or(code(503))?, A)
    };
    let reply = match v.op.as_str() {
        "consent" => {
            let mut grants = s.grants.lock().await;
            let allow = v.allow.ok_or(code(400))?;
            gateway.consent(peer, allow).await.map_err(gateway_error)?;
            grants[usize::from(!a)] = allow;
            json!({"allow":allow})
        }
        "status" => {
            let seq = v.seq.ok_or(code(400))?;
            let state = format!("{:?}", gateway.status(seq).await.map_err(gateway_error)?);
            history.lock().await.receipt(seq, &state);
            json!({"state":state})
        }
        "ticket" | "retry_ticket" => {
            let id = v.seq.ok_or(code(400))?;
            let t = if v.op == "ticket" {
                gateway.ticket(id).await
            } else {
                gateway.retry_ticket(id).await
            }
            .map_err(gateway_error)?;
            let state = format!("{:?}", t.state);
            history.lock().await.ticket(id, t.seq, &state);
            json!({"state":state,"seq":t.seq,"attempts":t.attempts})
        }
        "send" | "queue" => {
            let m = Event {
                id: v.id.ok_or(code(400))?,
                to: peer.into(),
                text: v.text.ok_or(code(400))?,
            };
            if v.op == "queue" {
                let t = gateway.enqueue(&m).await.map_err(gateway_error)?;
                let state = format!("{:?}", t.state);
                json!(history.lock().await.record(
                    &m,
                    true,
                    t.seq,
                    Some(t.ticket),
                    if t.seq.is_some() { "Pending" } else { &state }
                ))
            } else {
                let r = gateway.send(&m).await.map_err(gateway_error)?;
                json!(history.lock().await.record(
                    &m,
                    true,
                    Some(r.seq),
                    None,
                    &format!("{:?}", r.state)
                ))
            }
        }
        "inbox" => {
            let items = gateway.inbox().await.map_err(gateway_error)?;
            let mut log = history.lock().await;
            for item in &items {
                log.record(&item.event, false, Some(item.seq), None, "Received");
            }
            json!(items)
        }
        "ack" => {
            gateway
                .ack(v.seq.ok_or(code(400))?)
                .await
                .map_err(gateway_error)?;
            json!({"accepted":true})
        }
        _ => return Err(code(400)),
    };
    Ok(Json(reply))
}
#[tokio::main]
async fn main() {
    if archive::cleanup().is_err() {
        eprintln!("Archive cleanup unavailable");
    }
    let exe = std::env::current_exe().unwrap();
    let sibling = |n: &str| exe.with_file_name(format!("{n}{}", std::env::consts::EXE_SUFFIX));
    let (mut lab, a) = Lab::launch(&sibling("switch"), &sibling("provider"), &sibling("harbor"));
    let (b, _) = lab.start_harbor();
    a.register().await.unwrap();
    b.register().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let token = uuid::Uuid::new_v4().to_string();
    let url = format!("http://{host}/#{token}");
    let app = Router::new()
        .route(
            "/",
            get(|| async {
                Html(concat!(
                    include_str!("lab/index.html"),
                    include_str!("lab/archive.html"),
                    "</html>"
                ))
            }),
        )
        .route("/api", post(api))
        .route("/archive", post(archive_api))
        .layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response
                    .headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
                response
                    .headers_mut()
                    .insert("x-frame-options", "DENY".parse().unwrap());
                response
            },
        ))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(Arc::new(Session {
            a,
            archive_gate: Arc::new(tokio::sync::Semaphore::new(1)),
            lab: tokio::sync::Mutex::new(lab),
            token,
            host,
            histories: Default::default(),
            grants: tokio::sync::Mutex::new([false; 2]),
        }));
    println!("{url}");
    println!("Open the full local link above. Use synthetic text only. Press ENTER here to stop and delete the lab.");
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg(&url).spawn();
    let (stop, wait) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_line(&mut String::new());
        let _ = stop.send(());
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = wait.await;
        })
        .await
        .unwrap();
}
