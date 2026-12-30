use serde_json::{json, Value};
use std::time::Duration;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};
struct Service(Child, std::path::PathBuf);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}
async fn request(url: &str, key: &str, path: &str, data: Value, status: u16) -> Value {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{url}/v1/{path}");
    let r = if data.is_null() {
        client.get(url)
    } else {
        client.post(url).json(&data)
    };
    let res = r.bearer_auth(key).send().await.unwrap();
    assert_eq!(res.status().as_u16(), status, "{path}");
    if status == 200 {
        res.json().await.unwrap()
    } else {
        Value::Null
    }
}
#[tokio::test]
async fn all_six_directions_and_isolation() {
    let entries =
        ["a@orbit", "b@harbor", "c@river"].map(|name| (name, uuid::Uuid::new_v4().to_string()));
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let mut svc = Service(
        Command::new(env!("CARGO_BIN_EXE_network"))
            .current_dir(&dir)
            .env("UMI_ENDPOINTS", json!(entries).to_string())
            .env_remove("UMI_SWITCH_PORTS")
            .env("UMI_NETWORK_PORT", "0")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
        dir,
    );
    let url = BufReader::new(svc.0.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    request(&url, "invalid", "inbox", Value::Null, 401).await;
    for (a, k) in &entries {
        for (b, l) in &entries {
            if a == b {
                continue;
            }
            let (_, other) = entries.iter().find(|(n, _)| n != a && n != b).unwrap();
            let payload =
                json!({"id":format!("to-{}",b.chars().next().unwrap()),"to":b,"text":"Hello"});
            request(&url, k, "consent", json!({"peer":b,"allow":true}), 200).await;
            request(&url, k, "send", payload.clone(), 403).await;
            request(&url, l, "consent", json!({"peer":a,"allow":true}), 200).await;
            let mut forged = payload.clone();
            forged["from"] = json!(b);
            request(&url, k, "send", forged, 400).await;
            let receipt = request(&url, k, "send", payload.clone(), 200).await;
            assert_eq!(request(&url, k, "send", payload, 200).await, receipt);
            let seq = receipt["seq"].as_i64().unwrap();
            let mail = request(&url, l, "inbox", Value::Null, 200).await;
            assert_eq!(mail[0]["from"], *a);
            assert_eq!(mail[0]["to"], *b);
            assert_eq!(
                request(&url, other, "inbox", Value::Null, 200).await,
                json!([])
            );
            let path = format!("ack/{seq}");
            request(&url, other, &path, json!({}), 403).await;
            request(&url, l, &path, json!({}), 200).await;
            assert_eq!(
                request(&url, k, &format!("status/{seq}"), Value::Null, 200).await["state"],
                "accepted"
            );
            request(&url, k, "consent", json!({"peer":b,"allow":false}), 200).await;
        }
    }
}

struct Process(Child, String);
impl Process {
    fn start(cmd: &mut Command) -> Self {
        let mut child = cmd.stdout(Stdio::piped()).spawn().unwrap();
        let addr = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap();
        Self(child, addr)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[tokio::test]
async fn independent_gateways() {
    let key = || uuid::Uuid::new_v4().to_string();
    let dir = std::env::temp_dir().join(key());
    std::fs::create_dir(&dir).unwrap();
    let registry = ["orbit", "harbor", "river"].map(|s| (s, key()));
    let users = ["alice", "bob", "cara"].map(|s| (s, key()));
    let alt = key();
    let start_switch = |port: &str| {
        Process::start(
            Command::new(env!("CARGO_BIN_EXE_network"))
                .current_dir(&dir)
                .env_remove("UMI_ENDPOINTS")
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", port)
                .env("UMI_MEMBERS", json!(registry).to_string()),
        )
    };
    let switch = start_switch("0");
    let port = switch.1.split_once(':').unwrap().1.to_string();
    let launch = |i: usize| {
        Process::start(
            Command::new(env!("CARGO_BIN_EXE_provider"))
                .current_dir(&dir)
                .env_remove("UMI_MEMBERS")
                .env_remove("UMI_SIGNING_FILE")
                .env_remove("UMI_ENDPOINTS")
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", &port)
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_PROVIDER", registry[i].0)
                .env("UMI_MEMBER_KEY", &registry[i].1)
                .env(
                    "UMI_ACCOUNTS",
                    json!([users[i], ["second", alt]]).to_string(),
                ),
        )
    };
    let mut nodes = [launch(0), launch(1), launch(2)];
    let names = [0, 1, 2].map(|i| format!("{}@{}", users[i].0, registry[i].0));
    let directory = request(&nodes[0].1, &users[0].1, "providers", Value::Null, 200).await;
    assert_eq!(directory["providers"], json!(["harbor", "orbit", "river"]));
    request(&switch.1, &users[0].1, "inbox", Value::Null, 401).await;
    request(&nodes[0].1, &users[1].1, "inbox", Value::Null, 401).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let r = client
        .get(format!("http://{}/v1/inbox", switch.1))
        .bearer_auth(&registry[0].1)
        .header("x-umi-account", &names[1])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    for i in 0..3 {
        for j in 0..3 {
            if i == j {
                continue;
            }
            request(
                &nodes[i].1,
                &users[i].1,
                "consent",
                json!({"peer":names[j],"allow":true}),
                200,
            )
            .await;
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            if i == j {
                continue;
            }
            let data = json!({"id":format!("route-{j}"),"text":"Hello 🌎","to":names[j]});
            let receipt = request(&nodes[i].1, &users[i].1, "send", data.clone(), 200).await;
            let seq = receipt["seq"].as_i64().unwrap();
            assert_eq!(
                request(&nodes[i].1, &users[i].1, "send", data, 200).await,
                receipt
            );
            let mail = request(&nodes[j].1, &users[j].1, "inbox", Value::Null, 200).await;
            assert_eq!(mail.as_array().unwrap().len(), 1);
            assert_eq!(mail[0]["from"], names[i]);
            assert_eq!(mail[0]["to"], names[j]);
            let path = format!("ack/{seq}");
            request(&nodes[j].1, &alt, &path, json!({}), 403).await;
            request(&nodes[j].1, &users[j].1, &path, json!({}), 200).await;
            assert_eq!(
                request(
                    &nodes[i].1,
                    &users[i].1,
                    &format!("status/{seq}"),
                    Value::Null,
                    200
                )
                .await["state"],
                "accepted"
            );
        }
    }
    // Stop the destination, enqueue at switch, restart the switch, then restore the destination.
    nodes[1].0.kill().unwrap();
    nodes[1].0.wait().unwrap();
    let msg = json!({"id":"late","to":names[1],"text":"offline"});
    let receipt = request(&nodes[0].1, &users[0].1, "send", msg.clone(), 200).await;
    drop(switch);
    request(&nodes[0].1, &users[0].1, "send", msg.clone(), 503).await;
    let restarted = start_switch(&port);
    nodes[1] = launch(1);
    assert_eq!(
        request(&nodes[0].1, &users[0].1, "send", msg, 200).await,
        receipt
    );
    assert_eq!(
        request(&nodes[1].1, &users[1].1, "inbox", Value::Null, 200).await[0]["text"],
        "offline"
    );
    request(
        &nodes[0].1,
        &users[0].1,
        "consent",
        json!({"peer":names[1],"allow":false}),
        200,
    )
    .await;
    assert_eq!(
        request(&nodes[1].1, &users[1].1, "inbox", Value::Null, 200).await,
        json!([])
    );
    drop(nodes);
    drop(restarted);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn live_enrollment_rotation_and_removal() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_switch"));
        c.current_dir(&dir)
            .env("UMI_STORAGE", "sqlite")
            .env("UMI_AUDIENCE", "local-1");
        c
    };
    let admin = |args: &[&str]| {
        let r = command().args(args).output().unwrap();
        assert!(r.status.success(), "{:?}", r.stderr);
        String::from_utf8(r.stdout).unwrap().trim().to_owned()
    };
    let sw = Process::start(
        command()
            .env_remove("UMI_SWITCH_PORTS")
            .env("UMI_NETWORK_PORT", "0")
            .arg("serve"),
    );
    let port = sw.1.split_once(':').unwrap().1;
    let token = uuid::Uuid::new_v4().to_string();
    let gateway = |name: &str, key: &str| {
        Process::start(
            Command::new(env!("CARGO_BIN_EXE_provider"))
                .current_dir(&dir)
                .env_remove("UMI_MEMBER_KEY")
                .env("UMI_PROVIDER", name)
                .env("UMI_SIGNING_FILE", key)
                .env("UMI_AUDIENCE", "local-1")
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", port)
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_ACCOUNTS", json!([["user", token]]).to_string()),
        )
    };
    let oa = admin(&["keygen", "orbit.pk8"]);
    let hb = admin(&["keygen", "harbor.pk8"]);
    let ob = admin(&["keygen", "next.pk8"]);
    let a = gateway("orbit", "orbit.pk8");
    let b = gateway("harbor", "harbor.pk8");
    request(&a.1, &token, "providers", Value::Null, 403).await;
    admin(&["approve", "orbit", &oa]);
    admin(&["approve", "harbor", &hb]);
    assert_eq!(
        request(&a.1, &token, "providers", Value::Null, 200).await["providers"],
        json!(["orbit"])
    );
    assert_eq!(
        request(&b.1, &token, "providers", Value::Null, 200).await["providers"],
        json!(["harbor", "orbit"])
    );
    for node in [&a, &b] {
        request(&node.1, &token, "accounts/register", json!({}), 200).await;
    }
    for (node, peer) in [(&a, "user@harbor"), (&b, "user@orbit")] {
        request(
            &node.1,
            &token,
            "consent",
            json!({"allow":true,"peer":peer}),
            200,
        )
        .await;
    }
    let send = |id| json!({"to":"user@harbor","id":id,"text":"test"});
    let r = request(&a.1, &token, "send", send(1.to_string()), 200).await;
    let seq = r["seq"].as_i64().unwrap();
    admin(&["approve", "orbit", &ob]);
    request(&a.1, &token, "providers", Value::Null, 200).await;
    let next = gateway("orbit", "next.pk8");
    request(&next.1, &token, "providers", Value::Null, 200).await;
    request(&a.1, &token, "providers", Value::Null, 403).await;
    assert_eq!(
        request(&b.1, &token, "inbox", Value::Null, 200).await[0]["seq"],
        seq
    );
    request(&b.1, &token, &format!("ack/{seq}"), json!({}), 200).await;
    assert_eq!(
        request(&next.1, &token, &format!("status/{seq}"), Value::Null, 200).await["state"],
        "accepted"
    );
    let pending = request(&next.1, &token, "send", send(2.to_string()), 200).await;
    admin(&["revoke", "harbor"]);
    request(&b.1, &token, "providers", Value::Null, 403).await;
    assert_eq!(
        request(
            &next.1,
            &token,
            &format!("status/{}", pending["seq"]),
            Value::Null,
            200
        )
        .await["state"],
        "cancelled"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&admin(&["audit"])).unwrap()[0]["action"],
        "revoke"
    );
    drop((next, a, b, sw));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn sdk_private_directory_and_retirement() {
    use umi::{
        sdk::{Failure, Gateway, State},
        Event,
    };
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_switch"));
        c.current_dir(&dir)
            .env("UMI_STORAGE", "sqlite")
            .env("UMI_AUDIENCE", "sdk-test");
        c
    };
    let admin = |args: &[&str]| {
        let result = command().args(args).output().unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let switch = Process::start(
        command()
            .env_remove("UMI_SWITCH_PORTS")
            .env("UMI_NETWORK_PORT", "0")
            .arg("serve"),
    );
    let port = switch.1.split_once(':').unwrap().1;
    let gateway = |name: &str| {
        let file = format!("{name}.pk8");
        let pk = admin(&["keygen", &file]);
        admin(&["approve", name, &pk]);
        let token = uuid::Uuid::new_v4().to_string();
        let node = Process::start(
            Command::new(env!("CARGO_BIN_EXE_provider"))
                .current_dir(&dir)
                .env_remove("UMI_MEMBER_KEY")
                .env("UMI_PROVIDER", name)
                .env("UMI_SIGNING_FILE", file)
                .env("UMI_AUDIENCE", "sdk-test")
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", port)
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_ACCOUNTS", json!([["user", token]]).to_string()),
        );
        let client =
            Gateway::local(node.1.split_once(':').unwrap().1.parse().unwrap(), token).unwrap();
        (node, client)
    };
    let (pa, a) = gateway("orbit");
    let (pb, b) = gateway("harbor");
    let (pc, c) = gateway("river");
    let denied = Failure::Rejected(403);
    assert!(matches!(a.inbox().await, Err(Failure::Rejected(403))));
    let alice = a.register().await.unwrap();
    let bob = b.register().await.unwrap();
    let cara = c.register().await.unwrap();
    assert_eq!(a.providers().await.unwrap().providers.len(), 3);
    assert_eq!(a.register().await.unwrap(), alice);
    assert_eq!(a.resolve(&alice.address).await.unwrap(), alice);
    for peer in [&bob.address, "nobody@harbor"] {
        a.consent(peer, true).await.unwrap();
        assert_eq!(a.resolve(peer).await.unwrap_err(), denied);
    }
    b.consent(&alice.address, true).await.unwrap();
    assert_eq!(a.resolve(&bob.address).await.unwrap(), bob);
    assert_eq!(c.resolve(&bob.address).await.unwrap_err(), denied);
    assert_eq!(a.retire(&cara.account_id).await.unwrap_err(), denied);
    let msg = Event {
        id: "hello-1".into(),
        to: bob.address.clone(),
        text: "Hello 🌐".into(),
    };
    let receipt = a.send(&msg).await.unwrap();
    assert_eq!(receipt, a.send(&msg).await.unwrap());
    let inbox = b.inbox().await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].from, alice.address);
    assert_eq!(inbox[0].event.text, msg.text);
    b.ack(receipt.seq).await.unwrap();
    assert_eq!(a.status(receipt.seq).await.unwrap(), State::Accepted);
    let participants = [(&a, &alice), (&b, &bob), (&c, &cara)];
    for (sender, origin) in participants {
        for (receiver, destination) in participants {
            if origin == destination {
                continue;
            }
            sender.consent(&destination.address, true).await.unwrap();
            receiver.consent(&origin.address, true).await.unwrap();
            assert_eq!(
                &sender.resolve(&destination.address).await.unwrap(),
                destination
            );
            let sent = sender
                .send(&Event {
                    id: destination.account_id.clone(),
                    to: destination.address.clone(),
                    text: "six routes".into(),
                })
                .await
                .unwrap();
            let batch = receiver.inbox().await.unwrap();
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0].from, origin.address);
            assert_eq!(batch[0].seq, sent.seq);
            receiver.ack(sent.seq).await.unwrap();
            assert_eq!(sender.status(sent.seq).await.unwrap(), State::Accepted);
        }
    }
    let queued = a
        .send(&Event {
            id: "hello-2".into(),
            ..msg.clone()
        })
        .await
        .unwrap();
    b.retire(&bob.account_id).await.unwrap();
    assert_eq!(a.status(queued.seq).await.unwrap(), State::Cancelled);
    assert_eq!(a.resolve(&bob.address).await.unwrap_err(), denied);
    assert_eq!(a.send(&msg).await.unwrap_err(), denied);
    assert_eq!(b.register().await.unwrap_err(), Failure::Rejected(409));
    assert!(matches!(b.inbox().await, Err(Failure::Rejected(403))));
    assert_eq!(c.resolve(&cara.address).await.unwrap(), cara);
    drop((pa, pb, pc, switch));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn offline_outbox_recovery_and_consent_generation() {
    verify_queue(env!("CARGO_BIN_EXE_provider")).await
}
#[tokio::test]
async fn harbor_recovers_queue_and_rejects_stale_consent() {
    verify_queue(env!("CARGO_BIN_EXE_harbor")).await
}
async fn verify_queue(sender: &str) {
    use umi::{
        sdk::{Failure, Gateway, QueueState},
        Event,
    };
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_switch"));
        c.current_dir(&dir)
            .env("UMI_STORAGE", "sqlite")
            .env("UMI_AUDIENCE", "queue-test");
        c
    };
    let admin = |args: &[&str]| {
        let result = command().args(args).output().unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let start = |port: &str| {
        Process::start(
            command()
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", port)
                .arg("serve"),
        )
    };
    let switch = start("0");
    let port = switch.1.split_once(':').unwrap().1.to_owned();
    for provider in ["north", "south", "west"] {
        let pk = admin(&["keygen", &format!("{provider}.pk8")]);
        admin(&["approve", provider, &pk]);
    }
    let token = uuid::Uuid::new_v4().to_string();
    let extra = uuid::Uuid::new_v4().to_string();
    let launch = |name: &str, base: &std::path::Path| {
        let node = Process::start(
            Command::new(if name == "north" {
                sender
            } else {
                env!("CARGO_BIN_EXE_provider")
            })
            .current_dir(base)
            .env_remove("UMI_MEMBER_KEY")
            .env("UMI_PROVIDER", name)
            .env("UMI_SIGNING_FILE", dir.join(format!("{name}.pk8")))
            .env("UMI_AUDIENCE", "queue-test")
            .env_remove("UMI_SWITCH_PORTS")
            .env("UMI_NETWORK_PORT", &port)
            .env("UMI_PROVIDER_PORT", "0")
            .env(
                "UMI_ACCOUNTS",
                json!([["user", token], ["extra", extra]]).to_string(),
            ),
        );
        let client = Gateway::local(
            node.1.split_once(':').unwrap().1.parse().unwrap(),
            token.clone(),
        )
        .unwrap();
        (node, client)
    };
    let (pa, a) = launch("north", &dir);
    let (pb, b) = launch("south", &dir);
    let (pc, c) = launch("west", &dir);
    let me = a.register().await.unwrap().address;
    let dest = b.register().await.unwrap().address;
    let third = c.register().await.unwrap().address;
    let msg = |id: &str, to: &str| Event {
        id: id.into(),
        to: to.into(),
        text: format!("text {id}"),
    };
    assert_eq!(
        a.enqueue(&msg("early", &dest)).await.unwrap_err(),
        Failure::Rejected(403)
    );
    for (client, name) in [(&b, &dest), (&c, &third)] {
        client.consent(&me, true).await.unwrap();
        a.consent(name, true).await.unwrap();
        a.resolve(name).await.unwrap();
    }
    drop(switch);
    let first = a.enqueue(&msg("first", &dest)).await.unwrap();
    let second = a.enqueue(&msg("second", &dest)).await.unwrap();
    let stale = a.enqueue(&msg("stale", &third)).await.unwrap();
    assert_eq!(
        a.enqueue(&msg("first", &dest)).await.unwrap().ticket,
        first.ticket
    );
    let mut changed = msg("first", &dest);
    changed.text = "different".into();
    assert_eq!(
        a.enqueue(&changed).await.unwrap_err(),
        Failure::Rejected(409)
    );
    let stranger = Gateway::local(
        pa.1.split_once(':').unwrap().1.parse().unwrap(),
        extra.clone(),
    )
    .unwrap();
    assert_eq!(
        stranger.ticket(first.ticket).await.unwrap_err(),
        Failure::Rejected(404)
    );
    for _ in 0..50 {
        if a.ticket(first.ticket).await.unwrap().attempts > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let offline = a.ticket(first.ticket).await.unwrap();
    assert!(offline.attempts > 0);
    assert_eq!(offline.state, QueueState::Queued);
    drop(pa);
    let switch = start(&port);
    let (other_node, other_client) = launch("north", &other);
    c.consent(&me, false).await.unwrap();
    c.consent(&me, true).await.unwrap();
    other_client.consent(&third, true).await.unwrap();
    other_client.resolve(&third).await.unwrap();
    drop(other_node);
    // Replace the signing key while the original sender is stopped. Keep its database.
    let replacement = admin(&["keygen", "replacement.pk8"]);
    admin(&["approve", "north", &replacement]);
    std::fs::rename(dir.join("north.pk8"), dir.join("prior.pk8")).unwrap();
    std::fs::rename(dir.join("replacement.pk8"), dir.join("north.pk8")).unwrap();
    let (pa, a) = launch("north", &dir);
    for _ in 0..150 {
        if a.ticket(second.ticket).await.unwrap().state == QueueState::Submitted
            && a.ticket(stale.ticket).await.unwrap().state == QueueState::Rejected
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let one = a.ticket(first.ticket).await.unwrap();
    let two = a.ticket(second.ticket).await.unwrap();
    assert!(one.attempts >= 2);
    assert_eq!(one.state, QueueState::Submitted);
    assert_eq!(two.state, QueueState::Submitted);
    assert!(one.seq.unwrap() < two.seq.unwrap());
    assert_eq!(
        a.ticket(stale.ticket).await.unwrap().state,
        QueueState::Rejected
    );
    assert!(c.inbox().await.unwrap().is_empty());
    let inbox = b.inbox().await.unwrap();
    assert_eq!(inbox.len(), 2);
    assert_eq!(inbox[0].event.id, "first");
    assert_eq!(inbox[1].event.id, "second");
    assert_eq!(a.enqueue(&msg("first", &dest)).await.unwrap().seq, one.seq);
    assert_eq!(
        a.send(&msg("first", &dest)).await.unwrap().seq,
        one.seq.unwrap()
    );
    assert_eq!(b.inbox().await.unwrap().len(), 2);
    drop((switch, pa, pb, pc));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn websocket_replay_isolation_and_recovery() {
    use tokio::time::timeout;
    use umi::{
        sdk::{Failure, Gateway, Live, State},
        Event,
    };
    async fn receive(stream: &mut Live) -> umi::Delivery {
        timeout(Duration::from_secs(10), stream.recv())
            .await
            .expect("delivery deadline")
            .unwrap()
    }
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_switch"));
        c.current_dir(&dir)
            .env("UMI_STORAGE", "sqlite")
            .env("UMI_AUDIENCE", "ws-test");
        c
    };
    let admin = |args: &[&str]| {
        let result = command().args(args).output().unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let start = |port: &str| {
        Process::start(
            command()
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", port)
                .arg("serve"),
        )
    };
    let switch = start("0");
    let port = switch.1.split_once(':').unwrap().1.to_owned();
    for provider in ["north", "south"] {
        let pk = admin(&["keygen", &format!("{provider}.pk8")]);
        admin(&["approve", provider, &pk]);
    }
    let token = uuid::Uuid::new_v4().to_string();
    let extra = uuid::Uuid::new_v4().to_string();
    let launch = |name: &str, base: &std::path::Path| {
        let node = Process::start(
            Command::new(env!("CARGO_BIN_EXE_provider"))
                .current_dir(base)
                .env_remove("UMI_MEMBER_KEY")
                .env("UMI_PROVIDER", name)
                .env("UMI_SIGNING_FILE", dir.join(format!("{name}.pk8")))
                .env("UMI_AUDIENCE", "ws-test")
                .env_remove("UMI_SWITCH_PORTS")
                .env("UMI_NETWORK_PORT", &port)
                .env("UMI_PROVIDER_PORT", "0")
                .env(
                    "UMI_ACCOUNTS",
                    json!([["user", token], ["extra", extra]]).to_string(),
                ),
        );
        let client = Gateway::local(
            node.1.split_once(':').unwrap().1.parse().unwrap(),
            token.clone(),
        )
        .unwrap();
        (node, client)
    };
    let (pa, a) = launch("north", &dir);
    let (pb, b) = launch("south", &dir);

    let local_port = pb.1.split_once(':').unwrap().1.parse().unwrap();
    let wrong = Gateway::local(local_port, uuid::Uuid::new_v4().to_string()).unwrap();
    assert!(matches!(wrong.live().await, Err(Failure::Rejected(401))));
    let bystander = Gateway::local(local_port, extra.clone()).unwrap();
    assert!(matches!(
        bystander.live().await,
        Err(Failure::Rejected(403))
    ));
    bystander.register().await.unwrap();
    let mut isolated = bystander.live().await.unwrap();
    let me = a.register().await.unwrap().address;
    let peer = b.register().await.unwrap();
    let to = peer.address.clone();
    assert!(b
        .providers()
        .await
        .unwrap()
        .features
        .contains(&"live".to_owned()));
    a.consent(&to, true).await.unwrap();
    b.consent(&me, true).await.unwrap();
    a.resolve(&to).await.unwrap();
    let event = |id: &str| Event {
        id: id.into(),
        to: to.clone(),
        text: format!("🌎 {id}"),
    };
    let mut live = b.live().await.unwrap();
    let first = a.send(&event("first")).await.unwrap();
    let delivered = receive(&mut live).await;
    assert_eq!(delivered.seq, first.seq);
    assert_eq!(delivered.event.text, "🌎 first");
    assert_eq!(a.status(first.seq).await.unwrap(), State::Pending);
    assert!(timeout(Duration::from_millis(200), isolated.recv())
        .await
        .is_err());
    live.close().await.unwrap();
    let missed = a.send(&event("missed")).await.unwrap();
    let mut live = b.live().await.unwrap();
    assert_eq!(receive(&mut live).await.seq, first.seq);
    assert_eq!(receive(&mut live).await.seq, missed.seq);
    b.ack(first.seq).await.unwrap();
    b.ack(missed.seq).await.unwrap();
    live.close().await.unwrap();
    let mut live = b.live().await.unwrap();
    let _ = a.enqueue(&event("queued")).await.unwrap();
    let next = receive(&mut live).await;
    assert_eq!(next.event.id, "queued");
    b.ack(next.seq).await.unwrap();
    drop(switch);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let switch = start(&port);
    let restored = a.send(&event("after-restart")).await.unwrap();
    assert_eq!(receive(&mut live).await.seq, restored.seq);
    b.ack(restored.seq).await.unwrap();
    assert!(timeout(Duration::from_millis(150), isolated.recv())
        .await
        .is_err());
    live.close().await.unwrap();
    // Leave the first page unacknowledged so the cursor must move beyond it.
    for n in 0..105 {
        a.send(&event(&format!("batch-{n}"))).await.unwrap();
    }
    let mut live = b.live().await.unwrap();
    for n in 0..105 {
        let row = receive(&mut live).await;
        assert_eq!(row.event.id, format!("batch-{n}"));
    }
    assert!(timeout(Duration::from_millis(150), live.recv())
        .await
        .is_err());
    assert!(timeout(Duration::from_millis(150), isolated.recv())
        .await
        .is_err());
    b.retire(&peer.account_id).await.unwrap();
    assert!(timeout(Duration::from_secs(7), live.recv())
        .await
        .unwrap()
        .is_err());
    assert!(matches!(b.live().await, Err(Failure::Rejected(403))));
    drop((pa, pb, switch));
    std::fs::remove_dir_all(dir).unwrap();
}
