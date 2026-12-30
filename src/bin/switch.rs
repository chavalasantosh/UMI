use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    Json, Router,
};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde_json::Value;
use std::{
    fs::OpenOptions,
    io::Write,
    sync::{Arc, Mutex},
};
use umi::{
    membership::{public, Request},
    Error, Network,
};
enum Store {
    Local(Network),
    Shared(Box<umi::pg::Pg>),
}
impl Store {
    fn handle(&mut self, req: Request<'_>, sig: &str) -> Result<Value, Error> {
        match self {
            Self::Local(db) => db.handle(req, sig),
            Self::Shared(db) => db.handle(req, sig),
        }
    }
    fn approve(&mut self, name: &str, key: &str) -> Result<(), Error> {
        match self {
            Self::Local(db) => db.approve(name, key),
            Self::Shared(db) => db.approve(name, key),
        }
    }
    fn retire(&mut self, name: &str, pending: bool) -> Result<(), Error> {
        match self {
            Self::Local(db) => db.retire(name, pending),
            Self::Shared(db) => db.retire(name, pending),
        }
    }
    fn audit(&mut self) -> Result<Value, Error> {
        match self {
            Self::Local(db) => db.audit(),
            Self::Shared(db) => db.audit(),
        }
    }
}
/// The semaphore bounds database work before it enters Tokio's blocking pool.
/// A checkout owns its permit until the connection is returned, including on unwind.
struct Pool {
    available: Mutex<Vec<Store>>,
    slots: Arc<tokio::sync::Semaphore>,
}
struct Checkout {
    pool: Arc<Pool>,
    store: Option<Store>,
    _slot: tokio::sync::OwnedSemaphorePermit,
}
impl Drop for Checkout {
    fn drop(&mut self) {
        if let Some(db) = self.store.take() {
            self.pool
                .available
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(db);
        }
    }
}
impl Pool {
    fn build(first: Store) -> Result<Arc<Self>, String> {
        let mut stores = Vec::new();
        if let Store::Shared(db) = &first {
            let size = std::env::var("UMI_PG_POOL_SIZE")
                .unwrap_or_else(|_| "4".into())
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=32).contains(n))
                .ok_or("UMI_PG_POOL_SIZE must be between 1 and 32")?;
            for _ in 1..size {
                stores.push(Store::Shared(Box::new(
                    db.additional_connection()
                        .map_err(|_| "PostgreSQL pool initialization failed")?,
                )));
            }
        }
        stores.push(first);
        Ok(Arc::new(Self {
            slots: Arc::new(tokio::sync::Semaphore::new(stores.len())),
            available: Mutex::new(stores),
        }))
    }
    async fn checkout(self: &Arc<Self>) -> Result<Checkout, StatusCode> {
        let permit = tokio::time::timeout(
            std::time::Duration::from_millis(750),
            self.slots.clone().acquire_owned(),
        )
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let store = self
            .available
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .pop()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Checkout {
            pool: self.clone(),
            store: Some(store),
            _slot: permit,
        })
    }
}
struct Service {
    pool: Arc<Pool>,
    name: String,
    wake: Arc<Waiters>,
}
/// One coalescing signal per account, with no payload or message history.
#[derive(Default)]
struct Waiters(Mutex<std::collections::HashMap<String, tokio::sync::watch::Sender<()>>>);
struct Waiting {
    owner: String,
    registry: Arc<Waiters>,
    rx: Option<tokio::sync::watch::Receiver<()>>,
}
impl Waiters {
    fn subscribe(self: &Arc<Self>, owner: String) -> Waiting {
        let owner = umi::pg::wake_id(&owner);
        let mut by_user = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let tx = by_user
            .entry(owner.clone())
            .or_insert_with(|| tokio::sync::watch::channel(()).0);
        Waiting {
            owner,
            registry: self.clone(),
            rx: Some(tx.subscribe()),
        }
    }
    fn signal(&self, owner: &str) {
        self.signal_key(&umi::pg::wake_id(owner))
    }
    fn signal_key(&self, owner: &str) {
        if let Some(tx) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(owner) {
            tx.send_replace(());
        }
    }
}
impl Drop for Waiting {
    fn drop(&mut self) {
        let mut entries = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.rx.take());
        if entries
            .get(&self.owner)
            .is_some_and(|tx| tx.receiver_count() == 0)
        {
            entries.remove(&self.owner);
        }
    }
}
async fn receive(
    State(s): State<Arc<Service>>,
    h: HeaderMap,
    m: Method,
    u: Uri,
    b: Bytes,
) -> Result<Json<Value>, StatusCode> {
    if u.query().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let wait = m == Method::GET && u.path().starts_with("/v1/wait/");
    let mut lease = s.pool.checkout().await?;
    let (result, mut waiting) = tokio::task::spawn_blocking(move || {
        let field = |key: &str| {
            h.get(key)
                .and_then(|v| v.to_str().ok())
                .ok_or(StatusCode::UNAUTHORIZED)
        };
        let req = Request {
            account: field("x-umi-account")?,
            method: m.as_str(),
            path: u.path(),
            timestamp: field("x-umi-time")?
                .parse()
                .map_err(|_| StatusCode::BAD_REQUEST)?,
            nonce: field("x-umi-nonce")?,
            audience: &s.name,
            body: &b,
        };
        let db = lease
            .store
            .as_mut()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        // Subscribe before the read to cover commits from other switch processes.
        let subscription = wait.then(|| s.wake.subscribe(req.account.to_owned()));
        let result = db.handle(req, field("x-umi-signature")?);
        if result.is_ok() && matches!(u.path(), "/v1/send" | "/v1/dispatch") {
            if let Ok(value) = serde_json::from_slice::<Value>(&b) {
                let event = if u.path() == "/v1/send" {
                    &value
                } else {
                    &value["event"]
                };
                if let Some(to) = event["to"].as_str() {
                    s.wake.signal(to);
                }
            }
        }
        let result = result.map(Json).map_err(|e| match e {
            Error::Denied => StatusCode::FORBIDDEN,
            Error::Invalid => StatusCode::BAD_REQUEST,
            Error::Conflict => StatusCode::CONFLICT,
            Error::Storage => StatusCode::INTERNAL_SERVER_ERROR,
        })?;
        let waiter = subscription.filter(|_| result.0.as_array().is_some_and(Vec::is_empty));
        Ok::<_, StatusCode>((result, waiter))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    if let Some(rx) = waiting.as_mut().and_then(|w| w.rx.as_mut()) {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), rx.changed()).await;
    }
    Ok(result)
}
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str).ok_or("Missing argument");
    let op = arg(0)?;
    if op == "keygen" || op == "public" {
        let file = arg(1)?;
        if op == "keygen" {
            let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| "Key generation failed")?;
            let mut options = OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .create_new(true)
                .write(true)
                .open(file)
                .and_then(|mut f| f.write_all(bytes.as_ref()))
                .map_err(|_| "Cannot create new key file")?;
        }
        let key = Ed25519KeyPair::from_pkcs8(&std::fs::read(file).map_err(|_| "Key unavailable")?)
            .map_err(|_| "Invalid key")?;
        println!("{}", public(&key));
        return Ok(());
    }
    let name = std::env::var("UMI_AUDIENCE").map_err(|_| "Set UMI_AUDIENCE")?;
    let mut db = match std::env::var("UMI_STORAGE").as_deref() {
        Ok("postgres") => Store::Shared(Box::new(
            umi::pg::Pg::open(&name)
                .map_err(|e| format!("PostgreSQL initialization failed ({e:?})"))?,
        )),
        Ok("sqlite") | Err(std::env::VarError::NotPresent) => Store::Local(
            Network::signed("signed.sqlite", &name).map_err(|_| "Database or audience mismatch")?,
        ),
        _ => return Err("Choose postgres or sqlite for UMI_STORAGE".into()),
    };
    let wake = Arc::new(Waiters::default());
    if let ("serve", Store::Shared(pg)) = (op, &db) {
        let signals = wake.clone();
        pg.listen(move |k| signals.signal_key(k))
            .map_err(|_| "Listener startup failed")?;
    }
    match op {
        "approve" => db
            .approve(arg(1)?, arg(2)?)
            .map_err(|e| format!("Approval failed: {e:?}")),
        "revoke" | "cancel" => db
            .retire(arg(1)?, op == "cancel")
            .map_err(|e| format!("Registry update failed: {e:?}")),
        "audit" => {
            println!("{}", db.audit().map_err(|_| "Audit unavailable")?);
            Ok(())
        }
        "serve" => {
            let pool = Pool::build(db)?;
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|_| "Runtime unavailable")?
                .block_on(async move {
                    let app = Router::new()
                        .fallback(receive)
                        .layer(DefaultBodyLimit::max(32768))
                        .with_state(Arc::new(Service { pool, name, wake }));
                    let port = std::env::var("UMI_NETWORK_PORT")
                        .unwrap_or_else(|_| "8790".into())
                        .parse::<u16>()
                        .map_err(|_| "Invalid port")?;
                    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                        .await
                        .map_err(|_| "Cannot bind")?;
                    let addr = listener.local_addr().map_err(|_| "Cannot read bound address")?;
                    println!("{addr}");
                    axum::serve(listener, app)
                        .await
                        .map_err(|_| "Server stopped".into())
                })
        }
        _ => Err("Expected keygen, public, approve, cancel, revoke, audit or serve".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_scoped_wakeups_and_cleanup() {
        let w = Arc::new(Waiters::default());
        let a = w.subscribe("alice".into());
        let a2 = w.subscribe("alice".into());
        let b = w.subscribe("bob".into());
        w.signal("alice");
        assert!(a.rx.as_ref().unwrap().has_changed().unwrap());
        assert!(a2.rx.as_ref().unwrap().has_changed().unwrap());
        assert!(!b.rx.as_ref().unwrap().has_changed().unwrap());
        drop(a);
        assert_eq!(w.0.lock().unwrap().len(), 2);
        drop((a2, b));
        assert!(w.0.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    #[tokio::test]
    async fn bounded_checkout_recovers_after_timeout() {
        let pool = Pool::build(Store::Local(Network::open(":memory:").unwrap())).unwrap();
        let lease = pool.checkout().await.unwrap();
        assert!(matches!(
            pool.checkout().await,
            Err(StatusCode::SERVICE_UNAVAILABLE)
        ));
        drop(lease);
        let new = pool.checkout().await.unwrap();
        assert!(new.store.is_some());
    }
}
