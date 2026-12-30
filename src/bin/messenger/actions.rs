use super::*;
include!("federated.rs");

fn rows(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut q = db.prepare(sql)?;
    let result = q
        .query_map(args, |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    result
        .into_iter()
        .map(|s| serde_json::from_str(&s).map_err(|_| INTERNAL))
        .collect()
}
fn relation(db: &Connection, owner: &str, peer: &str) -> Result<String> {
    Ok(db
        .query_row(
            "SELECT state FROM contacts WHERE owner=? AND peer=?",
            params![owner, peer],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}
fn set_relation(db: &Connection, a: &str, b: &str, state: &str) -> Result<()> {
    db.execute("INSERT INTO contacts(owner,peer,state) VALUES(?,?,?) ON CONFLICT(owner,peer) DO UPDATE SET state=excluded.state,draft='',pinned=0",params![a,b,state])?;
    Ok(())
}
impl Core {
    async fn change(&mut self, me: &str, peer: &str, op: &str) -> Result<()> {
        if me == peer || !umi::address(peer) {
            return Err(BAD);
        }
        if self.net.domain.is_some() && remote(me, peer) {
            return self.remote_change(me, peer, op).await;
        }
        let state = relation(&self.db, me, peer)?;
        let other = relation(&self.db, peer, me)?;
        let client = self.net.client(me)?;
        let pair = match op {
            "request"
                if (state.is_empty() || state == "closed")
                    && (other.is_empty() || other == "closed") =>
            {
                if !self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM people WHERE address=?)",
                    [peer],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Err(DENIED);
                }
                client.consent(peer, true).await?;
                ("outgoing", "incoming")
            }
            "accept" if state == "incoming" && other == "outgoing" => {
                client.consent(peer, true).await?;
                client.resolve(peer).await?;
                self.net.client(peer)?.resolve(me).await?;
                ("connected", "connected")
            }
            "remove" if matches!(state.as_str(), "outgoing" | "incoming" | "connected") => {
                client.consent(peer, false).await?;
                ("closed", "closed")
            }
            "block" if !state.is_empty() && state != "blocked" => {
                client.consent(peer, false).await?;
                (
                    "blocked",
                    if other == "blocked" {
                        "blocked"
                    } else {
                        "closed"
                    },
                )
            }
            "unblock" if state == "blocked" => ("closed", &other[..]),
            _ => return Err(DENIED),
        };
        let tx = self.db.transaction()?;
        set_relation(&tx, me, peer, pair.0)?;
        set_relation(&tx, peer, me, pair.1)?;
        tx.commit()?;
        Ok(())
    }
    async fn sync(&mut self, me: &str, client: &Gateway) -> Result<()> {
        if self.net.domain.is_some() {
            self.reconcile(me, client).await?;
        }
        for item in client.inbox().await? {
            if item.event.to != me || relation(&self.db, me, &item.from)? != "connected" {
                continue;
            }
            // Commit the incoming copy before acknowledgement. Replayed sequences never add unread counts.
            self.db.execute("INSERT OR IGNORE INTO messages(owner,peer,origin,event,body,seq,status,unread) VALUES(?1,?2,?2,?3,?4,?5,'Received',1)",params![me,item.from,item.event.id,item.event.text,item.seq])?;
            client.ack(item.seq).await?;
        }
        let pending=rows(&self.db,"SELECT json_object('row',row,'seq',seq,'ticket',ticket) FROM messages WHERE owner=? AND origin=owner AND status IN ('Queued','Pending') ORDER BY checked,row LIMIT 16",[me])?;
        for item in pending {
            let (state, seq) = if let Some(seq) = item["seq"].as_i64() {
                (format!("{:?}", client.status(seq).await?), Some(seq))
            } else {
                let t = client
                    .ticket(item["ticket"].as_i64().ok_or(INTERNAL)?)
                    .await?;
                (
                    if t.seq.is_some() {
                        "Pending".into()
                    } else {
                        format!("{:?}", t.state)
                    },
                    t.seq,
                )
            };
            self.db.execute(
                "UPDATE messages SET status=?,seq=?,checked=unixepoch() WHERE owner=? AND row=?",
                params![state, seq, me, item["row"].as_i64()],
            )?;
        }
        Ok(())
    }
    fn snapshot(&self, me: &str, peer: &str, limit: i64) -> Result<Value> {
        let profile=rows(&self.db,"SELECT json_object('address',address,'name',label,'bio',bio,'listed',listed) FROM people WHERE address=?",[me])?;
        let contacts=rows(&self.db,"SELECT json_object('address',c.peer,'name',coalesce(p.label,substr(c.peer,1,instr(c.peer,'@')-1)),'bio',coalesce(p.bio,'Remote address'),'state',c.state,'pinned',c.pinned,'draft',c.draft,
 'unread',(SELECT count(*) FROM messages m WHERE m.owner=c.owner AND m.peer=c.peer AND unread=1),
 'preview',coalesce(last.body,''),'stamp',last.stamp)
 FROM contacts c LEFT JOIN people p ON p.address=c.peer LEFT JOIN messages last ON last.row=(SELECT max(row) FROM messages WHERE owner=c.owner AND peer=c.peer)
 WHERE c.owner=? ORDER BY c.pinned DESC,last.row DESC,p.label",[me])?;
        let messages=rows(&self.db,"SELECT json_object('row',row,'text',body,'mine',origin=owner,'star',star,'id',event,'status',status,'stamp',stamp,'seq',seq,'ticket',ticket)
 FROM messages WHERE owner=? AND peer=? ORDER BY row DESC LIMIT ?",params![me,peer,limit])?;
        Ok(
            json!({"profile":profile.first(),"contacts":contacts,"messages":messages.into_iter().rev().collect::<Vec<_>>() }),
        )
    }
    pub async fn act(&mut self, me: &str, op: &str, v: &Value) -> Result<Value> {
        let c = self.net.client(me)?;
        if self.net.domain.is_some() {
            self.recover(me, &c).await?;
        }
        let peer = v["peer"].as_str().unwrap_or("");
        let row = v["row"].as_i64().unwrap_or(0);
        match op {
            "identity" => return Ok(c.identity(v["command"].clone()).await?),
            "sync" => {
                self.sync(me, &c).await?;
            }
            "find" => {
                let q = field(v, "q")?.trim().to_lowercase();
                if self.net.domain.is_some() && remote(me, &q) {
                    let name = q.split_once('@').map(|(n, _)| n).unwrap_or(&q);
                    return Ok(
                        json!([{"address":q,"name":name,"bio":"Remote address. Account existence is private until both sides agree."}]),
                    );
                }
                return Ok(json!(rows(&self.db,"SELECT json_object('address',address,'name',label,'bio',bio) FROM people p WHERE address<>?1 AND ((listed=1 AND (instr(lower(label),?2)>0 OR instr(address,?2)>0)) OR address=?2) AND NOT EXISTS(SELECT 1 FROM contacts WHERE owner=p.address AND peer=?1 AND state='blocked') ORDER BY label LIMIT 60",params![me,q])?));
            }
            "profile" => {
                let bio = field(v, "bio")?.trim();
                if bio.chars().count() > 120 {
                    return Err(BAD);
                }
                self.db.execute(
                    "UPDATE people SET label=?,bio=?,listed=? WHERE address=?",
                    params![label(v)?, bio, v["listed"] == true, me],
                )?;
            }
            "request" | "accept" | "remove" | "block" | "unblock" => {
                self.change(me, peer, op).await?
            }
            "pin" => {
                self.db.execute("UPDATE contacts SET pinned=1-pinned WHERE owner=? AND peer=? AND state='connected'",params![me,peer])?;
            }
            "star" => {
                self.db.execute(
                    "UPDATE messages SET star=1-star WHERE owner=? AND row=?",
                    params![me, row],
                )?;
            }
            "read" => {
                self.db.execute(
                    "UPDATE messages SET unread=0 WHERE owner=? AND peer=? AND row<=?",
                    params![me, peer, row],
                )?;
            }
            "draft" => {
                let text = field(v, "text")?;
                if text.len() > 4096 {
                    return Err(BAD);
                }
                self.db.execute(
                    "UPDATE contacts SET draft=? WHERE owner=? AND peer=? AND state='connected'",
                    params![text, me, peer],
                )?;
                return Ok(json!({}));
            }
            "search" => {
                let q = field(v, "q")?;
                return Ok(json!(rows(&self.db,"SELECT json_object('row',row,'peer',peer,'text',body,'stamp',stamp,'star',star,'mine',origin=owner) FROM messages WHERE owner=? AND instr(lower(body),lower(?))>0 AND (?=0 OR star=1) ORDER BY row DESC LIMIT 100",params![me,q,v["star"]==true])?));
            }
            "send" => {
                if relation(&self.db, me, peer)? != "connected" {
                    return Err(DENIED);
                }
                if self.net.domain.is_some() && remote(me, peer) {
                    c.resolve(peer).await?;
                }
                let event = umi::Event {
                    id: field(v, "id")?.into(),
                    to: peer.into(),
                    text: field(v, "text")?.into(),
                };
                umi::validate_event(me, &event).map_err(|_| BAD)?;
                let t = c.enqueue(&event).await?;
                let tx = self.db.transaction()?;
                let status = if t.seq.is_some() {
                    "Pending".into()
                } else {
                    format!("{:?}", t.state)
                };
                tx.execute("INSERT OR IGNORE INTO messages(owner,peer,origin,event,body,ticket,status,seq) VALUES(?1,?2,?1,?3,?4,?5,?6,?7)",params![me,peer,event.id,event.text,t.ticket,status,t.seq])?;
                tx.execute(
                    "UPDATE contacts SET draft='' WHERE owner=? AND peer=?",
                    params![me, peer],
                )?;
                tx.commit()?;
            }
            "retry" => {
                let ticket=self.db.query_row("SELECT ticket FROM messages WHERE owner=? AND origin=owner AND row=? AND status='Uncertain'",params![me,row],|r|r.get::<_,i64>(0)).optional()?.ok_or(BAD)?;
                c.retry_ticket(ticket).await?;
                self.db.execute(
                    "UPDATE messages SET status='Queued' WHERE owner=? AND row=?",
                    params![me, row],
                )?;
            }
            _ => return Err(BAD),
        }
        self.snapshot(me, peer, v["limit"].as_i64().unwrap_or(100).clamp(1, 1000))
    }
}
