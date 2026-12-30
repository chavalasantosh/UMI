//! Launched only by scripts/test-postgres.sh against an empty, disposable cluster.
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};
use umi::{
    sdk::{Failure, Gateway, State},
    Event,
};
use uuid::Uuid;
struct Node(Child, String);
impl Node {
    fn launch(c: &mut Command) -> Self {
        let mut child = c.stdout(Stdio::piped()).spawn().unwrap();
        let address = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next()
            .expect("server failed to start")
            .unwrap();
        Self(child, address.split_once(':').unwrap().1.to_owned())
    }
}
impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
#[ignore = "isolated PostgreSQL instance required"]
async fn shared_switch() {
    assert_eq!(std::env::var("UMI_TEST_POSTGRES").unwrap(), "1");
    let dir = Temp(std::env::temp_dir().join(Uuid::new_v4().to_string()));
    std::fs::create_dir(&dir.0).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_switch"));
        c.current_dir(&dir.0)
            .env("UMI_STORAGE", "postgres")
            .env("UMI_PG_POOL_SIZE", "2")
            .env("UMI_AUDIENCE", "pg-test");
        c
    };
    let admin = |args: &[&str]| {
        let r = command().args(args).output().unwrap();
        assert!(r.status.success(), "{:?}", r.stderr);
        String::from_utf8(r.stdout).unwrap().trim().to_owned()
    };
    let start = |port: &str| Node::launch(command().arg("serve").env("UMI_NETWORK_PORT", port));
    let first = start("0");
    let second = start("0");
    assert_ne!(first.1, second.1);
    let provision = |name: &str, key: &str| {
        let public = admin(&["keygen", key]);
        admin(&["approve", name, &public]);
    };
    provision("north", "a.pk8");
    provision("south", "b.pk8");
    let extra = Uuid::new_v4().to_string();
    let primary = first.1.clone();
    let backup = second.1.clone();
    let gateway = |name: &str, key: &str, node: &Node| {
        let token = Uuid::new_v4().to_string();
        let g = Node::launch(
            Command::new(env!("CARGO_BIN_EXE_provider"))
                .current_dir(&dir.0)
                .env_remove("UMI_MEMBER_KEY")
                .env("UMI_PROVIDER", name)
                .env("UMI_SIGNING_FILE", key)
                .env("UMI_AUDIENCE", "pg-test")
                .env("UMI_PROVIDER_PORT", "0")
                .env(
                    "UMI_SWITCH_PORTS",
                    if node.1 == primary {
                        format!("{primary},{backup}")
                    } else {
                        node.1.clone()
                    },
                )
                .env(
                    "UMI_ACCOUNTS",
                    json!([["user", token], ["parallel", extra]]).to_string(),
                ),
        );
        let sdk = Gateway::local(g.1.parse().unwrap(), token).unwrap();
        (g, sdk)
    };
    let (_g1, a) = gateway("north", "a.pk8", &first);
    let (_g2, b) = gateway("south", "b.pk8", &second);
    let (_g3, alt) = gateway("north", "a.pk8", &second);
    let me = a.register().await.unwrap();
    let peer = b.register().await.unwrap();
    assert_eq!(alt.register().await.unwrap(), me);
    assert_eq!(a.providers().await.unwrap().providers.len(), 2);
    a.consent(&peer.address, true).await.unwrap();
    assert!(a.contacts().await.unwrap().is_empty());
    let invitations = b.contacts().await.unwrap();
    assert_eq!(invitations.len(), 1);
    assert_eq!(invitations[0].peer, me.address);
    assert!(!invitations[0].mutual);
    b.consent(&me.address, true).await.unwrap();
    assert!(alt.contacts().await.unwrap()[0].mutual);
    assert_eq!(alt.resolve(&peer.address).await.unwrap(), peer);
    let event = |n: &str| Event {
        id: n.into(),
        to: peer.address.clone(),
        text: "Across switches 🌍".into(),
    };
    let c = Gateway::local(_g1.1.parse().unwrap(), extra.clone()).unwrap();
    let d = Gateway::local(_g2.1.parse().unwrap(), extra.clone()).unwrap();
    let c_name = c.register().await.unwrap().address;
    let d_name = d.register().await.unwrap().address;
    c.consent(&d_name, true).await.unwrap();
    d.consent(&c_name, true).await.unwrap();
    // A separate connection deliberately holds one account row. Confirm a switch
    // request is blocked in PostgreSQL before sending on an unrelated pair.
    let (ready, held) = tokio::sync::oneshot::channel();
    let (notify, observed) = tokio::sync::oneshot::channel();
    let (release, unlock) = std::sync::mpsc::channel();
    let locked = peer.address.clone();
    let guard = tokio::task::spawn_blocking(move || {
        let env = |v| std::env::var(v).unwrap();
        let mut client = postgres::Config::new()
            .host("127.0.0.1")
            .port(env("UMI_PG_PORT").parse().unwrap())
            .dbname(&env("UMI_PG_DB"))
            .user(&env("UMI_PG_USER"))
            .password(env("UMI_PG_PASSWORD"))
            .connect(postgres::NoTls)
            .unwrap();
        let mut tx = client.transaction().unwrap();
        tx.query_one(
            "SELECT address FROM umi.accounts WHERE address=$1 FOR UPDATE",
            &[&locked],
        )
        .unwrap();
        ready.send(()).unwrap();
        for _ in 0..100 {
            if tx.query_one("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pg_backend_pid()=ANY(pg_blocking_pids(pid)))",&[]).unwrap().get::<_,bool>(0){
                notify.send(()).unwrap();
                unlock.recv_timeout(Duration::from_secs(4)).unwrap();
                tx.commit().unwrap();
                return
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Failed to observe the blocked database request")
    });
    held.await.unwrap();
    let sender = a.clone();
    let held_event = event("held");
    let pending = tokio::spawn(async move { sender.send(&held_event).await });
    observed.await.unwrap();
    let independent = Event {
        id: "parallel".into(),
        to: d_name,
        text: "unrelated".into(),
    };
    let delivered = tokio::time::timeout(Duration::from_secs(1), c.send(&independent))
        .await
        .unwrap()
        .unwrap();
    assert!(!pending.is_finished());
    assert_eq!(d.inbox().await.unwrap()[0].seq, delivered.seq);
    d.ack(delivered.seq).await.unwrap();
    release.send(()).unwrap();
    guard.await.unwrap();
    b.ack(pending.await.unwrap().unwrap().seq).await.unwrap();
    println!("Independent conversation completed on the same switch while another send was held.");
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..32 {
        let sdk = if i % 2 == 0 { a.clone() } else { alt.clone() };
        let m = event(&format!("burst-{i}"));
        tasks.spawn(async move { sdk.send(&m).await.unwrap().seq });
    }
    let mut results = Vec::new();
    while let Some(r) = tasks.join_next().await {
        results.push(r.unwrap())
    }
    results.sort();
    results.dedup();
    assert_eq!(results.len(), 32);
    let inbox = b.inbox().await.unwrap();
    assert_eq!(
        inbox.iter().map(|item| item.seq).collect::<Vec<_>>(),
        results
    );
    for item in inbox {
        b.ack(item.seq).await.unwrap();
    }
    println!("32 concurrent submissions across two switches were all visible in sequence order.");
    // Either the send loses the race and is refused, or withdrawal must cancel it.
    // There must never be a pending delivery after withdrawal completes.
    for n in 0..12 {
        let attempt = event(&format!("withdraw-{n}"));
        let (submitted, withdrawn) = tokio::join!(a.send(&attempt), b.consent(&me.address, false));
        withdrawn.unwrap();
        match submitted {
            Ok(receipt) => assert_eq!(alt.status(receipt.seq).await.unwrap(), State::Cancelled),
            Err(error) => assert_eq!(error, Failure::Rejected(403)),
        }
        assert!(b.inbox().await.unwrap().is_empty());
        let (left, right) =
            tokio::join!(a.consent(&peer.address, true), b.consent(&me.address, true));
        left.unwrap();
        right.unwrap();
    }
    println!("12 concurrent send/withdrawal races left no pending deliveries.");
    let mut live = b.live().await.unwrap();
    // A live reader on switch 2 must recover a switch 1 write without a local wakeup.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent_at = std::time::Instant::now();
    let receipt = a.send(&event("remote")).await.unwrap();
    let item = tokio::time::timeout(Duration::from_secs(8), live.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(item.seq, receipt.seq);
    println!(
        "Cross-switch wakeup and delivery took {:?}",
        sent_at.elapsed()
    );
    assert!(
        sent_at.elapsed() < Duration::from_secs(2),
        "missed cross-switch notification"
    );
    b.ack(item.seq).await.unwrap();
    assert_eq!(a.status(item.seq).await.unwrap(), State::Accepted);
    live.close().await.unwrap();
    let msg = event("retry");
    let (x, y) = tokio::join!(a.send(&msg), alt.send(&msg));
    let seq = x.unwrap().seq;
    assert_eq!(seq, y.unwrap().seq);
    assert_eq!(b.inbox().await.unwrap().len(), 1);
    let mut conflict = msg.clone();
    conflict.text = "different".into();
    assert_eq!(
        alt.send(&conflict).await.unwrap_err(),
        Failure::Rejected(409)
    );
    let port = first.1.clone();
    let mut incoming = a.live().await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(first);
    assert_eq!(a.status(seq).await.unwrap(), State::Pending);
    assert_eq!(a.send(&msg).await.unwrap().seq, seq);
    let follow = event("failover");
    let next = a.send(&follow).await.unwrap().seq;
    assert_eq!(a.send(&follow).await.unwrap().seq, next);
    assert_eq!(
        b.inbox()
            .await
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect::<Vec<_>>(),
        vec![seq, next]
    );
    b.ack(next).await.unwrap();
    let reply = b
        .send(&Event {
            id: "reply".into(),
            to: me.address.clone(),
            text: "Still here".into(),
        })
        .await
        .unwrap();
    let received = tokio::time::timeout(Duration::from_secs(8), incoming.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received.seq, reply.seq);
    a.ack(reply.seq).await.unwrap();
    assert_eq!(b.status(reply.seq).await.unwrap(), State::Accepted);
    incoming.close().await.unwrap();
    println!(
        "Original gateway survived switch loss, deduplicated retries and received a live reply."
    );
    assert_eq!(alt.status(seq).await.unwrap(), State::Pending);
    let first = start(&port);
    assert_eq!(a.resolve(&peer.address).await.unwrap(), peer);
    assert_eq!(a.send(&msg).await.unwrap().seq, seq);
    b.consent(&me.address, false).await.unwrap();
    assert_eq!(a.status(seq).await.unwrap(), State::Cancelled);
    assert_eq!(
        a.send(&event("blocked")).await.unwrap_err(),
        Failure::Rejected(403)
    );
    assert!(b.inbox().await.unwrap().is_empty());
    a.consent(&peer.address, true).await.unwrap();
    b.consent(&me.address, true).await.unwrap();
    a.resolve(&peer.address).await.unwrap();
    let ticket = a.enqueue(&event("queued")).await.unwrap();
    let mut queued = None;
    for _ in 0..60 {
        queued = a.ticket(ticket.ticket).await.unwrap().seq;
        if queued.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let queued = queued.unwrap();
    assert_eq!(b.inbox().await.unwrap()[0].seq, queued);
    provision("north", "new.pk8");
    let (_g4, new) = gateway("north", "new.pk8", &first);
    let (_g5, other_new) = gateway("north", "new.pk8", &second);
    let (left, right) = tokio::join!(new.providers(), other_new.providers());
    left.unwrap();
    right.unwrap();
    assert_eq!(new.register().await.unwrap(), me);
    let audit: serde_json::Value = serde_json::from_str(&admin(&["audit"])).unwrap();
    assert_eq!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["action"] == "activate" && v["provider"] == "north")
            .count(),
        2
    );
    println!("Concurrent requests using a replacement key produced one activation.");
    assert!(matches!(alt.providers().await, Err(Failure::Rejected(403))));
    b.retire(&peer.account_id).await.unwrap();
    assert_eq!(new.status(queued).await.unwrap(), State::Cancelled);
    assert_eq!(b.register().await.unwrap_err(), Failure::Rejected(409));
    admin(&["revoke", "north"]);
    assert!(matches!(new.providers().await, Err(Failure::Rejected(403))));
    assert!(admin(&["audit"]).contains("revoke"));
    assert!(!dir.0.join("signed.sqlite").exists());
}
