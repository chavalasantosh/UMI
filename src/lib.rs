//! Platform-neutral routing. Each authenticated endpoint owns one inbox.
//! Adapters normalize provider events before submission and acknowledge
//! delivery only after their destination accepts the event.
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
#[derive(Debug, PartialEq)]
pub enum Error {
    Invalid,
    Denied,
    Conflict,
    Storage,
}
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}
type Result<T> = std::result::Result<T, Error>;
pub use umi_sdk::{credential, Delivery, Event};
pub trait Adapter {
    type Native;
    fn normalize(&self, source: Self::Native) -> Result<Event>;
    fn render(&self, delivery: &Delivery) -> Result<Self::Native>;
}
pub struct JsonAdapter;
impl Adapter for JsonAdapter {
    type Native = serde_json::Value;
    fn normalize(&self, value: Self::Native) -> Result<Event> {
        serde_json::from_value(value).map_err(|_| Error::Invalid)
    }
    fn render(&self, item: &Delivery) -> Result<Self::Native> {
        serde_json::to_value(item).map_err(|_| Error::Invalid)
    }
}
pub fn address(s: &str) -> bool {
    let Some((account, provider)) = s.split_once('@') else {
        return false;
    };
    [account, provider].iter().all(|part| {
        !part.is_empty()
            && part.len() <= 128
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    })
}
pub struct Network(Connection);
impl Network {
    pub fn open(path: &str) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL;
 PRAGMA synchronous=FULL;
 PRAGMA busy_timeout=3000;
 CREATE TABLE IF NOT EXISTS grants(owner TEXT,peer TEXT,PRIMARY KEY(owner,peer));
 CREATE TABLE IF NOT EXISTS mailbox(seq INTEGER PRIMARY KEY AUTOINCREMENT,origin TEXT NOT NULL,target TEXT NOT NULL,id TEXT NOT NULL,body TEXT NOT NULL,state TEXT NOT NULL DEFAULT 'pending',UNIQUE(origin,id));
 CREATE INDEX IF NOT EXISTS pending ON mailbox(target,state,seq);")?;
        Ok(Self(db))
    }
    pub fn consent(&mut self, owner: &str, peer: &str, allow: bool) -> Result<()> {
        if !address(owner) || !address(peer) || owner == peer {
            return Err(Error::Invalid);
        }
        let tx = self.0.savepoint()?;
        if allow {
            tx.execute(
                "INSERT OR IGNORE INTO grants VALUES(?,?)",
                params![owner, peer],
            )?;
        } else {
            tx.execute(
                "DELETE FROM grants WHERE (owner=?1 AND peer=?2) OR (owner=?2 AND peer=?1)",
                params![owner, peer],
            )?;
            tx.execute("UPDATE mailbox SET state='cancelled' WHERE state='pending' AND ((origin=?1 AND target=?2) OR (origin=?2 AND target=?1))",params![owner,peer])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn submit(&mut self, from: &str, m: Event) -> Result<(i64, String)> {
        validate_event(from, &m)?;
        let tx = self.0.savepoint()?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM grants WHERE (owner=?1 AND peer=?2) OR (owner=?2 AND peer=?1)",
            params![from, m.to],
            |r| r.get(0),
        )?;
        if count != 2 {
            return Err(Error::Denied);
        }
        tx.execute("INSERT INTO mailbox(origin,target,id,body) VALUES(?,?,?,?) ON CONFLICT(origin,id) DO NOTHING",params![from,m.to,m.id,m.text])?;
        let (seq, to, text, state): (i64, String, String, String) = tx.query_row(
            "SELECT seq,target,body,state FROM mailbox WHERE origin=? AND id=?",
            params![from, m.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        if to != m.to || text != m.text {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok((seq, state))
    }
    pub fn inbox(&self, owner: &str) -> Result<Vec<Delivery>> {
        self.inbox_after(owner, 0)
    }
    pub fn inbox_after(&self, owner: &str, after: i64) -> Result<Vec<Delivery>> {
        if after < 0 {
            return Err(Error::Invalid);
        }
        let mut q=self.0.prepare("SELECT seq,origin,id,body FROM mailbox WHERE target=? AND state='pending' AND seq>? ORDER BY seq LIMIT 100")?;
        let items = q
            .query_map(params![owner, after], |r| {
                Ok(Delivery {
                    seq: r.get(0)?,
                    from: r.get(1)?,
                    event: Event {
                        id: r.get(2)?,
                        to: owner.into(),
                        text: r.get(3)?,
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }
    pub fn ack(&mut self, owner: &str, seq: i64) -> Result<()> {
        let n=self.0.execute("UPDATE mailbox SET state='accepted' WHERE target=? AND seq=? AND state IN ('pending','accepted')",params![owner,seq])?;
        if n == 0 {
            return Err(Error::Denied);
        }
        Ok(())
    }
    pub fn status(&self, owner: &str, seq: i64) -> Result<String> {
        self.0
            .query_row(
                "SELECT state FROM mailbox WHERE origin=? AND seq=?",
                params![owner, seq],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Denied)
    }
}

/// A member ID is a single routing namespace, never a URL.
pub fn provider_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
impl Network {
    /// Apply the operator's registry snapshot before serving traffic.
    /// Dropping a namespace cancels undelivered items and both consent directions.
    pub fn reconcile<'a>(&mut self, members: impl Iterator<Item = &'a str>) -> Result<()> {
        let tx = self.0.savepoint()?;
        tx.execute_batch("CREATE TEMP TABLE active_members(name TEXT PRIMARY KEY);")?;
        for name in members {
            if !provider_id(name) {
                return Err(Error::Invalid);
            }
            tx.execute("INSERT INTO active_members VALUES(?)", [name])?;
        }
        tx.execute_batch("
        DELETE FROM grants WHERE substr(owner,instr(owner,'@')+1) NOT IN (SELECT name FROM active_members)
          OR substr(peer,instr(peer,'@')+1) NOT IN (SELECT name FROM active_members);
        UPDATE mailbox SET state='cancelled' WHERE state='pending' AND (
          substr(origin,instr(origin,'@')+1) NOT IN (SELECT name FROM active_members)
          OR substr(target,instr(target,'@')+1) NOT IN (SELECT name FROM active_members));
        DROP TABLE active_members;")?;
        tx.commit()?;
        Ok(())
    }
}
#[test]
fn offboarding_does_not_resurrect_old_routes() {
    let mut db = Network::open(":memory:").unwrap();
    let a = "a@orbit";
    let b = "b@river";
    let c = "c@harbor";
    for other in [b, c] {
        db.consent(a, other, true).unwrap();
        db.consent(other, a, true).unwrap();
    }
    let event = |peer: &str, id: &str| Event {
        id: id.into(),
        to: peer.into(),
        text: "Hi".into(),
    };
    let (seq, _) = db.submit(a, event(b, "first")).unwrap();
    db.submit(a, event(c, "second")).unwrap();
    db.reconcile(["orbit", "harbor"].into_iter()).unwrap();
    db.reconcile(["orbit", "harbor", "river"].into_iter())
        .unwrap();
    assert_eq!(db.status(a, seq).unwrap(), "cancelled");
    assert_eq!(db.inbox(b).unwrap().len(), 0);
    assert_eq!(db.inbox(c).unwrap().len(), 1);
    db.consent(b, a, true).unwrap();
    assert_eq!(db.submit(b, event(a, "third")), Err(Error::Denied));
}
mod directory;
pub mod membership;
pub use umi_sdk as sdk;

pub fn validate_event(from: &str, m: &Event) -> std::result::Result<(), Error> {
    if !address(from)
        || !address(&m.to)
        || from == m.to
        || m.text.trim().is_empty()
        || m.text.len() > 4096
        || m.id.is_empty()
        || m.id.len() > 128
        || !m
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
pub mod pg;

mod identity;
pub mod outbox;
