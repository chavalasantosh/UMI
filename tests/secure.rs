mod setup {
    include!("../src/bin/lab/setup.rs");
    impl Lab {
        pub fn records(&self) -> Vec<String> {
            let db = rusqlite::Connection::open_with_flags(
                self.dir.join("switch/signed.sqlite"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let mut s = db.prepare("SELECT body FROM letters ORDER BY seq").unwrap();
            let rows = s
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            rows
        }
    }
}
use setup::*;
use umi::sdk::one_id::Message;
use umi_secure::{Device, Error};
const ALICE: &str = "santosh@umi";
const BOB: &str = "sanju@umi";
fn wire(from: &str, body: &str) -> Message {
    Message {
        seq: 1,
        from: from.into(),
        text: body.into(),
        stamp: 0,
    }
}
#[tokio::test]
async fn encrypted_over_two_gateways() {
    let (mut lab, a) = Lab::launch(
        env!("CARGO_BIN_EXE_switch").as_ref(),
        env!("CARGO_BIN_EXE_provider").as_ref(),
        env!("CARGO_BIN_EXE_harbor").as_ref(),
    );
    let (b, c) = lab.start_harbor();
    assert_eq!(a.register().await.unwrap().address, A);
    assert_eq!(b.register().await.unwrap().address, B);
    let left = a.register_id(ALICE).await.unwrap();
    let right = b.register_id(BOB).await.unwrap();
    let third = c.register_id("extra@umi").await.unwrap();
    let x = Device::new(ALICE).unwrap();
    let y = Device::new(BOB).unwrap();
    let ypin = y.pin();
    let (join, offer) = y.offer(x.pin()).unwrap();
    assert_eq!(offer.submit(&right).await.unwrap().state, "waiting");
    assert!(left.receive().await.unwrap().is_empty());
    left.accept(BOB).await.unwrap();
    let key = left.receive().await.unwrap().remove(0);
    let (mut alice, welcome) = x.invite(ypin, &key).unwrap();
    welcome.submit(&left).await.unwrap();
    left.acknowledge(&key).await.unwrap();
    let w = right.receive().await.unwrap().remove(0);
    let mut bob = join.join(&w).unwrap();
    right.acknowledge(&w).await.unwrap();
    assert!(third.receive().await.unwrap().is_empty());
    lab.stop_harbor();
    assert!(lab.active().is_none());
    let text = "Offline message 91234 నమస్తే";
    let packet = alice.seal(text).unwrap();
    let ticket = packet.submit(&left).await.unwrap();
    assert_eq!(ticket, packet.submit(&left).await.unwrap());
    lab.stop_switch();
    lab.start_switch().unwrap();
    let (b, _) = lab.start_harbor();
    let right = b.register_id(BOB).await.unwrap();
    let mut deliveries = right.receive().await.unwrap();
    assert_eq!(deliveries.len(), 1);
    let first = deliveries.remove(0);
    assert_eq!(bob.open(&first).unwrap(), text);
    assert!(bob.open(&first).is_err());
    right.acknowledge(&first).await.unwrap();
    let reply = "Reply 1587 👋";
    bob.seal(reply).unwrap().submit(&right).await.unwrap();
    let response = left.receive().await.unwrap().remove(0);
    assert_eq!(alice.open(&response).unwrap(), reply);
    left.acknowledge(&response).await.unwrap();
    let records = lab.records();
    assert_eq!(records.len(), 4);
    assert!(records
        .iter()
        .all(|m| m.starts_with("umi.mls1.") && !m.contains(text) && !m.contains(reply)));
    assert_eq!(records[2], packet.wire());
    left.block(BOB).await.unwrap();
    assert!(bob.seal("blocked").unwrap().submit(&right).await.is_err());
}
#[test]
fn rejects_untrusted_credentials() {
    let a = Device::new(ALICE).unwrap();
    let b = Device::new(BOB).unwrap();
    let (_, k) = b.offer(a.pin()).unwrap();
    let wrong = Device::new(BOB).unwrap().pin();
    assert!(matches!(
        a.invite(wrong, &wire(BOB, k.wire())),
        Err(Error::Identity)
    ));
    let a = Device::new(ALICE).unwrap();
    let b = Device::new(BOB).unwrap();
    let pin = b.pin();
    let (join, k) = b.offer(Device::new(ALICE).unwrap().pin()).unwrap();
    let (_, w) = a.invite(pin, &wire(BOB, k.wire())).unwrap();
    assert!(matches!(
        join.join(&wire(ALICE, w.wire())),
        Err(Error::Identity)
    ));
}
#[test]
fn boundaries_and_wrong_sender() {
    let a = Device::new(ALICE).unwrap();
    let b = Device::new(BOB).unwrap();
    let pin = b.pin();
    let (join, k) = b.offer(a.pin()).unwrap();
    let (mut x, w) = a.invite(pin, &wire(BOB, k.wire())).unwrap();
    let mut y = join.join(&wire(ALICE, w.wire())).unwrap();
    assert!(x.seal(&"a".repeat(2049)).is_err());
    let plaintext = "a".repeat(2048);
    let pkt = x.seal(&plaintext).unwrap();
    assert_eq!(y.open(&wire("else@umi", pkt.wire())), Err(Error::Identity));
    assert_eq!(y.open(&wire(ALICE, "plaintext")), Err(Error::Format));
    assert_eq!(y.open(&wire(ALICE, pkt.wire())).unwrap(), plaintext);
    let mut altered = x.seal("text").unwrap().wire().as_bytes().to_vec();
    let i = altered.len() - 6;
    altered[i] = if altered[i] == b'A' { b'B' } else { b'A' };
    assert!(y
        .open(&wire(ALICE, std::str::from_utf8(&altered).unwrap()))
        .is_err());
}
