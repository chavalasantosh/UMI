#[path = "../src/bin/lab/setup.rs"]
mod setup;
use serde_json::{json, Value};
use setup::*;
use umi::sdk::{Failure, Gateway};
async fn run(c: &Gateway, v: Value) -> Value {
    c.identity(v).await.unwrap()
}
async fn denied(c: &Gateway, v: Value) {
    assert_eq!(c.identity(v).await.unwrap_err(), Failure::Rejected(403))
}
fn command(user: &Value, action: &str, peer: &str) -> Value {
    json!({"action":action,"id":user["id"],"revision":user["revision"],"handle":peer})
}
#[tokio::test]
async fn portable_address() {
    let (mut lab, a) = Lab::launch(
        env!("CARGO_BIN_EXE_switch").as_ref(),
        env!("CARGO_BIN_EXE_provider").as_ref(),
        env!("CARGO_BIN_EXE_harbor").as_ref(),
    );
    let (b, c) = lab.start_harbor();
    assert!(lab.active().is_some());
    assert_eq!(a.register().await.unwrap().address, A);
    for g in [&a, &b, &c] {
        g.register().await.unwrap();
    }
    let claim = json!({"action":"claim","handle":"alice@umi"});
    let alice = run(&a, claim.clone()).await["identity"].clone();
    assert_eq!(run(&a, claim.clone()).await["identity"], alice);
    assert_eq!(
        c.identity(claim.clone()).await.unwrap_err(),
        Failure::Rejected(409)
    );
    let bob = run(&b, json!({"action":"claim","handle":"bobby@umi"})).await["identity"].clone();
    let send = |name: &str| {
        let mut v = command(&bob, "send", "alice@umi");
        v["event"] = json!(name);
        v["text"] = json!("నమస్తే");
        v
    };
    denied(&b, send("early")).await;
    run(&a, command(&alice, "request", "bobby@umi")).await;
    denied(&b, send("no")).await;
    run(&b, command(&bob, "accept", "alice@umi")).await;
    let first = run(&b, send("one")).await;
    let offer = json!({"action":"offer","handle":"alice@umi"});
    let old = run(&c, offer.clone()).await;
    run(&c, json!({"action":"cancel_offer"})).await;
    let mut transfer = command(&alice, "move", "");
    transfer["destination"] = json!("c@harbor");
    transfer["code"] = old["code"].clone();
    denied(&a, transfer.clone()).await;
    transfer["code"] = run(&c, offer).await["code"].clone();
    let mut wrong = transfer.clone();
    wrong["destination"] = json!(B);
    denied(&a, wrong).await;
    denied(&c, command(&alice, "thread", "bobby@umi")).await;
    run(&a, transfer.clone()).await;
    denied(&a, transfer).await;
    denied(&a, command(&alice, "thread", "bobby@umi")).await;
    assert_eq!(a.identity(claim).await.unwrap_err(), Failure::Rejected(409));
    lab.stop_switch();
    lab.start_switch().unwrap();
    let home = run(&c, json!({"action":"home"})).await;
    let moved = &home["identity"];
    assert_eq!(moved["id"], alice["id"]);
    assert_eq!(moved["revision"], 2);
    assert_eq!(home["history"].as_array().unwrap().len(), 2);
    assert_eq!(
        c.identity(command(&alice, "thread", "bobby@umi"))
            .await
            .unwrap_err(),
        Failure::Rejected(409)
    );
    assert_eq!(run(&b, send("one")).await, first);
    let mut clash = send("one");
    clash["text"] = json!("other");
    assert_eq!(b.identity(clash).await.unwrap_err(), Failure::Rejected(409));
    let mut ack = command(moved, "ack", "bobby@umi");
    ack["seq"] = first["seq"].clone();
    run(&c, ack).await;
    run(&b, send("two")).await;
    let thread = command(moved, "thread", "bobby@umi");
    let rows = run(&c, thread.clone()).await;
    assert_eq!(rows["messages"].as_array().unwrap().len(), 2);
    assert_eq!(rows["messages"][0]["state"], "received");
    run(&c, command(moved, "block", "bobby@umi")).await;
    denied(&b, send("three")).await;
    run(&c, command(moved, "unblock", "bobby@umi")).await;
    denied(&b, send("three")).await;
    run(&b, command(&bob, "request", "alice@umi")).await;
    run(&c, command(moved, "accept", "bobby@umi")).await;
    assert_eq!(
        run(&c, thread).await["messages"].as_array().unwrap().len(),
        1
    );
    lab.admin(&["revoke", "orbit"]);
    run(&b, send("survives-old-provider-retirement")).await;
}

#[tokio::test]
async fn one_id_first_contact() {
    let (mut lab, a) = Lab::launch(
        env!("CARGO_BIN_EXE_switch").as_ref(),
        env!("CARGO_BIN_EXE_provider").as_ref(),
        env!("CARGO_BIN_EXE_harbor").as_ref(),
    );
    let (b, c) = lab.start_harbor();
    let sender = a.register_id("santosh@umi").await.unwrap();
    let user = b.register_id("sanju@umi").await.unwrap();
    let outsider = c.register_id("extra@umi").await.unwrap();
    let first = sender
        .send_with_id("sanju@umi", "private text", "one")
        .await
        .unwrap();
    assert_eq!(first.state, "waiting");
    assert_eq!(
        sender
            .send_with_id("sanju@umi", "private text", "one")
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        sender.send("sanju@umi", "second").await.unwrap_err(),
        Failure::Rejected(409)
    );
    assert!(user.receive().await.unwrap().is_empty());
    assert_eq!(user.contacts().await.unwrap()[0].state, "incoming");
    user.decline("santosh@umi").await.unwrap();
    assert_eq!(
        sender
            .send_with_id("sanju@umi", "private text", "one")
            .await
            .unwrap()
            .state,
        "cancelled"
    );
    assert!(user.contacts().await.unwrap().is_empty());
    sender.send("sanju@umi", "pending").await.unwrap();
    user.block("santosh@umi").await.unwrap();
    assert_eq!(
        sender.send("sanju@umi", "blocked").await.unwrap_err(),
        Failure::Rejected(403)
    );
    assert!(user.receive().await.unwrap().is_empty());
    let who = run(&b, json!({"action":"home"})).await;
    run(&b, command(&who["identity"], "unblock", "santosh@umi")).await;
    let next = sender.send("sanju@umi", "hello again").await.unwrap();
    lab.stop_switch();
    lab.start_switch().unwrap();
    assert!(user.receive().await.unwrap().is_empty());
    user.accept("santosh@umi").await.unwrap();
    let rows = user.receive().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].seq, next.seq);
    assert_eq!(rows[0].text, "hello again");
    assert_eq!(user.receive().await.unwrap(), rows);
    assert!(outsider.receive().await.unwrap().is_empty());
    assert_eq!(
        outsider.acknowledge(&rows[0]).await.unwrap_err(),
        Failure::Rejected(403)
    );
    user.acknowledge(&rows[0]).await.unwrap();
    assert!(user.receive().await.unwrap().is_empty());
    assert_eq!(
        user.send("santosh@umi", "reply").await.unwrap().state,
        "sent"
    );
    assert_eq!(sender.receive().await.unwrap()[0].text, "reply");
}
