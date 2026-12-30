//! Single-machine, multi-account UMI messenger. Separate persistent data from lab fixtures.
#[path = "messenger/actions.rs"]
mod actions;
#[path = "messenger/network.rs"]
mod network;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
    Json, Router,
};
use ring::pbkdf2;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use umi::sdk::{Failure, Gateway};
type Result<T> = std::result::Result<T, Problem>;
#[derive(Debug)]
struct Problem(StatusCode);
const BAD: Problem = Problem(StatusCode::BAD_REQUEST);
const INTERNAL: Problem = Problem(StatusCode::INTERNAL_SERVER_ERROR);
const DENIED: Problem = Problem(StatusCode::FORBIDDEN);
const LOGIN: Problem = Problem(StatusCode::UNAUTHORIZED);
const CONFLICT: Problem = Problem(StatusCode::CONFLICT);
impl From<rusqlite::Error> for Problem {
    fn from(_: rusqlite::Error) -> Self {
        INTERNAL
    }
}
impl From<Failure> for Problem {
    fn from(e: Failure) -> Self {
        match e {
            Failure::Rejected(n) => {
                Problem(StatusCode::from_u16(n).unwrap_or(StatusCode::BAD_GATEWAY))
            }
            _ => Problem(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> axum::response::Response {
        self.0.into_response()
    }
}
fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}
struct App {
    host: String,
    launch: String,
    core: Mutex<Core>,
    auth: Arc<tokio::sync::Semaphore>,
}
struct Core {
    db: Connection,
    net: network::Network,
    sessions: HashMap<String, (String, Instant)>,
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or(BAD)
}
fn label(v: &Value) -> Result<&str> {
    let s = field(v, "name")?.trim();
    if !(1..=40).contains(&s.chars().count()) || s.chars().any(char::is_control) {
        return Err(BAD);
    }
    Ok(s)
}
async fn authenticate(app: &App, v: &Value, create: bool) -> Result<Value> {
    let addr = field(v, "address")?.trim().to_ascii_lowercase();
    let (local, domain) = addr.split_once('@').ok_or(BAD)?;
    if !umi::address(&addr)
        || network::node()?.is_some_and(|d| d != domain)
        || !network::DOMAINS.contains(&domain)
        || !(2..=28).contains(&local.len())
    {
        return Err(BAD);
    }
    let password = field(v, "password")?.to_owned();
    if password.trim().chars().count() < 12 || password.len() > 1024 {
        return Err(BAD);
    }
    let permit = app
        .auth
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem(StatusCode::TOO_MANY_REQUESTS))?;
    let found = app
        .core
        .lock()
        .await
        .db
        .query_row(
            "SELECT salt,verifier FROM people WHERE address=?",
            [&addr],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .optional()?;
    if create && found.is_some() {
        return Err(CONFLICT);
    }
    let salt = found
        .as_ref()
        .map(|f| f.0.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().as_bytes().to_vec());
    let (salt, hash) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let rounds = std::num::NonZeroU32::new(600000).unwrap();
        let mut out = vec![0u8; 32];
        if create {
            pbkdf2::derive(
                pbkdf2::PBKDF2_HMAC_SHA256,
                rounds,
                &salt,
                password.as_bytes(),
                &mut out,
            )
        } else {
            let valid = pbkdf2::verify(
                pbkdf2::PBKDF2_HMAC_SHA256,
                rounds,
                &salt,
                password.as_bytes(),
                found.as_ref().map(|v| v.1.as_slice()).unwrap_or(&out),
            )
            .is_ok();
            if !valid || found.is_none() {
                return Err(LOGIN);
            }
        }
        Ok((salt, out))
    })
    .await
    .map_err(|_| INTERNAL)??;
    let mut guard = app.core.lock().await;
    let core = &mut *guard;
    if create {
        if core.db.query_row(
            "SELECT count(*) FROM people WHERE domain=?",
            [domain],
            |r| r.get::<_, i64>(0),
        )? >= 64
        {
            return Err(Problem(StatusCode::TOO_MANY_REQUESTS));
        }
        let tx = core.db.transaction()?;
        if tx.execute("INSERT OR IGNORE INTO people(address,domain,label,listed,salt,verifier) VALUES(?,?,?,?,?,?)",params![addr,domain,label(v)?,v["listed"]==true,salt,hash])?==0{return Err(CONFLICT)}
        core.net.reload(&tx, domain)?;
        tx.commit()?;
    }
    core.net.client(&addr)?.register().await?;
    let session = uuid();
    core.sessions
        .insert(session.clone(), (addr.clone(), Instant::now()));
    Ok(json!({"session":session,"me":addr}))
}
async fn api(
    State(app): State<Arc<App>>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>> {
    if h.get("host").is_none_or(|x| x != app.host.as_str())
        || h.get("x-umi-launch")
            .is_none_or(|x| x != app.launch.as_str())
    {
        return Err(DENIED);
    }
    let op = field(&v, "op")?;
    if matches!(op, "signup" | "login") {
        return authenticate(&app, &v, op == "signup").await.map(Json);
    }
    let key = h
        .get("x-umi-session")
        .and_then(|s| s.to_str().ok())
        .ok_or(LOGIN)?;
    let mut core = app.core.lock().await;
    core.sessions
        .retain(|_, (_, t)| t.elapsed() < Duration::from_secs(8 * 3600));
    let me = core.sessions.get(key).ok_or(LOGIN)?.0.clone();
    if op == "logout" {
        core.sessions.remove(key);
        return Ok(Json(json!({})));
    }
    if op == "logout_all" {
        core.sessions.retain(|_, (a, _)| a != &me);
        return Ok(Json(json!({})));
    }
    core.act(&me, op, &v).await.map(Json)
}
#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    let root = network::folder()?;
    if std::env::args().nth(1).as_deref() == Some("enroll") {
        let domain = network::node()?.ok_or(BAD)?;
        println!("{}", network::enroll(&root, &domain)?);
        return Ok(());
    }
    let db = Connection::open(root.join("messenger.sqlite"))?;
    db.execute_batch(include_str!("messenger/schema.sql"))?;
    let net = network::Network::start(root, &db)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| INTERNAL)?;
    let host = listener.local_addr().map_err(|_| INTERNAL)?.to_string();
    let launch = uuid();
    let url = format!("http://{host}/#{launch}");
    let page = include_str!("messenger/index.html")
        .replace("__PORTABLE__", include_str!("messenger/portable.html"))
        .replace("__UMI_DOMAIN__", net.domain.as_deref().unwrap_or(""));
    let app=Router::new().route("/",get(move ||async move {Html(page)})).route("/api",post(api))
 .layer(DefaultBodyLimit::max(32768))
 .layer(axum::middleware::map_response(|mut response:axum::response::Response|async move{
 let h=response.headers_mut();
 h.insert("cache-control","no-store".parse().unwrap());
 h.insert("content-security-policy","default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".parse().unwrap());
 h.insert("referrer-policy","no-referrer".parse().unwrap());response
 }))
 .with_state(Arc::new(App{launch,host,auth:Arc::new(tokio::sync::Semaphore::new(2)),core:Mutex::new(Core{db,net,sessions:HashMap::new()})}));
    println!("{url}");
    println!("UMI Messenger | Open the private URL in separate tabs. Synthetic messages only. Press Enter to shut down.");
    #[cfg(windows)]
    if std::env::var_os("UMI_NO_BROWSER").is_none() {
        let _ = std::process::Command::new("explorer.exe").arg(&url).spawn();
    }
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
        .map_err(|_| INTERNAL)
}
