//! Authenticated, receive-only WebSockets. Only the regular HTTP ack consumes a delivery.
use super::*;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use tokio::time::{timeout, Instant};

pub(super) async fn upgrade(
    State(p): State<Arc<Gateway>>,
    headers: HeaderMap,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let user = account(&p, &headers)?.clone();
    if uri.query().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if p.queue.is_none() {
        return Err(StatusCode::NOT_IMPLEMENTED);
    }
    let _ = send(
        &p,
        &user,
        Method::POST,
        "/v1/accounts/resolve",
        Bytes::from(serde_json::json!({"peer":user}).to_string()),
    )
    .await?;
    Ok(ws
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |socket| stream(socket, p, user)))
}

async fn write(socket: &mut WebSocket, msg: Message) -> bool {
    matches!(
        timeout(Duration::from_secs(5), socket.send(msg)).await,
        Ok(Ok(()))
    )
}
async fn stream(mut socket: WebSocket, p: Arc<Gateway>, user: String) {
    let mut after = 0i64;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
    heartbeat.tick().await;
    let mut heard = Instant::now();
    let mut backoff = 0u64;
    loop {
        let path = format!("/v1/wait/{after}");
        let delay = backoff;
        let fetch = async {
            if delay > 0 {
                tokio::time::sleep(Duration::from_secs(delay)).await;
            }
            send(&p, &user, Method::GET, &path, Bytes::new()).await
        };
        tokio::pin!(fetch);
        let response = loop {
            tokio::select! {
            result=&mut fetch=>break result,
            _=heartbeat.tick()=>{
            if heard.elapsed()>Duration::from_secs(50)||!write(&mut socket,Message::Ping(Bytes::new())).await{return}
            }
            frame=socket.recv()=>match frame{
            Some(Ok(Message::Pong(_)|Message::Ping(_)))=>heard=Instant::now(),
            _=>return
            }
            }
        };
        let page = match response {
            Ok(Json(v)) => v,
            Err(e) if e.is_server_error() || e == StatusCode::TOO_MANY_REQUESTS => {
                backoff = if backoff == 0 {
                    1
                } else {
                    (backoff * 2).min(8)
                };
                continue;
            }
            Err(_) => {
                let _ = write(&mut socket, Message::Close(None)).await;
                return;
            }
        };
        backoff = 0;
        let Some(rows) = page.as_array() else { return };
        for row in rows {
            let Some(seq) = row["seq"].as_i64() else {
                return;
            };
            if row["to"] != user || seq <= after {
                return;
            }
            if !write(&mut socket, Message::Text(row.to_string().into())).await {
                return;
            }
            after = seq;
        }
    }
}
