// A remote contact is never a local login. Only an address crosses this boundary.
fn remote(me: &str, peer: &str) -> bool {
    umi::address(peer)
        && peer.split_once('@').is_some_and(|(user, d)| {
            (2..=28).contains(&user.len())
                && network::DOMAINS.contains(&d)
                && me.split_once('@').is_some_and(|(_, mine)| mine != d)
        })
}
impl Core {
    fn finish_remote(&mut self, me: &str, peer: &str, state: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        set_relation(&tx, me, peer, state)?;
        tx.execute(
            "DELETE FROM interrupted WHERE owner=? AND peer=?",
            params![me, peer],
        )?;
        tx.commit()?;
        Ok(())
    }
    // If a network call or process dies before committing the local change, withdraw
    // consent on recovery. Never replay an old approval over a newer revocation.
    async fn recover(&mut self, me: &str, c: &Gateway) -> Result<()> {
        let jobs = rows(
            &self.db,
            "SELECT json_object('peer',peer,'fallback',fallback) FROM interrupted WHERE owner=?",
            [me],
        )?;
        for j in jobs {
            let peer = field(&j, "peer")?;
            c.consent(peer, false).await?;
            self.finish_remote(me, peer, field(&j, "fallback")?)?;
        }
        Ok(())
    }
    async fn remote_change(&mut self, me: &str, peer: &str, op: &str) -> Result<()> {
        let c = self.net.client(me)?;
        let old = relation(&self.db, me, peer)?;
        let next = match (op, old.as_str()) {
            ("request", "" | "closed") => "outgoing",
            ("accept", "incoming") => "connected",
            ("remove", "connected" | "incoming" | "outgoing") => "closed",
            ("block", "connected" | "incoming" | "outgoing" | "closed") => "blocked",
            ("unblock", "blocked") => "closed",
            _ => return Err(DENIED),
        };
        let fallback = if old == "blocked" || next == "blocked" {
            "blocked"
        } else {
            "closed"
        };
        self.db.execute(
            "INSERT INTO interrupted VALUES(?,?,?)",
            params![me, peer, fallback],
        )?;
        c.consent(peer, matches!(next, "outgoing" | "connected"))
            .await?;
        if next == "connected" {
            c.resolve(peer).await?;
        }
        self.finish_remote(me, peer, next)
    }
    async fn reconcile(&mut self, me: &str, c: &Gateway) -> Result<()> {
        let list = c.contacts().await?;
        let mut present = std::collections::HashSet::new();
        for item in list {
            let peer = &item.peer;
            if !remote(me, peer) {
                continue;
            }
            present.insert(peer.clone());
            let old = relation(&self.db, me, peer)?;
            if old == "blocked" {
                c.consent(peer, false).await?;
                continue;
            }
            let next = if item.mutual { "connected" } else { "incoming" };
            if next == old {
                continue;
            }
            if item.mutual {
                if !matches!(old.as_str(), "outgoing" | "incoming") {
                    c.consent(peer, false).await?;
                    continue;
                }
                c.resolve(peer).await?;
            }
            set_relation(&self.db, me, peer, next)?;
        }
        let prior=rows(&self.db,"SELECT json_object('peer',peer) FROM contacts WHERE owner=? AND state IN ('incoming','connected')",[me])?;
        for item in prior {
            let peer = field(&item, "peer")?;
            if remote(me, peer) && !present.contains(peer) {
                set_relation(&self.db, me, peer, "closed")?;
            }
        }
        Ok(())
    }
}
