//! SQLite UMID profile. All requests run inside the switch's signed write transaction.
//! Only the current registered endpoint can act for an identity.
use super::*;
use ring::digest::{digest, SHA256};
use serde_json::{json, Value};
use uuid::Uuid;
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or(Error::Invalid)
}
fn handle(v: &Value) -> Result<&str> {
    let h = field(v, "handle")?;
    let user = h.strip_suffix("@umi").ok_or(Error::Invalid)?;
    if !(3..=32).contains(&user.len())
        || user.bytes().next().is_none_or(|b| !b.is_ascii_lowercase())
        || !user
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(Error::Invalid);
    }
    Ok(h)
}
fn random() -> String {
    Uuid::new_v4().to_string()
}
fn list(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(sql)?;
    let data = stmt
        .query_map(args, |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    data.iter()
        .map(|s| serde_json::from_str(s).map_err(|_| Error::Storage))
        .collect()
}
impl Network {
    pub(crate) fn identity(&mut self, endpoint: &str, body: &[u8]) -> Result<Value> {
        let v: Value = serde_json::from_slice(body).map_err(|_| Error::Invalid)?;
        // Roll back the complete operation even on validation failure, retaining outer replay checks.
        let tx = self.0.savepoint()?;
        let reply = execute(&tx, endpoint, &v)?;
        tx.commit()?;
        Ok(reply)
    }
}
fn execute(db: &Connection, ep: &str, v: &Value) -> Result<Value> {
    let op = field(v, "action")?;
    let owner = db
        .query_row(
            "SELECT id,handle,revision FROM identities WHERE endpoint=?",
            [ep],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    if op == "claim" {
        let name = handle(v)?;
        if let Some((_, h, _)) = &owner {
            if h != name {
                return Err(Error::Conflict);
            }
        } else {
            let id = random();
            if db.execute(
                "INSERT OR IGNORE INTO identities(id,handle,endpoint) VALUES(?,?,?)",
                params![id, name, ep],
            )? != 1
            {
                return Err(Error::Conflict);
            }
            db.execute(
                "INSERT INTO moves(identity_id,revision,endpoint) VALUES(?,1,?)",
                params![id, ep],
            )?;
            db.execute("DELETE FROM transfer_offers WHERE destination=?", [ep])?;
        }
        return execute(db, ep, &json!({"action":"home"}));
    }
    if op == "offer" || op == "cancel_offer" {
        if owner.is_some() {
            return Err(Error::Conflict);
        }
        db.execute(
            "DELETE FROM transfer_offers WHERE destination=? OR expires<=unixepoch()",
            [ep],
        )?;
        if op == "cancel_offer" {
            return Ok(json!({"cancelled":true}));
        }
        let name = handle(v)?;
        let key = random();
        let hash = digest(&SHA256, key.as_bytes());
        // Unknown handles receive the same response without a usable offer.
        db.execute("INSERT INTO transfer_offers SELECT ?1,i.id,i.revision,?2,unixepoch()+300 FROM identities i JOIN accounts a ON a.address=i.endpoint WHERE handle=?3 AND a.retired IS NULL",params![ep,hash.as_ref(),name])?;
        return Ok(json!({"code":key,"destination":ep,"valid_seconds":300}));
    }
    let Some((id, name, rev)) = owner else {
        if op == "home" {
            return Ok(json!({"identity":null}));
        }
        return Err(Error::Denied);
    };
    if op == "home" {
        let links=list(db,"SELECT json_object('handle',i.handle,'state',CASE WHEN mine.state='block' THEN 'blocked' WHEN mine.state='allow' AND theirs.state='allow' THEN 'connected' WHEN mine.state='allow' THEN 'outgoing' ELSE 'incoming' END,
 'unread',(SELECT count(*) FROM letters WHERE recipient=?1 AND sender=i.id AND state='sent'))
 FROM identities i LEFT JOIN permissions mine ON mine.owner=?1 AND mine.peer=i.id
 LEFT JOIN permissions theirs ON theirs.owner=i.id AND theirs.peer=?1
 WHERE mine.state IS NOT NULL OR theirs.state='allow' ORDER BY i.handle",[&id])?;
        let history=list(db,"SELECT json_object('revision',revision,'account',endpoint,'stamp',stamp) FROM moves WHERE identity_id=? ORDER BY revision DESC LIMIT 10",[&id])?;
        return Ok(
            json!({"identity":{"id":id,"handle":name,"revision":rev,"account":ep},"contacts":links,"history":history}),
        );
    }
    if field(v, "id")? != id || v["revision"].as_i64() != Some(rev) {
        return Err(Error::Conflict);
    }
    if op == "receive" {
        let messages = list(
            db,
            "SELECT json_object('seq',l.seq,'from',i.handle,'text',l.body,'stamp',l.stamp)
          FROM letters l JOIN identities i ON l.sender=i.id
          JOIN permissions a ON a.owner=l.recipient AND a.peer=l.sender AND a.state='allow'
          JOIN permissions b ON b.owner=l.sender AND b.peer=l.recipient AND b.state='allow'
          WHERE l.recipient=? AND l.state='sent' ORDER BY l.seq LIMIT 50",
            [&id],
        )?;
        return Ok(json!({"messages":messages}));
    }
    if op == "move" {
        let dest = field(v, "destination")?;
        let code = field(v, "code")?;
        let proof = digest(&SHA256, code.as_bytes());
        if db.execute("DELETE FROM transfer_offers WHERE destination=?1 AND identity_id=?2 AND revision=?3 AND proof=?4 AND expires>unixepoch() AND EXISTS(SELECT 1 FROM accounts WHERE address=?1 AND retired IS NULL) AND NOT EXISTS(SELECT 1 FROM identities WHERE endpoint=?1)",params![dest,id,rev,proof.as_ref()])?!=1{return Err(Error::Denied)}
        db.execute(
            "UPDATE identities SET endpoint=?,revision=revision+1 WHERE id=?",
            params![dest, id],
        )?;
        db.execute(
            "INSERT INTO moves(identity_id,revision,endpoint) VALUES(?,?,?)",
            params![id, rev + 1, dest],
        )?;
        db.execute("DELETE FROM transfer_offers WHERE identity_id=?", [&id])?;
        return Ok(json!({"moved":true,"revision":rev+1}));
    }
    let h = handle(v)?;
    if name == h {
        return Err(Error::Invalid);
    }
    let target=db.query_row("SELECT i.id FROM identities i JOIN accounts a ON a.address=i.endpoint WHERE i.handle=? AND a.retired IS NULL",[h],|r|r.get::<_,String>(0)).optional()?;
    let Some(peer) = target else {
        if op == "request" {
            return Ok(json!({"submitted":true}));
        }
        return Err(Error::Denied);
    };
    let state = |a: &str, b: &str| -> Result<String> {
        Ok(db
            .query_row(
                "SELECT state FROM permissions WHERE owner=? AND peer=?",
                params![a, b],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    };
    let mine = state(&id, &peer)?;
    let other = state(&peer, &id)?;
    match op {
        "request" | "accept" => {
            if mine == "block" || (op == "accept" && other != "allow") {
                return Err(Error::Denied);
            }
            if other != "block" {
                db.execute(
                    "INSERT OR IGNORE INTO permissions VALUES(?,?,'allow')",
                    params![id, peer],
                )?;
            }
            Ok(json!({"submitted":true}))
        }
        "block" | "disconnect" | "unblock" => {
            if (op == "unblock") != (mine == "block") {
                return Err(Error::Denied);
            }
            db.execute("DELETE FROM permissions WHERE (owner=?1 AND peer=?2) OR (owner=?2 AND peer=?1 AND state='allow')",params![id,peer])?;
            if op == "block" {
                db.execute(
                    "INSERT INTO permissions VALUES(?,?,'block')",
                    params![id, peer],
                )?;
            }
            db.execute("UPDATE letters SET state='cancelled' WHERE state='sent' AND ((sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1))",params![id,peer])?;
            Ok(json!({"ok":true}))
        }
        "compose" | "send" => {
            let mutual = mine == "allow" && other == "allow";
            if mine == "block"
                || other == "block"
                || (!mutual && (op == "send" || other == "allow"))
            {
                return Err(Error::Denied);
            }
            let event = field(v, "event")?;
            let text = field(v, "text")?;
            validate_event(
                &name,
                &Event {
                    id: event.into(),
                    to: h.into(),
                    text: text.into(),
                },
            )?;
            // Check the event before changing consent. An old retry must never reopen a declined chat.
            if let Some((seq, to, body, status)) = db
                .query_row(
                    "SELECT seq,recipient,body,state FROM letters WHERE sender=? AND event=?",
                    params![id, event],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?
            {
                if to != peer || body != text {
                    return Err(Error::Conflict);
                }
                return Ok(json!({"seq":seq,"state":status}));
            }
            let status = if mutual {
                "sent"
            } else {
                db.execute(
                    "INSERT OR IGNORE INTO permissions VALUES(?,?,'allow')",
                    params![id, peer],
                )?;
                "waiting"
            };
            if db.execute("INSERT OR IGNORE INTO letters(sender,recipient,event,body,state) VALUES(?,?,?,?,?)",params![id,peer,event,text,status])?!=1{return Err(Error::Conflict)}
            Ok(json!({"seq":db.last_insert_rowid(),"state":status}))
        }
        _ if mine != "allow" || other != "allow" => Err(Error::Denied),
        "thread" => {
            let before = v["before"].as_i64().unwrap_or(i64::MAX);
            let messages=list(db,"SELECT json_object('seq',seq,'mine',sender=?1,'text',body,'stamp',stamp,'state',state) FROM letters WHERE seq<?3 AND ((sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1 AND state IN ('sent','received'))) ORDER BY seq DESC LIMIT 50",params![id,peer,before])?;
            Ok(json!({"messages":messages.into_iter().rev().collect::<Vec<_>>() }))
        }
        "ack" => {
            let seq = v["seq"].as_i64().ok_or(Error::Invalid)?;
            if db.execute("UPDATE letters SET state='received' WHERE sender=? AND recipient=? AND seq=? AND state IN ('sent','received')",params![peer,id,seq])?!=1{return Err(Error::Denied)}
            Ok(json!({"received":true}))
        }
        _ => Err(Error::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Network {
        let db = Network::signed(":memory:", "test").unwrap();
        for endpoint in ["a@orbit", "b@harbor", "c@meadow"] {
            db.register(endpoint).unwrap();
        }
        db
    }
    fn invoke(db: &mut Network, ep: &str, v: Value) -> Result<Value> {
        db.identity(ep, &serde_json::to_vec(&v).unwrap())
    }
    #[test]
    fn concurrent_offers_and_expiry() {
        let mut db = fixture();
        let claim = json!({"action":"claim","handle":"alice@umi"});
        let who = invoke(&mut db, "a@orbit", claim).unwrap()["identity"].clone();
        let offer = json!({"action":"offer","handle":"alice@umi"});
        let transfer = |dest: &str, proof: Value| json!({"id":who["id"],"revision":1,"action":"move","code":proof["code"],"destination":dest});
        let expired = invoke(&mut db, "c@meadow", offer.clone()).unwrap();
        db.0.execute("UPDATE transfer_offers SET expires=unixepoch()", [])
            .unwrap();
        assert_eq!(
            invoke(&mut db, "a@orbit", transfer("c@meadow", expired)),
            Err(Error::Denied)
        );
        let b = invoke(&mut db, "b@harbor", offer.clone()).unwrap();
        let c = invoke(&mut db, "c@meadow", offer).unwrap();
        invoke(&mut db, "a@orbit", transfer("b@harbor", b)).unwrap();
        let mut stale = transfer("c@meadow", c);
        stale["revision"] = json!(2);
        assert_eq!(invoke(&mut db, "b@harbor", stale), Err(Error::Denied));
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM transfer_offers", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn invalid_or_ambiguous_handles() {
        let mut db = fixture();
        for h in [
            "a@umi",
            "UPPER@umi",
            "joe@orbit",
            "joe@umi@umi",
            "joe @umi",
            "joe.@umi",
            "1aaa@umi",
            "јoe@umi",
        ] {
            assert_eq!(
                invoke(&mut db, "a@orbit", json!({"action":"claim","handle":h})),
                Err(Error::Invalid)
            );
        }
    }
}
