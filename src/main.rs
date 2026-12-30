mod telegram;
use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode as Status},
    response::Html,
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

type App = Arc<Provider>;
type Api = Result<Json<Value>, Status>;
struct Provider {
    telegram_enabled: bool,
    me: &'static str,
    peer: &'static str,
    login: String,
    base: String,
    http: reqwest::Client,
    db: Mutex<Connection>,
}
fn random() -> String {
    Uuid::new_v4().to_string()
}
fn err(_: rusqlite::Error) -> Status {
    Status::INTERNAL_SERVER_ERROR
}
fn auth(h: &HeaderMap, key: &str) -> Result<(), Status> {
    if key.is_empty()
        || h.get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            != Some(key)
    {
        return Err(Status::UNAUTHORIZED);
    }
    Ok(())
}
impl Provider {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, Status> {
        self.db.lock().map_err(|_| Status::INTERNAL_SERVER_ERROR)
    }
}
fn route(db: &Connection) -> Result<(String, String), Status> {
    db.query_row(
        "SELECT incoming,outgoing FROM route WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map_err(err)
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    code: String,
    return_key: String,
    from: String,
    to: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    code: String,
}

async fn invite(State(p): State<App>, h: HeaderMap) -> Api {
    auth(&h, &p.login)?;
    let db = p.lock()?;
    let code = random();
    let n = db
        .execute(
            "UPDATE route SET code=?,expires=unixepoch()+300 WHERE outgoing=''",
            [&code],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(Status::CONFLICT);
    }
    Ok(Json(json!({"code":code})))
}
async fn accept(State(p): State<App>, Json(m): Json<Pair>) -> Api {
    if m.from != p.peer
        || m.to != p.me
        || m.code.is_empty()
        || Uuid::parse_str(&m.return_key).is_err()
    {
        return Err(Status::FORBIDDEN);
    }
    let db = p.lock()?;
    let key = random();
    let n=db.execute("UPDATE route SET incoming=?,outgoing=?,code='',expires=0 WHERE code=? AND expires>unixepoch() AND outgoing=''",params![key,m.return_key,m.code]).map_err(err)?;
    if n != 1 {
        return Err(Status::FORBIDDEN);
    }
    Ok(Json(json!({"key":key})))
}
async fn join(State(p): State<App>, h: HeaderMap, Json(m): Json<Join>) -> Api {
    auth(&h, &p.login)?;
    if Uuid::parse_str(&m.code).is_err() {
        return Err(Status::BAD_REQUEST);
    }
    let epoch: i64 = p
        .lock()?
        .query_row(
            "SELECT epoch FROM route WHERE outgoing='' AND (code='' OR expires<=unixepoch())",
            [],
            |r| r.get(0),
        )
        .map_err(|_| Status::CONFLICT)?;
    let incoming = random();
    let res = p
        .http
        .post(format!("{}/federation/accept", p.base))
        .json(&Pair {
            from: p.me.into(),
            to: p.peer.into(),
            code: m.code,
            return_key: incoming.clone(),
        })
        .send()
        .await
        .map_err(|_| Status::BAD_GATEWAY)?;
    if !res.status().is_success() {
        return Err(Status::FORBIDDEN);
    }
    let value = res.json::<Value>().await.map_err(|_| Status::BAD_GATEWAY)?;
    let key = value["key"]
        .as_str()
        .filter(|k| Uuid::parse_str(k).is_ok())
        .ok_or(Status::BAD_GATEWAY)?;
    let db = p.lock()?;
    let n=db.execute("UPDATE route SET incoming=?,outgoing=?,code='',expires=0 WHERE outgoing='' AND epoch=? AND (code='' OR expires<=unixepoch())",params![incoming,key,epoch]).map_err(err)?;
    if n == 0 {
        return Err(Status::CONFLICT);
    }
    Ok(Json(json!({"paired":true})))
}
async fn revoke(State(p): State<App>, h: HeaderMap) -> Api {
    auth(&h, &p.login)?;
    let mut db = p.lock()?;
    let tx = db.transaction().map_err(err)?;
    tx.execute(
        "UPDATE route SET incoming='',outgoing='',code='',expires=0,epoch=epoch+1",
        [],
    )
    .map_err(err)?;
    tx.execute(
        "UPDATE messages SET state='cancelled' WHERE state='queued'",
        [],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(Json(json!({"paired":false})))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    id: String,
    to: String,
    text: String,
}
fn store(p: &Provider, h: HeaderMap, m: Message, inbound: bool) -> Api {
    let db = p.lock()?;
    let (incoming, outgoing) = route(&db)?;
    auth(&h, if inbound { &incoming } else { &p.login })?;
    if outgoing.is_empty() || m.to != if inbound { p.me } else { p.peer } {
        return Err(Status::FORBIDDEN);
    }
    if (!inbound && m.id.to_ascii_lowercase().starts_with("tg-"))
        || m.id.is_empty()
        || m.id.len() > 80
        || !m.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || m.text.trim().is_empty()
        || m.text.len() > 4096
    {
        return Err(Status::BAD_REQUEST);
    }
    let sender = if inbound { p.peer } else { p.me };
    let state = if inbound { "received" } else { "queued" };
    let n=db.execute("INSERT INTO messages(sender,id,body,state) VALUES(?,?,?,?) ON CONFLICT(sender,id) DO NOTHING",params![sender,m.id,m.text,state]).map_err(err)?;
    let (seq, body, status): (i64, String, String) = db
        .query_row(
            "SELECT seq,body,state FROM messages WHERE sender=? AND id=?",
            params![sender, m.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?;
    if body != m.text {
        return Err(Status::CONFLICT);
    }
    Ok(Json(
        json!({"seq":seq,"id":m.id,"duplicate":n==0,"state":status}),
    ))
}
async fn submit(State(p): State<App>, h: HeaderMap, Json(m): Json<Message>) -> Api {
    store(&p, h, m, false)
}
async fn receive(State(p): State<App>, h: HeaderMap, Json(m): Json<Message>) -> Api {
    store(&p, h, m, true)
}

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    after: i64,
}
async fn history(State(p): State<App>, h: HeaderMap, Query(q): Query<Cursor>) -> Api {
    auth(&h, &p.login)?;
    if q.after < 0 {
        return Err(Status::BAD_REQUEST);
    }
    let db = p.lock()?;
    let linked: bool = db
        .query_row("SELECT chat IS NOT NULL FROM telegram", [], |r| r.get(0))
        .map_err(err)?;
    let paired = !route(&db)?.1.is_empty();
    let mut stmt = db
        .prepare(
            "SELECT seq,sender,body,state,created FROM messages WHERE seq>? ORDER BY seq LIMIT 100",
        )
        .map_err(err)?;
    let messages=stmt.query_map([q.after],|r|Ok(json!({"seq":r.get::<_,i64>(0)?,"sender":r.get::<_,String>(1)?,"text":r.get::<_,String>(2)?,"state":r.get::<_,String>(3)?,"created":r.get::<_,i64>(4)?}))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    let queued: i64 = db
        .query_row(
            "SELECT count(*) FROM messages WHERE state='queued'",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok(Json(
        json!({"me":p.me,"peer":p.peer,"paired":paired,"telegram_linked":linked,"telegram_enabled":p.telegram_enabled,"messages":messages,"queued":queued}),
    ))
}

// One worker per provider. Never hold the database lock across a network request.
async fn deliver(p: &Provider) -> Result<u64, Status> {
    let (seq, id, text, attempt, key) = {
        let db = p.lock()?;
        let row=db.query_row("SELECT seq,id,body,attempt,next_try<=unixepoch() FROM messages WHERE state='queued' ORDER BY seq LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,u32>(3)?,r.get::<_,bool>(4)?))).optional().map_err(err)?;
        let Some((seq, id, text, attempt, true)) = row else {
            return Ok(250);
        };
        (seq, id, text, attempt, route(&db)?.1)
    };
    let m = Message {
        id,
        to: p.peer.into(),
        text,
    };
    let response = p
        .http
        .post(format!("{}/federation/messages", p.base))
        .bearer_auth(&key)
        .json(&m)
        .send()
        .await;
    let state = match response {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) if v["id"] == m.id && v["state"] == "received" => "accepted",
            _ => "queued",
        },
        Ok(r) if matches!(r.status().as_u16(), 400 | 401 | 403 | 409 | 422) => "rejected",
        _ => "queued",
    };
    let mut db = p.lock()?;
    let tx = db.transaction().map_err(err)?;
    if route(&tx)?.1 != key {
        return Ok(250);
    }
    tx.execute("UPDATE messages SET state=?,attempt=attempt+1,next_try=unixepoch()+? WHERE seq=? AND state='queued'",params![state,1_i64<<attempt.min(5),seq]).map_err(err)?;
    if state == "rejected" {
        tx.execute("UPDATE route SET incoming='',outgoing='',epoch=epoch+1", [])
            .map_err(err)?;
        tx.execute(
            "UPDATE messages SET state='cancelled' WHERE state='queued'",
            [],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(10)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let role = std::env::args().nth(1).unwrap_or_default();
    let port = |name: &str, default: &str| {
        std::env::var(name)
            .unwrap_or_else(|_| default.into())
            .parse::<u16>()
    };
    let a = port("ORBIT_PORT", "8787")?;
    let b = port("HARBOR_PORT", "8788")?;
    if a == b || a == 0 || b == 0 {
        return Err("Choose two different nonzero ports".into());
    }
    let (me, peer, local, remote) = match role.as_str() {
        "orbit" => ("santosh@orbit", "sanju@harbor", a, b),
        "harbor" => ("sanju@harbor", "santosh@orbit", b, a),
        _ => {
            return Err(
                "Usage: cargo run --locked -- orbit   OR   cargo run --locked -- harbor".into(),
            )
        }
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", local)).await?;
    let db = Connection::open(format!("{role}.sqlite"))?;
    db.execute_batch(include_str!("schema.sql"))?;
    let token = std::env::var("UMI_TELEGRAM_TOKEN")
        .ok()
        .filter(|_| role == "harbor");
    if token.is_none() {
        db.execute(
            "UPDATE telegram SET chat=NULL,code=NULL WHERE chat IS NOT NULL OR code IS NOT NULL",
            [],
        )?;
    }
    let p = Arc::new(Provider {
        telegram_enabled: token.is_some(),
        me,
        peer,
        base: format!("http://127.0.0.1:{remote}"),
        login: random(),
        db: Mutex::new(db),
        http: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()?,
    });
    if let Some(token) = token {
        telegram::start(p.clone(), token).await?;
    }
    println!("{me}  http://127.0.0.1:{local}/#{}", p.login);
    let worker = p.clone();
    tokio::spawn(async move {
        loop {
            let wait = deliver(&worker).await.unwrap_or_else(|_| {
                eprintln!("Outbox database unavailable");
                1000
            });
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    });
    let mut app = Router::new();
    if p.telegram_enabled {
        app = app
            .route("/v1/telegram/link", post(telegram::link))
            .route("/v1/telegram/unlink", post(telegram::unlink));
    }
    let app = app
        .route("/", get(|| async { Html(include_str!("client.html")) }))
        .route("/v1/messages", get(history).post(submit))
        .route("/v1/invite", post(invite))
        .route("/v1/join", post(join))
        .route("/v1/revoke", post(revoke))
        .route("/federation/accept", post(accept))
        .route("/federation/messages", post(receive))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(p);
    axum::serve(listener, app).await?;
    Ok(())
}
