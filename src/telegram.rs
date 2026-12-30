// Telegram is a linked client for Harbor. Never log request URLs or raw errors.
use super::*;

pub async fn link(State(p): State<App>, h: HeaderMap) -> Api {
    auth(&h, &p.login)?;
    let db = p.lock()?;
    if route(&db)?.1.is_empty() {
        return Err(Status::FORBIDDEN);
    }
    let code = random();
    let n = db
        .execute(
            "UPDATE telegram SET code=?,expires=unixepoch()+300 WHERE chat IS NULL",
            [&code],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(Status::CONFLICT);
    }
    Ok(Json(json!({"command":format!("/start {code}")})))
}
pub async fn unlink(State(p): State<App>, h: HeaderMap) -> Api {
    auth(&h, &p.login)?;
    p.lock()?
        .execute("UPDATE telegram SET chat=NULL,code=NULL", [])
        .map_err(err)?;
    Ok(Json(json!({"linked":false})))
}

fn process(db: &mut Connection, me: &str, u: &Value) -> rusqlite::Result<()> {
    let Some(id) = u["update_id"].as_i64().filter(|v| *v >= 0 && *v < i64::MAX) else {
        return Ok(());
    };
    let tx = db.transaction()?;
    if tx.execute(
        "UPDATE telegram SET cursor=? WHERE cursor<=?",
        params![id + 1, id],
    )? == 0
    {
        return Ok(());
    }
    let m = &u["message"];
    if let (Some(chat), Some(text)) = (m["chat"]["id"].as_i64(), m["text"].as_str()) {
        if chat > 0
            && m["chat"]["type"] == "private"
            && m["from"]["id"] == chat
            && m["from"]["is_bot"] == false
            && m.get("forward_origin").is_none()
        {
            if let Some(code) = text.strip_prefix("/start ") {
                tx.execute("UPDATE telegram SET chat=?,code=NULL WHERE chat IS NULL AND code=? AND expires>unixepoch() AND EXISTS(SELECT 1 FROM route WHERE outgoing!='')",params![chat,code])?;
            } else if text == "/unlink" {
                tx.execute(
                    "UPDATE telegram SET chat=NULL,code=NULL WHERE chat=?",
                    [chat],
                )?;
            } else if !text.starts_with('/') && !text.trim().is_empty() && text.len() <= 4096 {
                tx.execute("INSERT INTO messages(sender,id,body,state) SELECT ?,?,?, 'queued' FROM telegram,route WHERE chat=? AND outgoing!='' ON CONFLICT(sender,id) DO NOTHING",params![me,format!("tg-{chat}-{id}"),text,chat])?;
            }
        }
    }
    tx.commit()
}

struct Bot {
    client: reqwest::Client,
    url: String,
}
impl Bot {
    async fn call(&self, method: &str, body: Value) -> Result<Value, u64> {
        let r = self
            .client
            .post(format!("{}/{method}", self.url))
            .json(&body)
            .send()
            .await
            .map_err(|_| 5u64)?;
        let data = r.json::<Value>().await.map_err(|_| 5u64)?;
        if data["ok"] == true {
            return Ok(data["result"].clone());
        }
        match data["error_code"].as_u64() {
            Some(403) if method == "sendMessage" => Err(0),
            _ => Err(data["parameters"]["retry_after"]
                .as_u64()
                .unwrap_or(5)
                .clamp(1, 86400)),
        }
    }
}
async fn poll(p: &Provider, bot: &Bot) -> Result<(), u64> {
    let cursor = p
        .lock()
        .map_err(|_| 5u64)?
        .query_row("SELECT cursor FROM telegram", [], |r| r.get::<_, i64>(0))
        .map_err(|_| 5u64)?;
    let result = bot
        .call(
            "getUpdates",
            json!({"offset":cursor,"timeout":20,"allowed_updates":["message"]}),
        )
        .await?;
    for u in result.as_array().ok_or(5u64)? {
        let mut db = p.lock().map_err(|_| 5u64)?;
        process(&mut db, p.me, u).map_err(|_| 5u64)?;
    }
    Ok(())
}
async fn send(p: &Provider, bot: &Bot) -> rusqlite::Result<()> {
    let row=p.db.lock().unwrap().query_row(
 "SELECT seq,chat,body,retry_at<=unixepoch(),attempts FROM tg_queue JOIN messages USING(seq) ORDER BY seq LIMIT 1",[],
 |r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,r.get::<_,u32>(4)?))).optional()?;
    let Some((seq, chat, text, true, attempts)) = row else {
        return Ok(());
    };
    let response = bot
        .call(
            "sendMessage",
            json!({"chat_id":chat,"text":text,"link_preview_options":{"is_disabled":true}}),
        )
        .await;
    let db = p.db.lock().unwrap();
    match response {
        Ok(_) => {
            db.execute("DELETE FROM tg_queue WHERE seq=?", [seq])?;
        }
        Err(0) => {
            db.execute("UPDATE telegram SET chat=NULL,code=NULL WHERE chat=? AND EXISTS(SELECT 1 FROM tg_queue WHERE seq=?)",params![chat,seq])?;
        }
        Err(delay) => {
            db.execute(
                "UPDATE tg_queue SET attempts=attempts+1,retry_at=unixepoch()+? WHERE seq=?",
                params![delay.max(1 << attempts.min(8)), seq],
            )?;
        }
    }
    Ok(())
}

pub async fn start(p: App, token: String) -> Result<(), &'static str> {
    let (id, secret) = token
        .split_once(':')
        .ok_or("Invalid Telegram configuration")?;
    let id = id.parse::<i64>().map_err(|_| "Invalid bot id")?;
    if id <= 0
        || secret.is_empty()
        || !secret
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err("Invalid bot token format");
    }
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(32))
        .build()
        .map_err(|_| "Failed to initialize HTTPS")?;
    let bot = Arc::new(Bot {
        client,
        url: format!("https://api.telegram.org/bot{token}"),
    });
    if bot
        .call("getMe", json!({}))
        .await
        .map_err(|_| "Telegram unavailable or invalid token")?["id"]
        != id
    {
        return Err("Unexpected bot identity");
    }
    if bot
        .call("getWebhookInfo", json!({}))
        .await
        .map_err(|_| "Webhook check failed")?["url"]
        != ""
    {
        return Err("Use a dedicated bot without an active webhook");
    }
    let n = p
        .lock()
        .map_err(|_| "DB unavailable")?
        .execute(
            "UPDATE telegram SET bot=? WHERE bot IS NULL OR bot=?",
            params![id, id],
        )
        .map_err(|_| "Bot identity check failed")?;
    if n != 1 {
        return Err("Database belongs to a different bot");
    }
    let reader = p.clone();
    let api = bot.clone();
    tokio::spawn(async move {
        loop {
            if let Err(delay) = poll(&reader, &api).await {
                eprintln!("Telegram polling delayed");
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
        }
    });
    tokio::spawn(async move {
        loop {
            if send(&p, &bot).await.is_err() {
                eprintln!("Telegram outbox unavailable")
            }
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn provider() -> Provider {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        db.execute_batch("UPDATE route SET incoming='in',outgoing='out'; UPDATE telegram SET code='once',expires=unixepoch()+300;").unwrap();
        Provider {
            telegram_enabled: true,
            me: "sanju@harbor",
            peer: "santosh@orbit",
            login: "owner".into(),
            http: reqwest::Client::new(),
            db: Mutex::new(db),
            base: String::new(),
        }
    }
    fn update(id: i64, user: i64, text: &str) -> Value {
        json!({"update_id":id,"message":{"from":{"id":user,"is_bot":false},"chat":{"id":user,"type":"private"},"text":text}})
    }
    fn count(db: &Connection, sql: &str) -> i64 {
        db.query_row(sql, [], |r| r.get(0)).unwrap()
    }
    #[test]
    fn authorization_replay_and_unlink() {
        let p = provider();
        let mut db = p.lock().unwrap();
        let mut group = update(1, 42, "/start once");
        group["message"]["chat"]["type"] = json!("group");
        process(&mut db, p.me, &group).unwrap();
        process(&mut db, p.me, &update(2, 99, "/start wrong")).unwrap();
        assert_eq!(count(&db, "SELECT count(chat) FROM telegram"), 0);
        for u in [
            update(3, 42, "/start once"),
            update(4, 99, "/start once"),
            update(5, 99, "spam"),
            update(6, 42, "Hello"),
            update(6, 42, "Hello"),
        ] {
            process(&mut db, p.me, &u).unwrap();
        }
        assert_eq!(count(&db, "SELECT count(*) FROM messages"), 1);
        assert_eq!(count(&db, "SELECT chat FROM telegram"), 42);
        db.execute_batch(
            "INSERT INTO messages(sender,id,body,state) VALUES('peer','abc','Hi','received')",
        )
        .unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM tg_queue"), 1);
        process(&mut db, p.me, &update(7, 42, "/unlink")).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM tg_queue"), 0);
        assert_eq!(
            count(&db, "SELECT count(*) FROM messages WHERE state='cancelled'"),
            1
        );
        assert_eq!(count(&db, "SELECT cursor FROM telegram"), 8);
    }
    #[tokio::test]
    async fn api_roundtrip_and_backoff() {
        let p = provider();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bot = Bot {
            url: format!("http://{}", listener.local_addr().unwrap()),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        let app=Router::new().route("/getUpdates",post(|Json(v):Json<Value>|async move{
 assert_eq!(v["offset"],0);
 Json(json!({"ok":true,"result":[update(2,42,"/start once"),update(3,42,"hello")]}))
 })).route("/sendMessage",post(|Json(v):Json<Value>|async move{
 assert_eq!(v["chat_id"],42);
 if v["text"]=="retry"{Json(json!({"ok":false,"error_code":429,"parameters":{"retry_after":45}}))}
 else{assert_eq!(v["text"],"reply");Json(json!({"ok":true,"result":{"message_id":23}}))}
 }));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        poll(&p, &bot).await.unwrap();
        {
            let db = p.lock().unwrap();
            assert_eq!(
                count(
                    &db,
                    "SELECT count(*) FROM messages WHERE state='queued' AND body='hello'"
                ),
                1
            );
            db.execute_batch("INSERT INTO messages(sender,id,body,state) VALUES('peer','abc','reply','received'),('peer','def','retry','received')").unwrap();
        }
        send(&p, &bot).await.unwrap();
        send(&p, &bot).await.unwrap();
        let db = p.lock().unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM tg_queue"), 1);
        assert!(count(&db, "SELECT retry_at-unixepoch() FROM tg_queue") >= 43);
        task.abort();
    }
}
