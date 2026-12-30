use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
struct Node {
    proc: Child,
    base: String,
    login: String,
}
impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}
struct Lab {
    dir: PathBuf,
    a: u16,
    b: u16,
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
impl Lab {
    fn new() -> Self {
        let a = TcpListener::bind("127.0.0.1:0").unwrap();
        let b = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Self {
            dir,
            a: a.local_addr().unwrap().port(),
            b: b.local_addr().unwrap().port(),
        }
    }
    fn start(&self, name: &str) -> Node {
        let mut proc = Command::new(env!("CARGO_BIN_EXE_umi"))
            .arg(name)
            .env_remove("UMI_TELEGRAM_TOKEN")
            .current_dir(&self.dir)
            .env("ORBIT_PORT", self.a.to_string())
            .env("HARBOR_PORT", self.b.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(proc.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let (base, login) = line
            .split_whitespace()
            .last()
            .unwrap()
            .split_once('#')
            .unwrap();
        Node {
            proc,
            base: base.into(),
            login: login.into(),
        }
    }
}
impl Node {
    async fn call(&self, path: &str, body: Value, status: u16) -> Value {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap();
        let url = format!("{}{path}", self.base);
        let r = if body.is_null() {
            http.get(url)
        } else {
            http.post(url).json(&body)
        }
        .bearer_auth(&self.login)
        .send()
        .await
        .unwrap();
        assert_eq!(r.status().as_u16(), status, "{path}");
        if status == 200 {
            r.json().await.unwrap()
        } else {
            Value::Null
        }
    }
    async fn page(&self) -> Value {
        self.call("v1/messages", Value::Null, 200).await
    }
    async fn wait(&self, index: usize, state: &str) {
        for _ in 0..100 {
            if self.page().await["messages"][index]["state"] == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(75)).await
        }
        panic!("Expected {state}, got {}", self.page().await)
    }
    async fn link(&self, other: &Node) -> Value {
        let invitation = self.call("v1/invite", json!({}), 200).await;
        other.call("v1/join", invitation.clone(), 200).await;
        invitation
    }
}
fn msg(id: &str) -> Value {
    json!({"id":id,"to":"sanju@harbor","text":"Hi 🌍"})
}
#[tokio::test]
async fn consent_and_identity() {
    let l = Lab::new();
    let a = l.start("orbit");
    let mut b = l.start("harbor");
    a.call("v1/messages", msg("1"), 403).await;
    let invite = a.link(&b).await;
    b.call("federation/messages", msg("1"), 401).await;
    a.call(
        "v1/messages",
        json!({"id":"1","to":"sanju@harbor","text":"hi","sender":"fake"}),
        422,
    )
    .await;
    a.call(
        "v1/messages",
        json!({"id":"1","to":"other","text":"hi"}),
        403,
    )
    .await;
    b.call("v1/revoke", json!({}), 200).await;
    b.call("v1/join", invite, 403).await;
    b.login = a.login.clone();
    b.call("v1/messages", Value::Null, 401).await;
}
#[tokio::test]
async fn durable_and_idempotent() {
    let l = Lab::new();
    let a = l.start("orbit");
    let b = l.start("harbor");
    a.link(&b).await;
    drop(b);
    a.call("v1/messages", msg("1"), 200).await;
    a.call("v1/messages", msg("2"), 200).await;
    assert_eq!(a.page().await["queued"], 2);
    drop(a);
    let a = l.start("orbit");
    let b = l.start("harbor");
    a.wait(1, "accepted").await;
    assert_eq!(
        a.call("v1/messages", msg("1"), 200).await["duplicate"],
        true
    );
    let mut changed = msg("1");
    changed["text"] = json!("new");
    a.call("v1/messages", changed, 409).await;
    let key: String = rusqlite::Connection::open(l.dir.join("harbor.sqlite"))
        .unwrap()
        .query_row("SELECT incoming FROM route", [], |r| r.get(0))
        .unwrap();
    let replay = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{}federation/messages", b.base))
        .bearer_auth(key)
        .json(&msg("1"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(replay["duplicate"], true);
    assert_eq!(b.page().await["messages"].as_array().unwrap().len(), 2);
    b.call(
        "v1/messages",
        json!({"id":"1","to":"santosh@orbit","text":"Reply"}),
        200,
    )
    .await;
    a.wait(2, "received").await;
    assert_eq!(a.page().await["messages"][2]["text"], "Reply");
}
#[tokio::test]
async fn revocation() {
    let l = Lab::new();
    let a = l.start("orbit");
    let b = l.start("harbor");
    a.link(&b).await;
    drop(b);
    a.call("v1/messages", msg("pending"), 200).await;
    a.call("v1/revoke", json!({}), 200).await;
    a.wait(0, "cancelled").await;
    let b = l.start("harbor");
    b.call(
        "v1/messages",
        json!({"id":"back","to":"santosh@orbit","text":"blocked"}),
        200,
    )
    .await;
    b.wait(0, "rejected").await;
    assert_eq!(b.page().await["paired"], false);
    a.link(&b).await;
    a.call("v1/messages", msg("fresh"), 200).await;
    a.wait(1, "accepted").await;
    assert_eq!(b.page().await["messages"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn expired_invites_and_retired_keys_fail() {
    let l = Lab::new();
    let a = l.start("orbit");
    let b = l.start("harbor");
    let invite = a.call("v1/invite", json!({}), 200).await;
    let db = rusqlite::Connection::open(l.dir.join("orbit.sqlite")).unwrap();
    db.execute("UPDATE route SET expires=unixepoch()-1", [])
        .unwrap();
    b.call("v1/join", invite, 403).await;
    a.link(&b).await;
    let old: String = db
        .query_row("SELECT incoming FROM route", [], |r| r.get(0))
        .unwrap();
    for node in [&a, &b] {
        node.call("v1/revoke", json!({}), 200).await;
    }
    a.link(&b).await;
    let r = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{}federation/messages", a.base))
        .bearer_auth(old)
        .json(&json!({"to":"santosh@orbit","text":"stale","id":"old"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
    assert_eq!(a.page().await["messages"], json!([]));
}
