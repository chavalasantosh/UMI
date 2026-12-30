//! Local queue shared by signed gateways. Each implementation owns its transport and credentials.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
pub trait Provider: Send + Sync + 'static {
    fn queue(&self) -> Option<&Queue>;
    fn account(&self, h: &HeaderMap) -> Result<String, StatusCode>;
    fn dispatch(
        &self,
        sender: &str,
        version: &str,
        event: &Event,
    ) -> impl std::future::Future<Output = Reply> + Send;
}
use crate::{validate_event, Event};
use axum::extract::Path;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use std::sync::Mutex;
pub type Reply = Result<Json<Value>, StatusCode>;
type DbResult<T> = rusqlite::Result<T>;
pub struct Queue(Mutex<Connection>);
struct Job {
    ticket: i64,
    sender: String,
    version: String,
    event: Event,
    attempt: i64,
}

impl Queue {
    pub fn open(name: &str, audience: &str) -> DbResult<Self> {
        let db = Connection::open(format!("outbox-{name}-{audience}.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL;
 PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS scope(id INTEGER PRIMARY KEY CHECK(id=1),provider TEXT,audience TEXT);
 CREATE TABLE IF NOT EXISTS routes(sender TEXT,target TEXT,version TEXT NOT NULL,PRIMARY KEY(sender,target));
 CREATE TABLE IF NOT EXISTS jobs(ticket INTEGER PRIMARY KEY AUTOINCREMENT,sender TEXT NOT NULL,target TEXT NOT NULL,
 event_id TEXT NOT NULL,body TEXT NOT NULL,version TEXT NOT NULL,queue_state TEXT NOT NULL DEFAULT 'queued',
 attempts INTEGER NOT NULL DEFAULT 0,due INTEGER NOT NULL DEFAULT 0,seq INTEGER,UNIQUE(sender,event_id));
 CREATE INDEX IF NOT EXISTS waiting ON jobs(sender,target,ticket) WHERE queue_state='queued';")?;
        db.execute(
            "INSERT OR IGNORE INTO scope VALUES(1,?,?)",
            params![name, audience],
        )?;
        db.query_row(
            "SELECT 1 FROM scope WHERE provider=? AND audience=?",
            params![name, audience],
            |_| Ok(()),
        )?;
        Ok(Self(Mutex::new(db)))
    }
    fn lock(&self) -> DbResult<std::sync::MutexGuard<'_, Connection>> {
        self.0.lock().map_err(|_| rusqlite::Error::InvalidQuery)
    }
    pub fn observe(&self, me: &str, path: &str, body: &[u8], reply: &Value) -> DbResult<()> {
        let mut db = self.lock()?;
        match path {
            "/v1/accounts/resolve" => {
                if let (Some(peer), Some(version)) =
                    (reply["address"].as_str(), reply["route_version"].as_str())
                {
                    db.execute(
                        "INSERT OR REPLACE INTO routes VALUES(?,?,?)",
                        params![me, peer, version],
                    )?;
                }
            }
            "/v1/consent" | "/v1/accounts/retire" => {
                let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let peer = if path == "/v1/accounts/retire" {
                    None
                } else if v["allow"] == false {
                    v["peer"].as_str()
                } else {
                    return Ok(());
                };
                let tx = db.transaction()?;
                tx.execute(
                    "DELETE FROM routes WHERE sender=?1 AND (?2 IS NULL OR target=?2)",
                    params![me, peer],
                )?;
                tx.execute("UPDATE jobs SET queue_state='cancelled' WHERE sender=?1 AND (?2 IS NULL OR target=?2) AND queue_state IN ('queued','uncertain')",params![me,peer])?;
                tx.commit()?;
            }
            _ => {}
        }
        Ok(())
    }
    fn status(db: &Connection, me: &str, ticket: i64) -> DbResult<Option<Value>> {
        db.query_row("SELECT queue_state,seq,attempts FROM jobs WHERE ticket=? AND sender=?",params![ticket,me],|r|Ok(json!({"ticket":ticket,"state":r.get::<_,String>(0)?,"seq":r.get::<_,Option<i64>>(1)?,"attempts":r.get::<_,i64>(2)?}))).optional()
    }
    fn enqueue(&self, me: &str, event: Event) -> Reply {
        validate_event(me, &event).map_err(|_| StatusCode::BAD_REQUEST)?;
        let mut db = self.lock().map_err(internal)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(internal)?;
        let prior = tx
            .query_row(
                "SELECT ticket,target,body FROM jobs WHERE sender=? AND event_id=?",
                params![me, event.id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(internal)?;
        let ticket = if let Some((id, to, text)) = prior {
            if to != event.to || text != event.text {
                return Err(StatusCode::CONFLICT);
            }
            id
        } else {
            let depth: i64 = tx
                .query_row(
                    "SELECT count(*) FROM jobs WHERE sender=? AND queue_state='queued'",
                    [me],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if depth >= 1000 {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            let n=tx.execute("INSERT INTO jobs(sender,target,event_id,body,version) SELECT sender,target,?,?,version FROM routes WHERE sender=? AND target=?",params![event.id,event.text,me,event.to]).map_err(internal)?;
            if n == 0 {
                return Err(StatusCode::FORBIDDEN);
            }
            tx.last_insert_rowid()
        };
        let result = Self::status(&tx, me, ticket)
            .map_err(internal)?
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        tx.commit().map_err(internal)?;
        Ok(Json(result))
    }
    fn retry(&self, me: &str, ticket: i64) -> Reply {
        let mut db = self.lock().map_err(internal)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(internal)?;
        let current = Self::status(&tx, me, ticket)
            .map_err(internal)?
            .ok_or(StatusCode::NOT_FOUND)?;
        if current["state"] != "uncertain" {
            return Err(StatusCode::CONFLICT);
        }
        let n=tx.execute("UPDATE jobs SET queue_state='queued',attempts=0,due=0 WHERE ticket=? AND EXISTS(
 SELECT 1 FROM routes r WHERE r.sender=jobs.sender AND r.target=jobs.target AND r.version=jobs.version)
 AND (SELECT count(*) FROM jobs WHERE sender=? AND queue_state='queued')<1000",params![ticket,me]).map_err(internal)?;
        if n == 0 {
            return Err(StatusCode::CONFLICT);
        }
        let result = Self::status(&tx, me, ticket)
            .map_err(internal)?
            .ok_or(StatusCode::NOT_FOUND)?;
        tx.commit().map_err(internal)?;
        Ok(Json(result))
    }
    fn claim(&self) -> DbResult<Option<Job>> {
        // A lease is longer than the HTTP deadline. A crashed worker can be replaced.
        self.lock()?
            .query_row(
                "UPDATE jobs SET due=unixepoch()+10,attempts=attempts+1
 WHERE ticket=(SELECT j.ticket FROM jobs j WHERE j.queue_state='queued' AND j.due<=unixepoch()
 AND NOT EXISTS(SELECT 1 FROM jobs older WHERE older.sender=j.sender AND older.target=j.target
 AND older.queue_state='queued' AND older.ticket<j.ticket) ORDER BY j.due,j.ticket LIMIT 1)
 RETURNING ticket,sender,target,event_id,body,version,attempts",
                [],
                |r| {
                    Ok(Job {
                        ticket: r.get(0)?,
                        sender: r.get(1)?,
                        version: r.get(5)?,
                        attempt: r.get(6)?,
                        event: Event {
                            to: r.get(2)?,
                            id: r.get(3)?,
                            text: r.get(4)?,
                        },
                    })
                },
            )
            .optional()
    }
    fn finish(&self, j: &Job, result: Reply) -> DbResult<()> {
        let (state, seq) = match result {
            Ok(Json(v)) if v["seq"].as_i64().is_some_and(|x| x > 0) => {
                ("submitted", v["seq"].as_i64())
            }
            Err(e) if e.is_client_error() && !matches!(e.as_u16(), 408 | 425 | 429) => {
                ("rejected", None)
            }
            _ if j.attempt >= 12 => ("uncertain", None),
            _ => ("queued", None),
        };
        let delay = 1i64 << ((j.attempt - 1).clamp(0, 5));
        self.lock()?.execute("UPDATE jobs SET queue_state=?,seq=?,due=unixepoch()+? WHERE ticket=? AND queue_state='queued' AND attempts=?",params![state,seq,delay,j.ticket,j.attempt])?;
        Ok(())
    }
}
fn internal(_: rusqlite::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}
pub async fn enqueue<G: Provider>(
    State(p): State<Arc<G>>,
    h: HeaderMap,
    Json(event): Json<Event>,
) -> Reply {
    let me = p.account(&h)?;
    tokio::task::spawn_blocking(move || {
        p.queue()
            .ok_or(StatusCode::NOT_IMPLEMENTED)?
            .enqueue(&me, event)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}
pub async fn retry<G: Provider>(
    State(p): State<Arc<G>>,
    h: HeaderMap,
    Path(ticket): Path<i64>,
) -> Reply {
    let me = p.account(&h)?;
    tokio::task::spawn_blocking(move || {
        p.queue()
            .ok_or(StatusCode::NOT_IMPLEMENTED)?
            .retry(&me, ticket)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}
pub async fn status<G: Provider>(
    State(p): State<Arc<G>>,
    h: HeaderMap,
    Path(ticket): Path<i64>,
) -> Reply {
    let me = p.account(&h)?;
    tokio::task::spawn_blocking(move || {
        let db = p
            .queue()
            .ok_or(StatusCode::NOT_IMPLEMENTED)?
            .lock()
            .map_err(internal)?;
        Queue::status(&db, &me, ticket)
            .map_err(internal)?
            .map(Json)
            .ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}
pub async fn work<G: Provider>(p: Arc<G>, q: Arc<Queue>) {
    loop {
        let reader = q.clone();
        let job = tokio::task::spawn_blocking(move || reader.claim()).await;
        let j = match job {
            Ok(Ok(Some(j))) => j,
            Ok(Ok(None)) => {
                tokio::time::sleep(Duration::from_millis(180)).await;
                continue;
            }
            _ => {
                eprintln!("Queue unavailable");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let result = p.dispatch(&j.sender, &j.version, &j.event).await;
        let writer = q.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || writer.finish(&j, result)).await,
            Ok(Ok(()))
        ) {
            eprintln!("Cannot store queue receipt")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = "alice@p";
    fn setup() -> (Queue, std::path::PathBuf) {
        let name = uuid::Uuid::new_v4().to_string();
        let q = Queue::open(&name, "test").unwrap();
        q.observe(
            S,
            "/v1/accounts/resolve",
            b"",
            &json!({"address":"bob@q","route_version":"old"}),
        )
        .unwrap();
        let event = Event {
            id: "one".into(),
            to: "bob@q".into(),
            text: "test".into(),
        };
        let _ = q.enqueue(S, event).unwrap();
        (q, format!("outbox-{name}-test.sqlite").into())
    }
    #[test]
    fn lease_expiry_and_late_result() {
        let (q, path) = setup();
        let first = q.claim().unwrap().unwrap();
        assert!(q.claim().unwrap().is_none());
        q.lock()
            .unwrap()
            .execute("UPDATE jobs SET due=0", [])
            .unwrap();
        let second = q.claim().unwrap().unwrap();
        assert_eq!(first.ticket, second.ticket);
        q.finish(&first, Err(StatusCode::FORBIDDEN)).unwrap();
        q.finish(&second, Ok(Json(json!({"seq":42})))).unwrap();
        let result = Queue::status(&q.lock().unwrap(), S, first.ticket)
            .unwrap()
            .unwrap();
        assert_eq!(result["seq"], 42);
        assert_eq!(result["state"], "submitted");
        drop(q);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn bounded_retry_and_cancel() {
        let (q, path) = setup();
        for _ in 0..12 {
            q.lock()
                .unwrap()
                .execute("UPDATE jobs SET due=0", [])
                .unwrap();
            let j = q.claim().unwrap().unwrap();
            q.finish(&j, Err(StatusCode::SERVICE_UNAVAILABLE)).unwrap();
        }
        assert_eq!(
            Queue::status(&q.lock().unwrap(), S, 1).unwrap().unwrap()["state"],
            "uncertain"
        );
        assert_eq!(q.retry("another@p", 1).unwrap_err(), StatusCode::NOT_FOUND);
        assert_eq!(q.retry(S, 1).unwrap().0["state"], "queued");
        let job = q.claim().unwrap().unwrap();
        q.observe(
            S,
            "/v1/consent",
            br#"{"peer":"bob@q","allow":false}"#,
            &Value::Null,
        )
        .unwrap();
        q.finish(&job, Ok(Json(json!({"seq":99})))).unwrap();
        assert_eq!(
            Queue::status(&q.lock().unwrap(), S, 1).unwrap().unwrap()["state"],
            "cancelled"
        );
        assert_eq!(q.retry(S, 1).unwrap_err(), StatusCode::CONFLICT);
        drop(q);
        std::fs::remove_file(path).unwrap();
    }
}
