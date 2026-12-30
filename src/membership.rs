//! Provider authentication for the signed switch. The registry is managed locally.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use ring::signature::{self, Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn public(key: &Ed25519KeyPair) -> String {
    B64.encode(key.public_key().as_ref())
}
pub struct Request<'a> {
    pub audience: &'a str,
    pub account: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub timestamp: u64,
    pub nonce: &'a str,
    pub body: &'a [u8],
}
impl Request<'_> {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = format!(
            "UMI-SWITCH/1\n{}\n{}\n{}\n{}\n{}\n{}\n",
            self.audience, self.account, self.method, self.path, self.timestamp, self.nonce
        )
        .into_bytes();
        out.extend_from_slice(self.body);
        out
    }
    pub fn sign(&self, key: &Ed25519KeyPair) -> String {
        B64.encode(key.sign(&self.bytes()).as_ref())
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
struct Queued {
    event: Event,
    route_version: String,
}
impl Network {
    pub fn signed(path: &str, audience: &str) -> Result<Self> {
        if !provider_id(audience) {
            return Err(Error::Invalid);
        }
        let db = Self::open(path)?;
        db.0.execute_batch("CREATE TABLE IF NOT EXISTS instance(id INTEGER PRIMARY KEY CHECK(id=1),name TEXT);
 CREATE TABLE IF NOT EXISTS signing_keys(provider TEXT NOT NULL,pk BLOB PRIMARY KEY,state TEXT NOT NULL);
 CREATE UNIQUE INDEX IF NOT EXISTS one_active ON signing_keys(provider) WHERE state='active';
 CREATE UNIQUE INDEX IF NOT EXISTS one_pending ON signing_keys(provider) WHERE state='pending';
 CREATE TABLE IF NOT EXISTS nonces(provider TEXT,nonce TEXT,expires INTEGER,PRIMARY KEY(provider,nonce));
 CREATE INDEX IF NOT EXISTS expiry ON nonces(expires);
 CREATE TABLE IF NOT EXISTS audit(seq INTEGER PRIMARY KEY,provider TEXT,action TEXT,at INTEGER DEFAULT(unixepoch()));")?;
        db.0.execute("INSERT OR IGNORE INTO instance VALUES(1,?)", [audience])?;
        if db
            .0
            .query_row("SELECT name FROM instance", [], |r| r.get::<_, String>(0))?
            != audience
        {
            return Err(Error::Conflict);
        }
        db.init_directory()?;
        db.0.execute_batch(include_str!("identity.sql"))?;
        Ok(db)
    }
    pub fn approve(&mut self, name: &str, encoded: &str) -> Result<()> {
        let pk = B64.decode(encoded).map_err(|_| Error::Invalid)?;
        if !provider_id(name) || pk.len() != 32 {
            return Err(Error::Invalid);
        }
        let tx = self.0.transaction()?;
        let n = tx.execute(
            "INSERT OR IGNORE INTO signing_keys(provider,pk,state) VALUES(?,?,'pending')",
            params![name, pk],
        )?;
        if n != 1 {
            return Err(Error::Conflict);
        }
        tx.execute(
            "INSERT INTO audit(provider,action) VALUES(?,'approve')",
            [name],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn retire(&mut self, name: &str, only_pending: bool) -> Result<()> {
        let tx = self.0.transaction()?;
        let n=tx.execute("UPDATE signing_keys SET state='retired' WHERE provider=? AND (state='pending' OR (state='active' AND ?=0))",params![name,only_pending])?;
        if n == 0 {
            return Err(Error::Invalid);
        }
        if !only_pending {
            tx.execute(
                "UPDATE accounts SET retired=unixepoch() WHERE provider=? AND retired IS NULL",
                [name],
            )?;
            tx.execute("DELETE FROM grants WHERE substr(owner,instr(owner,'@')+1)=?1 OR substr(peer,instr(peer,'@')+1)=?1",[name])?;
            tx.execute("UPDATE mailbox SET state='cancelled' WHERE state='pending' AND (substr(origin,instr(origin,'@')+1)=?1 OR substr(target,instr(target,'@')+1)=?1)",[name])?;
        }
        tx.execute(
            "INSERT INTO audit(provider,action) VALUES(?,?)",
            params![name, if only_pending { "cancel" } else { "revoke" }],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn audit(&self) -> Result<Value> {
        let mut s = self
            .0
            .prepare("SELECT seq,provider,action,at FROM audit ORDER BY seq DESC LIMIT 100")?;
        let rows=s.query_map([],|r|Ok(json!({"seq":r.get::<_,i64>(0)?,"provider":r.get::<_,String>(1)?,"action":r.get::<_,String>(2)?,"at":r.get::<_,i64>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Value::Array(rows))
    }
    pub fn handle(&mut self, req: Request<'_>, signature: &str) -> Result<Value> {
        let (_, name) = req.account.split_once('@').ok_or(Error::Denied)?;
        if !address(req.account)
            || !provider_id(name)
            || uuid::Uuid::parse_str(req.nonce)
                .map(|n| n.to_string())
                .as_deref()
                != Ok(req.nonce)
            || now().abs_diff(req.timestamp) > 60
        {
            return Err(Error::Denied);
        }
        let sig = B64.decode(signature).map_err(|_| Error::Denied)?;
        let bytes = req.bytes();
        self.0.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| {
            if self
                .0
                .query_row("SELECT name FROM instance", [], |r| r.get::<_, String>(0))?
                != req.audience
            {
                return Err(Error::Denied);
            }
            let keys=self.0.prepare("SELECT pk,state FROM signing_keys WHERE provider=? AND state IN ('pending','active')")?.query_map([name],|r|Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let (pk, state) = keys
                .into_iter()
                .find(|(pk, _)| {
                    signature::UnparsedPublicKey::new(&signature::ED25519, pk)
                        .verify(&bytes, &sig)
                        .is_ok()
                })
                .ok_or(Error::Denied)?;
            self.0
                .execute("DELETE FROM nonces WHERE expires < unixepoch()", [])?;
            if self.0.execute(
                "INSERT OR IGNORE INTO nonces VALUES(?,?,?)",
                params![name, req.nonce, req.timestamp + 60],
            )? == 0
            {
                return Err(Error::Denied);
            }
            if state == "pending" {
                self.0.execute(
                    "UPDATE signing_keys SET state='retired' WHERE provider=? AND state='active'",
                    [name],
                )?;
                self.0
                    .execute("UPDATE signing_keys SET state='active' WHERE pk=?", [pk])?;
                self.0.execute(
                    "INSERT INTO audit(provider,action) VALUES(?,'activate')",
                    [name],
                )?;
            }
            Ok(self.dispatch(&req))
        })();
        match result {
            Ok(out) if out != Err(Error::Storage) => {
                if self.0.execute_batch("COMMIT").is_err() {
                    let _ = self.0.execute_batch("ROLLBACK");
                    return Err(Error::Storage);
                }
                out
            }
            other => {
                self.0.execute_batch("ROLLBACK")?;
                other.and_then(|v| v)
            }
        }
    }
    fn dispatch(&mut self, r: &Request<'_>) -> Result<Value> {
        let mut stmt = self
            .0
            .prepare("SELECT provider FROM signing_keys WHERE state='active' ORDER BY provider")?;
        let members = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let known = |a: &str| {
            a.split_once('@')
                .is_some_and(|(_, p)| members.iter().any(|s| s == p))
        };
        let me = r.account;
        match (r.method, r.path) {
            ("POST", "/v1/accounts/register") => {
                if !r.body.is_empty()
                    && serde_json::from_slice::<Value>(r.body).ok() != Some(json!({}))
                {
                    return Err(Error::Invalid);
                }
                return self.register(me);
            }
            ("GET", "/v1/providers") => {}
            _ if self.account_id(me)?.is_none() => return Err(Error::Denied),
            _ => {}
        }
        match (r.method, r.path) {
            ("GET", "/v1/contacts") => {
                // Only incoming grants are visible. Never reveal whether an outbound address exists.
                let mut stmt=self.0.prepare("SELECT g.owner, EXISTS(SELECT 1 FROM grants b WHERE b.owner=g.peer AND b.peer=g.owner) FROM grants g WHERE g.peer=? ORDER BY g.owner LIMIT 1025")?;
                let list = stmt
                    .query_map([me], |r| {
                        Ok(json!({"peer":r.get::<_,String>(0)?,"mutual":r.get::<_,bool>(1)?}))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if list.len() > 1024 {
                    return Err(Error::Denied);
                }
                Ok(json!(list))
            }
            ("POST", "/v1/identity") => self.identity(me, r.body),
            ("POST", "/v1/accounts/resolve") => self.resolve(me, r.body),
            ("POST", "/v1/accounts/retire") => self.close_account(me, r.body),
            ("GET", "/v1/providers") => Ok(
                json!({"providers":members,"version":1,"features":["one-id-v1","umid-v1","text","contacts","consent","ack","status","accounts","outbox","live"],"e2ee":false,"max_utf8_bytes":4096}),
            ),
            ("POST", "/v1/consent") => {
                let g: Grant = serde_json::from_slice(r.body).map_err(|_| Error::Invalid)?;
                if g.allow && (!known(&g.peer) || !address(&g.peer) || g.peer == me) {
                    return Err(Error::Denied);
                }
                // Do not disclose account existence to an unapproved caller.
                if g.allow && self.account_id(&g.peer)?.is_none() {
                    return Ok(json!({"requested":true}));
                }

                self.consent(me, &g.peer, g.allow)?;
                Ok(json!({"requested":g.allow}))
            }
            ("POST", "/v1/dispatch") => {
                let Queued {
                    event,
                    route_version,
                } = serde_json::from_slice(r.body).map_err(|_| Error::Invalid)?;
                let current:bool=self.0.query_row("SELECT EXISTS(SELECT 1 FROM route_versions WHERE owner=? AND peer=? AND version=?)",params![me,event.to,route_version],|row|row.get(0))?;
                if !current || !known(&event.to) || self.account_id(&event.to)?.is_none() {
                    return Err(Error::Denied);
                }
                let (seq, state) = self.submit(me, event)?;
                Ok(json!({"seq":seq,"state":state}))
            }
            ("POST", "/v1/send") => {
                let m: Event = serde_json::from_slice(r.body).map_err(|_| Error::Invalid)?;
                if !known(&m.to) || self.account_id(&m.to)?.is_none() {
                    return Err(Error::Denied);
                }
                let (seq, state) = self.submit(me, m)?;
                Ok(json!({"seq":seq,"state":state}))
            }
            ("GET", path) if path.starts_with("/v1/wait/") => {
                let after = path[9..].parse::<i64>().map_err(|_| Error::Invalid)?;
                Ok(json!(self.inbox_after(me, after)?))
            }
            ("GET", "/v1/inbox") => Ok(json!(self.inbox(me)?)),
            ("POST", path) if path.starts_with("/v1/ack/") => {
                self.ack(me, path[8..].parse().map_err(|_| Error::Invalid)?)?;
                Ok(json!({"accepted":true}))
            }
            ("GET", path) if path.starts_with("/v1/status/") => {
                Ok(json!({"state":self.status(me,path[11..].parse().map_err(|_|Error::Invalid)?)?}))
            }
            _ => Err(Error::Invalid),
        }
    }
}
