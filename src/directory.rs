//! The switch accepts only provider-attested names. Retired addresses stay reserved.
use super::*;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    peer: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retirement {
    account_id: String,
}
impl Network {
    pub(crate) fn init_directory(&self) -> Result<()> {
        self.0.execute_batch(
            "CREATE TABLE IF NOT EXISTS accounts(
 address TEXT PRIMARY KEY,account_id TEXT UNIQUE NOT NULL,
 provider TEXT NOT NULL,created INTEGER NOT NULL DEFAULT(unixepoch()),retired INTEGER);
 CREATE TABLE IF NOT EXISTS route_versions(owner TEXT,peer TEXT,version TEXT NOT NULL,PRIMARY KEY(owner,peer));
 CREATE TRIGGER IF NOT EXISTS invalidate_route AFTER DELETE ON grants BEGIN
 DELETE FROM route_versions WHERE (owner=OLD.owner AND peer=OLD.peer) OR (owner=OLD.peer AND peer=OLD.owner);
 END;
 CREATE INDEX IF NOT EXISTS provider_accounts ON accounts(provider,retired);",
        )?;
        Ok(())
    }
    pub(crate) fn account_id(&self, address: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT account_id FROM accounts WHERE address=? AND retired IS NULL",
                [address],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub(crate) fn register(&self, me: &str) -> Result<Value> {
        let (_, provider) = me.split_once('@').ok_or(Error::Invalid)?;
        if let Some(id) = self.account_id(me)? {
            return Ok(json!({"address":me,"account_id":id}));
        }
        // A previously unregistered 0.5 name with data must never be claimed by a new owner.
        let history: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM mailbox WHERE origin=?1 OR target=?1)
 OR EXISTS(SELECT 1 FROM grants WHERE owner=?1 OR peer=?1)",
            [me],
            |r| r.get(0),
        )?;
        if history {
            return Err(Error::Conflict);
        }
        let id = Uuid::new_v4().to_string();
        if self.0.execute(
            "INSERT OR IGNORE INTO accounts(address,account_id,provider) VALUES(?,?,?)",
            params![me, id, provider],
        )? == 0
        {
            return Err(Error::Conflict);
        }
        Ok(json!({"address":me,"account_id":id}))
    }
    pub(crate) fn resolve(&self, me: &str, body: &[u8]) -> Result<Value> {
        let Lookup { peer } = serde_json::from_slice(body).map_err(|_| Error::Invalid)?;
        if !address(&peer) {
            return Err(Error::Invalid);
        }
        if me != peer {
            let mutual: bool = self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM grants WHERE owner=?1 AND peer=?2)
 AND EXISTS(SELECT 1 FROM grants WHERE owner=?2 AND peer=?1)",
                params![me, peer],
                |r| r.get(0),
            )?;
            if !mutual {
                return Err(Error::Denied);
            }
        }
        let id = self.account_id(&peer)?.ok_or(Error::Denied)?;
        if me == peer {
            return Ok(json!({"address":peer,"account_id":id}));
        }
        self.0.execute(
            "INSERT OR IGNORE INTO route_versions VALUES(?,?,?)",
            params![me, peer, Uuid::new_v4().to_string()],
        )?;
        let version: String = self.0.query_row(
            "SELECT version FROM route_versions WHERE owner=? AND peer=?",
            params![me, peer],
            |r| r.get(0),
        )?;
        Ok(json!({"address":peer,"account_id":id,"route_version":version}))
    }
    pub(crate) fn close_account(&mut self, me: &str, body: &[u8]) -> Result<Value> {
        let Retirement { account_id } = serde_json::from_slice(body).map_err(|_| Error::Invalid)?;
        let tx = self.0.savepoint()?;
        if tx.execute("UPDATE accounts SET retired=unixepoch() WHERE address=? AND account_id=? AND retired IS NULL",params![me,account_id])?!=1{return Err(Error::Denied)}
        tx.execute("DELETE FROM grants WHERE owner=?1 OR peer=?1", [me])?;
        tx.execute("UPDATE mailbox SET state='cancelled' WHERE state='pending' AND (origin=?1 OR target=?1)",[me])?;
        tx.commit()?;
        Ok(json!({"retired":true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_history_cannot_be_claimed() {
        let mut db = Network::signed(":memory:", "test").unwrap();
        let a = "former@alpha";
        let b = "peer@beta";
        db.consent(a, b, true).unwrap();
        db.consent(b, a, true).unwrap();
        db.submit(
            a,
            Event {
                id: "old".into(),
                to: b.into(),
                text: "old".into(),
            },
        )
        .unwrap();
        db.consent(a, b, false).unwrap();
        assert_eq!(db.register(a), Err(Error::Conflict));
        assert_eq!(db.register(b), Err(Error::Conflict));
        assert!(db.register("other@alpha").is_ok());
    }
    #[test]
    fn stable_across_restart_and_retired_after_provider_removal() {
        let path = std::env::temp_dir().join(format!("{}.sqlite", Uuid::new_v4()));
        let open = || Network::signed(path.to_str().unwrap(), "lab").unwrap();
        let me = "account@alpha";
        let mut db = open();
        let key = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .unwrap();
        let k = ring::signature::Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
        db.approve("alpha", &crate::membership::public(&k)).unwrap();
        let nonce = Uuid::new_v4().to_string();
        let req = crate::membership::Request {
            account: me,
            audience: "lab",
            method: "POST",
            path: "/v1/accounts/register",
            timestamp: crate::membership::now(),
            nonce: &nonce,
            body: b"{}",
        };
        let sig = req.sign(&k);
        let first = db.handle(req, &sig).unwrap();
        drop(db);
        let mut db = open();
        assert_eq!(db.register(me).unwrap(), first);
        db.retire("alpha", false).unwrap();
        drop(db);
        let db = open();
        assert_eq!(db.register(me), Err(Error::Conflict));
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
