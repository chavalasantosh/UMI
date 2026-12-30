//! Shared relational backend for the signed switch. Blocking calls run outside async tasks.
use super::*;
use crate::membership::{now, Request};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use postgres::{Client, Config, NoTls, Transaction};
use ring::signature;
use serde_json::{json, Value};
use uuid::Uuid;
impl From<postgres::Error> for Error {
    fn from(e: postgres::Error) -> Self {
        eprintln!(
            "PostgreSQL operation failed ({})",
            e.code()
                .map(|v| v.code())
                .unwrap_or("connection or encoding")
        );
        Self::Storage
    }
}
pub struct Pg {
    cfg: Config,
    client: Client,
    audience: String,
}
fn log(tx: &mut Transaction, name: &str, action: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO umi.audit(provider,action) VALUES($1,$2)",
        &[&name, &action],
    )?;
    Ok(())
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
pub fn wake_id(address: &str) -> String {
    B64.encode(ring::digest::digest(
        &ring::digest::SHA256,
        address.as_bytes(),
    ))
}
impl Pg {
    /// Wakeups never carry messages. The gateway still needs a signed inbox read.
    pub fn listen(&self, signal: impl Fn(&str) + Send + 'static) -> Result<()> {
        use postgres::fallible_iterator::FallibleIterator;
        let cfg = self.cfg.clone();
        let connect = move || -> std::result::Result<Client, postgres::Error> {
            let mut client = cfg.connect(NoTls)?;
            client.batch_execute("LISTEN umi_pending")?;
            Ok(client)
        };
        let mut client = connect()?;
        std::thread::Builder::new()
            .name("umi-pg-notify".into())
            .spawn(move || loop {
                {
                    let mut notifications = client.notifications();
                    let mut stream = notifications.blocking_iter();
                    while let Ok(Some(note)) = stream.next() {
                        signal(note.payload());
                    }
                }
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    if let Ok(next) = connect() {
                        client = next;
                        break;
                    }
                }
            })
            .map_err(|_| Error::Storage)?;
        Ok(())
    }

    pub fn open(audience: &str) -> Result<Self> {
        if !provider_id(audience) {
            return Err(Error::Invalid);
        }
        let var = |name| std::env::var(name).map_err(|_| Error::Invalid);
        let mut cfg = Config::new();
        cfg.host("127.0.0.1")
            .port(var("UMI_PG_PORT")?.parse().map_err(|_| Error::Invalid)?)
            .user(&var("UMI_PG_USER")?)
            .dbname(&var("UMI_PG_DB")?)
            .connect_timeout(std::time::Duration::from_secs(3))
            .options("-c statement_timeout=4000 -c lock_timeout=3000 -c search_path=pg_catalog");
        if let Ok(pass) = var("UMI_PG_PASSWORD") {
            cfg.password(pass);
        }
        let mut client = cfg.connect(NoTls)?;
        let mut tx = client.transaction()?;
        tx.query_one("SELECT pg_advisory_xact_lock(74503724)", &[])?;
        tx.batch_execute(include_str!("../migrations/001_switch.sql"))?;
        tx.execute(
            "INSERT INTO umi.instance(audience,version) VALUES($1,1) ON CONFLICT DO NOTHING",
            &[&audience],
        )?;
        if tx
            .query_opt(
                "SELECT 1 FROM umi.instance WHERE audience=$1 AND version=1",
                &[&audience],
            )?
            .is_none()
        {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(Self {
            cfg,
            client,
            audience: audience.into(),
        })
    }
    /// Reuse the validated configuration without running the schema migration again.
    pub fn additional_connection(&self) -> Result<Self> {
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.cfg.connect(NoTls)?,
            audience: self.audience.clone(),
        })
    }
    fn begin(&mut self, exclusive: bool) -> Result<Transaction<'_>> {
        if self.client.is_closed() {
            self.client = self.cfg.connect(NoTls)?;
        }
        let mut tx = self.client.transaction()?;
        // Lifecycle operations fence ordinary requests across all switch processes.
        // Normal transactions share the fence, then lock participating accounts.
        let query = if exclusive {
            "SELECT 1 FROM umi.instance WHERE audience=$1 AND version=1 FOR UPDATE"
        } else {
            "SELECT 1 FROM umi.instance WHERE audience=$1 AND version=1 FOR SHARE"
        };
        if tx.query_opt(query, &[&self.audience])?.is_none() {
            return Err(Error::Conflict);
        }
        Ok(tx)
    }
    pub fn approve(&mut self, name: &str, encoded: &str) -> Result<()> {
        let pk = B64.decode(encoded).map_err(|_| Error::Invalid)?;
        if pk.len() != 32 || !provider_id(name) {
            return Err(Error::Invalid);
        }
        let mut tx = self.begin(true)?;
        if tx.execute(
            "INSERT INTO umi.keys VALUES($1,$2,'pending') ON CONFLICT DO NOTHING",
            &[&name, &pk],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        log(&mut tx, name, "approve")?;
        tx.commit()?;
        Ok(())
    }
    pub fn retire(&mut self, name: &str, pending: bool) -> Result<()> {
        let mut tx = self.begin(true)?;
        if tx.execute("UPDATE umi.keys SET state='retired' WHERE provider=$1 AND (state='pending' OR (state='active' AND NOT $2))",&[&name,&pending])?==0{return Err(Error::Invalid)}
        if !pending {
            tx.execute(
                "UPDATE umi.accounts SET retired=true WHERE provider=$1",
                &[&name],
            )?;
            tx.execute("DELETE FROM umi.grants g USING umi.accounts a WHERE a.provider=$1 AND a.address IN (g.owner,g.peer)",&[&name])?;
            tx.execute("UPDATE umi.mailbox m SET state='cancelled' FROM umi.accounts a WHERE m.state='pending' AND a.provider=$1 AND a.address IN (m.origin,m.target)",&[&name])?;
        }
        log(&mut tx, name, if pending { "cancel" } else { "revoke" })?;
        tx.commit()?;
        Ok(())
    }
    pub fn audit(&mut self) -> Result<Value> {
        let mut tx = self.begin(true)?;
        let rows=tx.query("SELECT seq,provider,action,floor(extract(epoch from at))::bigint FROM umi.audit ORDER BY seq DESC LIMIT 100",&[])?;
        tx.commit()?;
        Ok(Value::Array(rows.iter().map(|r|json!({"seq":r.get::<_,i64>(0),"provider":r.get::<_,String>(1),"action":r.get::<_,String>(2),"at":r.get::<_,i64>(3)})).collect()))
    }
    pub fn handle(&mut self, r: Request<'_>, encoded: &str) -> Result<Value> {
        let exclusive = matches!(r.path, "/v1/accounts/retire" | "/v1/accounts/register");
        self.handle_with_lock(r, encoded, exclusive)
    }
    fn handle_with_lock(
        &mut self,
        r: Request<'_>,
        encoded: &str,
        exclusive: bool,
    ) -> Result<Value> {
        let (_, name) = r.account.split_once('@').ok_or(Error::Denied)?;
        if !address(r.account)
            || !provider_id(name)
            || r.audience != self.audience
            || Uuid::parse_str(r.nonce).map(|n| n.to_string()).as_deref() != Ok(r.nonce)
        {
            return Err(Error::Denied);
        }
        let sig = B64.decode(encoded).map_err(|_| Error::Denied)?;
        let bytes = r.bytes();
        let mut tx = self.begin(exclusive)?;
        let time = now();
        if time.abs_diff(r.timestamp) > 60 {
            return Err(Error::Denied);
        }
        let keys = tx.query(
            "SELECT pk,state FROM umi.keys WHERE provider=$1 AND state<>'retired'",
            &[&name],
        )?;
        let k = keys
            .iter()
            .find(|k| {
                signature::UnparsedPublicKey::new(&signature::ED25519, k.get::<_, &[u8]>(0))
                    .verify(&bytes, &sig)
                    .is_ok()
            })
            .ok_or(Error::Denied)?;
        // Never upgrade a shared lock in place. Reauthenticate under the exclusive
        // fence so competing activations cannot both accept a retired key.
        if !exclusive && k.get::<_, &str>(1) == "pending" {
            tx.rollback()?;
            return self.handle_with_lock(r, encoded, true);
        }
        tx.execute("DELETE FROM umi.nonces WHERE ctid IN
          (SELECT ctid FROM umi.nonces WHERE expires<$1 ORDER BY expires LIMIT 128 FOR UPDATE SKIP LOCKED)", &[&(time as i64)])?;
        if tx.execute(
            "INSERT INTO umi.nonces VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
            &[&name, &r.nonce, &(r.timestamp as i64 + 60)],
        )? != 1
        {
            return Err(Error::Denied);
        }
        if k.get::<_, &str>(1) == "pending" {
            tx.execute(
                "UPDATE umi.keys SET state='retired' WHERE provider=$1 AND state='active'",
                &[&name],
            )?;
            tx.execute(
                "UPDATE umi.keys SET state='active' WHERE pk=$1",
                &[&k.get::<_, &[u8]>(0)],
            )?;
            log(&mut tx, name, "activate")?;
        }
        let out = dispatch(&mut tx, &r, name);
        if out != Err(Error::Storage) {
            tx.commit()?;
        }
        out
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    peer: String,
    allow: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    peer: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retire {
    account_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Queued {
    event: Event,
    route_version: String,
}
fn parse<T: serde::de::DeserializeOwned>(r: &Request) -> Result<T> {
    serde_json::from_slice(r.body).map_err(|_| Error::Invalid)
}
/// Fixed ordering prevents A→B and B→A from waiting on each other. The target
/// stays locked through commit so a live cursor cannot skip an earlier sequence.
fn lock_pair(tx: &mut Transaction, me: &str, peer: &str) -> Result<()> {
    tx.query(
        "SELECT address FROM umi.accounts WHERE address IN ($1,$2)
              ORDER BY address COLLATE \"C\" FOR UPDATE",
        &[&me, &peer],
    )?;
    Ok(())
}
fn route(tx: &mut Transaction, me: &str, peer: &str) -> Result<String> {
    lock_pair(tx, me, peer)?;
    let row=tx.query_opt("SELECT a.version FROM umi.grants a JOIN umi.grants b ON a.owner=b.peer AND a.peer=b.owner WHERE a.owner=$1 AND a.peer=$2",&[&me,&peer])?.ok_or(Error::Denied)?;
    Ok(row.get(0))
}
fn dispatch(tx: &mut Transaction, r: &Request, name: &str) -> Result<Value> {
    let me = r.account;
    let op = (r.method, r.path);
    if op == ("GET", "/v1/providers") {
        let members: Vec<String> = tx
            .query(
                "SELECT provider FROM umi.keys WHERE state='active' ORDER BY provider",
                &[],
            )?
            .iter()
            .map(|r| r.get(0))
            .collect();
        return Ok(
            json!({"providers":members,"version":1,"features":["text","contacts","consent","ack","status","accounts","outbox","live"],"e2ee":false,"max_utf8_bytes":4096}),
        );
    }
    if op == ("POST", "/v1/accounts/register") {
        if !r.body.is_empty() && parse::<Value>(r)? != json!({}) {
            return Err(Error::Invalid);
        }
        tx.execute(
            "INSERT INTO umi.accounts(address,provider,id) VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
            &[&me, &name, &id()],
        )?;
        let a = tx
            .query_opt(
                "SELECT id FROM umi.accounts WHERE address=$1 AND NOT retired",
                &[&me],
            )?
            .ok_or(Error::Conflict)?;
        return Ok(json!({"address":me,"account_id":a.get::<_,String>(0)}));
    }
    if tx
        .query_opt(
            "SELECT 1 FROM umi.accounts WHERE address=$1 AND NOT retired",
            &[&me],
        )?
        .is_none()
    {
        return Err(Error::Denied);
    }
    match op {
        ("GET", "/v1/contacts") => {
            // Only incoming grants are visible. Never reveal whether an outbound address exists.
            let list=tx.query("SELECT g.owner, EXISTS(SELECT 1 FROM umi.grants b WHERE b.owner=g.peer AND b.peer=g.owner) FROM umi.grants g WHERE g.peer=$1 ORDER BY g.owner LIMIT 1025",&[&me])?.into_iter().map(|r|json!({"peer":r.get::<_,String>(0),"mutual":r.get::<_,bool>(1)})).collect::<Vec<_>>();
            if list.len() > 1024 {
                return Err(Error::Denied);
            }
            Ok(json!(list))
        }
        ("POST", "/v1/accounts/resolve") => {
            let Lookup { peer } = parse(r)?;
            if !address(&peer) {
                return Err(Error::Invalid);
            }
            let version = if me == peer {
                None
            } else {
                Some(route(tx, me, &peer)?)
            };
            let row = tx
                .query_opt(
                    "SELECT id FROM umi.accounts WHERE address=$1 AND NOT retired",
                    &[&peer],
                )?
                .ok_or(Error::Denied)?;
            let mut result = json!({"address":peer,"account_id":row.get::<_,String>(0)});
            if let Some(v) = version {
                result["route_version"] = json!(v)
            }
            Ok(result)
        }
        ("POST", "/v1/accounts/retire") => {
            let Retire { account_id } = parse(r)?;
            if tx.execute(
                "UPDATE umi.accounts SET retired=true WHERE address=$1 AND id=$2",
                &[&me, &account_id],
            )? != 1
            {
                return Err(Error::Denied);
            }
            tx.execute("DELETE FROM umi.grants WHERE $1 IN (owner,peer)", &[&me])?;
            tx.execute("UPDATE umi.mailbox SET state='cancelled' WHERE state='pending' AND $1 IN (origin,target)",&[&me])?;
            Ok(json!({"retired":true}))
        }
        ("POST", "/v1/consent") => {
            let Grant { peer, allow } = parse(r)?;
            if !address(&peer) || peer == me {
                return Err(Error::Denied);
            }
            lock_pair(tx, me, &peer)?;
            if allow {
                let provider = peer.split_once('@').unwrap().1;
                if tx
                    .query_opt(
                        "SELECT 1 FROM umi.keys WHERE provider=$1 AND state='active'",
                        &[&provider],
                    )?
                    .is_none()
                {
                    return Err(Error::Denied);
                }
                tx.execute("INSERT INTO umi.grants SELECT $1,address,$3 FROM umi.accounts WHERE address=$2 AND NOT retired ON CONFLICT DO NOTHING",&[&me,&peer,&id()])?;
            } else {
                tx.execute(
                    "DELETE FROM umi.grants WHERE (owner=$1 AND peer=$2) OR (owner=$2 AND peer=$1)",
                    &[&me, &peer],
                )?;
                tx.execute("UPDATE umi.mailbox SET state='cancelled' WHERE state='pending' AND ((origin=$1 AND target=$2) OR (origin=$2 AND target=$1))",&[&me,&peer])?;
            }
            Ok(json!({"requested":allow}))
        }
        ("POST", "/v1/send" | "/v1/dispatch") => {
            let (m, v): (Event, Option<String>) = if r.path == "/v1/send" {
                (parse(r)?, None)
            } else {
                let q: Queued = parse(r)?;
                (q.event, Some(q.route_version))
            };
            validate_event(me, &m)?;
            if m.text.contains('\0') {
                return Err(Error::Invalid);
            }
            let current = route(tx, me, &m.to)?;
            if v.is_some_and(|s| s != current) {
                return Err(Error::Denied);
            }
            let inserted=tx.execute("INSERT INTO umi.mailbox(origin,target,id,body) VALUES($1,$2,$3,$4) ON CONFLICT(origin,id) DO NOTHING",&[&me,&m.to,&m.id,&m.text])?;
            if inserted == 1 {
                tx.query_one("SELECT pg_notify('umi_pending',$1)", &[&wake_id(&m.to)])?;
            }
            let row = tx.query_one(
                "SELECT seq,target,body,state FROM umi.mailbox WHERE origin=$1 AND id=$2",
                &[&me, &m.id],
            )?;
            if row.get::<_, &str>(1) != m.to || row.get::<_, &str>(2) != m.text {
                return Err(Error::Conflict);
            }
            Ok(json!({"seq":row.get::<_,i64>(0),"state":row.get::<_,String>(3)}))
        }
        ("GET", path) if path == "/v1/inbox" || path.starts_with("/v1/wait/") => {
            let after: i64 = if path == "/v1/inbox" {
                0
            } else {
                path[9..].parse().map_err(|_| Error::Invalid)?
            };
            if after < 0 {
                return Err(Error::Invalid);
            }
            let rows=tx.query("SELECT seq,origin,id,body FROM umi.mailbox WHERE target=$1 AND state='pending' AND seq>$2 ORDER BY seq LIMIT 100",&[&me,&after])?;
            Ok(Value::Array(rows.iter().map(|v|json!({"seq":v.get::<_,i64>(0),"from":v.get::<_,String>(1),"to":me,"id":v.get::<_,String>(2),"text":v.get::<_,String>(3)})).collect()))
        }
        ("POST", path) if path.starts_with("/v1/ack/") => {
            let seq: i64 = path[8..].parse().map_err(|_| Error::Invalid)?;
            if tx.execute("UPDATE umi.mailbox SET state='accepted' WHERE target=$1 AND seq=$2 AND state IN ('pending','accepted')",&[&me,&seq])?==0{return Err(Error::Denied)}
            Ok(json!({"accepted":true}))
        }
        ("GET", path) if path.starts_with("/v1/status/") => {
            let seq: i64 = path[11..].parse().map_err(|_| Error::Invalid)?;
            let row = tx
                .query_opt(
                    "SELECT state FROM umi.mailbox WHERE origin=$1 AND seq=$2",
                    &[&me, &seq],
                )?
                .ok_or(Error::Denied)?;
            Ok(json!({"state":row.get::<_,String>(0)}))
        }
        _ => Err(Error::Invalid),
    }
}
