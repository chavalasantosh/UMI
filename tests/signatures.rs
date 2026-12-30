use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use umi::{
    membership::{now, public, Request},
    Error, Network,
};
use uuid::Uuid;
#[test]
fn signature_scope_and_restart() {
    let path = std::env::temp_dir().join(format!("{}.sqlite", Uuid::new_v4()));
    let open = || Network::signed(path.to_str().unwrap(), "lab").unwrap();
    let key = Ed25519KeyPair::from_pkcs8(
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let mut db = open();
    db.approve("orbit", &public(&key)).unwrap();
    let nonce = Uuid::new_v4().to_string();
    let time = now();
    let event = || Request {
        account: "a@orbit",
        audience: "lab",
        nonce: &nonce,
        method: "GET",
        path: "/v1/providers",
        timestamp: time,
        body: b"",
    };
    let sig = event().sign(&key);
    for bad in [
        Request {
            account: "b@orbit",
            ..event()
        },
        Request {
            body: b"changed",
            ..event()
        },
        Request {
            path: "/v1/inbox",
            ..event()
        },
        Request {
            method: "POST",
            ..event()
        },
    ] {
        assert_eq!(db.handle(bad, &sig), Err(Error::Denied));
    }
    for bad in [
        Request {
            timestamp: time - 120,
            ..event()
        },
        Request {
            audience: "different",
            ..event()
        },
        Request {
            account: "a@other",
            ..event()
        },
    ] {
        let s = bad.sign(&key);
        assert_eq!(db.handle(bad, &s), Err(Error::Denied));
    }
    assert!(db.handle(event(), &sig).is_ok());
    drop(db);
    let mut db = open();
    assert_eq!(db.handle(event(), &sig), Err(Error::Denied));
    db.retire("orbit", false).unwrap();
    assert_eq!(db.approve("orbit", &public(&key)), Err(Error::Conflict));
    drop(db);
    std::fs::remove_file(path).unwrap();
}
