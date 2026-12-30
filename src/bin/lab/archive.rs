//! Opt-in encrypted transcripts, never used as a source of live events.
use super::history::Line;
use axum::http::StatusCode as Code;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    num::NonZeroU32,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, Code>;
const IO: Code = Code::INTERNAL_SERVER_ERROR;
const BAD: Code = Code::BAD_REQUEST;
const LOCKED: Code = Code::FORBIDDEN;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub action: String,
    id: Option<String>,
    password: Option<String>,
    replacement: Option<String>,
    days: Option<i64>,
}
fn path() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    std::env::var_os("UMI_ARCHIVE_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(base).map(|h| PathBuf::from(h).join(".umi-lab")))
        .filter(|p| p.is_absolute())
        .map(|p| p.join("archive-v1.sqlite"))
        .ok_or(IO)
}
fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| IO)?
        .as_secs() as i64)
}
fn key(pass: &str, salt: &[u8]) -> Result<LessSafeKey> {
    let mut raw = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        pass.as_bytes(),
        &mut raw,
    );
    let k = UnboundKey::new(&AES_256_GCM, &raw).map_err(|_| IO)?;
    raw.fill(0);
    Ok(LessSafeKey::new(k))
}
struct CopyRow {
    id: String,
    created: i64,
    expires: i64,
    salt: Vec<u8>,
    nonce: Vec<u8>,
    data: Vec<u8>,
}
impl CopyRow {
    fn aad(&self) -> Aad<Vec<u8>> {
        Aad::from(
            format!(
                "UMI-ARCHIVE-1|{}|{}|{}",
                self.id, self.created, self.expires
            )
            .into_bytes(),
        )
    }
    fn seal(&mut self, pass: &str) -> Result<()> {
        if pass.trim().chars().count() < 12 || pass.len() > 1024 {
            return Err(BAD);
        }
        let rng = SystemRandom::new();
        rng.fill(&mut self.salt).map_err(|_| IO)?;
        rng.fill(&mut self.nonce).map_err(|_| IO)?;
        key(pass, &self.salt)?
            .seal_in_place_append_tag(
                Nonce::try_assume_unique_for_key(&self.nonce).map_err(|_| IO)?,
                self.aad(),
                &mut self.data,
            )
            .map_err(|_| IO)
    }
    fn unlock(&mut self, pass: &str) -> Result<()> {
        if self.salt.len() != 16 || pass.len() > 1024 {
            return Err(LOCKED);
        }
        let len = key(pass, &self.salt)?
            .open_in_place(
                Nonce::try_assume_unique_for_key(&self.nonce).map_err(|_| LOCKED)?,
                self.aad(),
                &mut self.data,
            )
            .map_err(|_| LOCKED)?
            .len();
        self.data.truncate(len);
        Ok(())
    }
}
fn prepare(db: &Connection, clock: i64) -> Result<()> {
    db.execute_batch("PRAGMA secure_delete=ON; CREATE TABLE IF NOT EXISTS snapshots(id TEXT PRIMARY KEY,created INTEGER NOT NULL,expires INTEGER NOT NULL,salt BLOB NOT NULL,nonce BLOB NOT NULL,data BLOB NOT NULL);").map_err(|_|IO)?;
    db.execute("DELETE FROM snapshots WHERE expires<=?", [clock])
        .map_err(|_| IO)?;
    Ok(())
}
pub fn cleanup() -> Result<()> {
    let p = path()?;
    if p.exists() {
        prepare(&Connection::open(p).map_err(|_| IO)?, now()?)?
    }
    Ok(())
}
pub fn run(r: Request, lines: Option<[Vec<Line>; 2]>) -> Result<Value> {
    let p = path()?;
    if !p.exists() && r.action == "list" {
        return Ok(json!([]));
    }
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(p.parent().ok_or(IO)?).map_err(|_| IO)?;
    let mut db = Connection::open(p).map_err(|_| IO)?;
    handle(&mut db, r, lines, now()?)
}
fn handle(
    db: &mut Connection,
    r: Request,
    lines: Option<[Vec<Line>; 2]>,
    clock: i64,
) -> Result<Value> {
    prepare(db, clock)?;
    if r.action == "list" {
        let mut s = db
            .prepare("SELECT id,created,expires FROM snapshots ORDER BY created DESC,rowid DESC")
            .map_err(|_| IO)?;
        let items=s.query_map([],|row|Ok(json!({"id":row.get::<_,String>(0)?,"created":row.get::<_,i64>(1)?,"expires":row.get::<_,i64>(2)?}))).map_err(|_|IO)?;
        return Ok(Value::Array(
            items.collect::<rusqlite::Result<_>>().map_err(|_| IO)?,
        ));
    }
    let pass = r.password.as_deref().ok_or(BAD)?;
    if r.action == "save" {
        let days = r.days.filter(|n| matches!(n, 1 | 7 | 30 | 90)).ok_or(BAD)?;
        let history = lines.ok_or(BAD)?;
        if history.iter().all(Vec::is_empty) {
            return Err(Code::UNPROCESSABLE_ENTITY);
        }
        let mut row = CopyRow {
            id: uuid::Uuid::new_v4().to_string(),
            created: clock,
            expires: clock + days * 86400,
            salt: vec![0; 16],
            nonce: vec![0; 12],
            data: serde_json::to_vec(&history).map_err(|_| IO)?,
        };
        row.seal(pass)?;
        let n=db.execute("INSERT INTO snapshots SELECT ?,?,?,?,?,? WHERE (SELECT count(*) FROM snapshots)<100",params![row.id,row.created,row.expires,row.salt,row.nonce,row.data]).map_err(|_|IO)?;
        if n == 0 {
            return Err(Code::CONFLICT);
        }
        return Ok(json!({"id":row.id}));
    }
    let id = r.id.ok_or(BAD)?;
    let tx = db.transaction().map_err(|_| IO)?;
    let mut row = tx
        .query_row(
            "SELECT created,expires,salt,nonce,data FROM snapshots WHERE id=?",
            [&id],
            |x| {
                Ok(CopyRow {
                    id: id.clone(),
                    created: x.get(0)?,
                    expires: x.get(1)?,
                    salt: x.get(2)?,
                    nonce: x.get(3)?,
                    data: x.get(4)?,
                })
            },
        )
        .optional()
        .map_err(|_| IO)?
        .ok_or(Code::NOT_FOUND)?;
    row.unlock(pass)?;
    match r.action.as_str() {
        "open" => return serde_json::from_slice(&row.data).map_err(|_| LOCKED),
        "delete" => {
            tx.execute("DELETE FROM snapshots WHERE id=?", [id])
                .map_err(|_| IO)?;
        }
        "rotate" => {
            let next = r.replacement.as_deref().ok_or(BAD)?;
            if next == pass {
                return Err(BAD);
            }
            row.seal(next)?;
            tx.execute(
                "UPDATE snapshots SET salt=?,nonce=?,data=? WHERE id=?",
                params![row.salt, row.nonce, row.data, id],
            )
            .map_err(|_| IO)?;
        }
        _ => return Err(BAD),
    }
    tx.commit().map_err(|_| IO)?;
    Ok(json!({"ok":true}))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn req(v: Value) -> Request {
        serde_json::from_value(v).unwrap()
    }
    fn messages() -> [Vec<Line>; 2] {
        [
            vec![Line {
                mine: true,
                id: "abc".into(),
                text: "test message".into(),
                seq: Some(5),
                ticket: None,
                state: "Pending".into(),
            }],
            vec![],
        ]
    }
    fn save(db: &mut Connection) -> String {
        handle(
            db,
            req(json!({"action":"save","password":"example lab password","days":1})),
            Some(messages()),
            100,
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .into()
    }
    #[test]
    fn expiry_boundary() {
        let mut db = Connection::open_in_memory().unwrap();
        let id = save(&mut db);
        let list = || req(json!({"action":"list"}));
        assert_eq!(handle(&mut db, list(), None, 86499).unwrap()[0]["id"], id);
        assert_eq!(handle(&mut db, list(), None, 86500).unwrap(), json!([]));
    }
    #[test]
    fn refuse_invalid_settings() {
        let mut db = Connection::open_in_memory().unwrap();
        for (pass, days) in [
            ("short", 7),
            ("example lab password", 0),
            ("example lab password", 999),
        ] {
            assert_eq!(
                handle(
                    &mut db,
                    req(json!({"action":"save","password":pass,"days":days})),
                    Some(messages()),
                    100
                ),
                Err(BAD)
            );
        }
    }
    #[test]
    fn reject_wrong_password_deletion_and_modified_retention() {
        let mut db = Connection::open_in_memory().unwrap();
        let id = save(&mut db);
        assert_eq!(
            handle(
                &mut db,
                req(json!({"action":"delete","password":"wrong password","id":id})),
                None,
                100
            ),
            Err(LOCKED)
        );
        assert_eq!(
            db.execute("UPDATE snapshots SET expires=expires+1", [])
                .unwrap(),
            1
        );
        assert_eq!(
            handle(
                &mut db,
                req(json!({"action":"open","password":"example lab password","id":id})),
                None,
                100
            ),
            Err(LOCKED)
        );
    }
}
