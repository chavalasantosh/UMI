#[path = "../src/bin/lab/setup.rs"]
mod setup;
use setup::*;
use umi::{
    sdk::{Failure, State},
    Event,
};
const ORBIT: &str = env!("CARGO_BIN_EXE_provider");
const HARBOR: &str = env!("CARGO_BIN_EXE_harbor");

#[tokio::test]
async fn two_implementations() {
    exercise(ORBIT, HARBOR).await
}
#[tokio::test]
async fn swapped_implementations() {
    exercise(HARBOR, ORBIT).await
}

async fn exercise(first: &str, second: &str) {
    let (mut lab, a) = Lab::launch(
        env!("CARGO_BIN_EXE_switch").as_ref(),
        first.as_ref(),
        second.as_ref(),
    );
    let (b, c) = lab.start_harbor();
    a.register().await.unwrap();
    b.register().await.unwrap();
    c.register().await.unwrap();
    let msg = Event {
        id: "first".into(),
        to: B.into(),
        text: "నమస్తే 🌏".into(),
    };
    let reply = Event {
        id: "reverse".into(),
        to: A.into(),
        text: "こんにちは!".into(),
    };
    a.consent(B, true).await.unwrap();
    assert_eq!(a.send(&msg).await.unwrap_err(), Failure::Rejected(403));
    assert_eq!(b.send(&reply).await.unwrap_err(), Failure::Rejected(403));
    b.consent(A, true).await.unwrap();
    lab.stop_harbor();
    assert!(lab.active().is_none());
    assert_eq!(b.inbox().await.unwrap_err(), Failure::Transport);
    let seq = a.send(&msg).await.unwrap().seq;
    assert_eq!(a.send(&msg).await.unwrap().seq, seq);
    let (b, c) = lab.start_harbor();
    assert!(c.inbox().await.unwrap().is_empty());
    assert_eq!(c.ack(seq).await, Err(Failure::Rejected(403)));
    let rows = b.inbox().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].from, A);
    assert_eq!(rows[0].seq, seq);
    assert_eq!(rows[0].event.text, msg.text);
    // Crash after reading, before acknowledgement. The same sequence must be delivered again.
    let (b, _) = lab.start_harbor();
    assert_eq!(b.inbox().await.unwrap()[0].seq, seq);
    b.ack(seq).await.unwrap();
    assert_eq!(a.status(seq).await.unwrap(), State::Accepted);
    let sent = b.send(&reply).await.unwrap();
    let (b, c) = lab.start_harbor();
    assert!(b.inbox().await.unwrap().is_empty());
    assert_eq!(b.send(&reply).await.unwrap(), sent);
    assert_eq!(
        b.send(&Event {
            text: "changed".into(),
            ..reply.clone()
        })
        .await
        .unwrap_err(),
        Failure::Rejected(409)
    );
    assert_eq!(c.status(sent.seq).await, Err(Failure::Rejected(403)));
    let rows = a.inbox().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].event.text, reply.text);
    assert_eq!(rows[0].from, B);
    a.ack(sent.seq).await.unwrap();
    assert_eq!(b.status(sent.seq).await.unwrap(), State::Accepted);
    let queued = b
        .send(&Event {
            id: "cancel".into(),
            ..reply.clone()
        })
        .await
        .unwrap()
        .seq;
    b.consent(A, false).await.unwrap();
    assert_eq!(b.status(queued).await.unwrap(), State::Cancelled);
    assert!(a.inbox().await.unwrap().is_empty());
    assert_eq!(
        b.send(&Event {
            id: "blocked".into(),
            ..reply
        })
        .await
        .unwrap_err(),
        Failure::Rejected(403)
    );
    lab.admin(&["revoke", "harbor"]);
    assert_eq!(b.inbox().await.unwrap_err(), Failure::Rejected(403));
}

// A relay forwards an actual message but never returns the receipt to the
// client. Disconnect only after the upstream service confirms storage.
#[tokio::test]
async fn lost_response_then_sender_restart() {
    use axum::{routing::post, Json, Router};
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };
    let (mut lab, a) = Lab::launch(
        env!("CARGO_BIN_EXE_switch").as_ref(),
        ORBIT.as_ref(),
        HARBOR.as_ref(),
    );
    let (b, _) = lab.start_harbor();
    a.register().await.unwrap();
    b.register().await.unwrap();
    a.consent(B, true).await.unwrap();
    b.consent(A, true).await.unwrap();
    let msg = Event {
        id: "uncertain".into(),
        to: A.into(),
        text: "Retry after connection loss".into(),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let signal = Arc::new(Mutex::new(Some(tx)));
    let relay = Router::new().route(
        "/v1/send",
        post(move |Json(event): Json<Event>| {
            let sender = b.clone();
            let notify = signal.clone();
            async move {
                let ack = sender.send(&event).await.unwrap();
                notify
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap()
                    .send(ack.seq)
                    .unwrap();
                std::future::pending::<()>().await
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let client = umi::sdk::Gateway::local(
        listener.local_addr().unwrap().port(),
        uuid::Uuid::new_v4().to_string(),
    )
    .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, relay).await.unwrap() });
    let copy = msg.clone();
    let attempt = tokio::spawn(async move { client.send(&copy).await });
    let committed = tokio::time::timeout(Duration::from_secs(6), rx)
        .await
        .unwrap()
        .unwrap();
    attempt.abort();
    assert!(attempt.await.unwrap_err().is_cancelled());
    server.abort();
    let (restarted, _) = lab.start_harbor();
    let retry = restarted.send(&msg).await.unwrap();
    assert_eq!(retry.seq, committed);
    let inbox = a.inbox().await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].seq, committed);
    a.ack(committed).await.unwrap();
    assert_eq!(restarted.status(committed).await.unwrap(), State::Accepted);
}
