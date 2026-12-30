//! Two test devices share a console. Each has its own in-memory OpenMLS state.
#[path = "../src/bin/lab/setup.rs"]
#[allow(dead_code)]
mod setup;
use std::io::{self, Write};
use umi::sdk::one_id::{Inbox, Message};
use umi_secure::{Device, Session};
async fn next(inbox: &Inbox) -> Message {
    let mut rows = inbox.receive().await.expect("read local inbox");
    assert_eq!(rows.len(), 1, "Expected one packet in this disposable test");
    rows.remove(0)
}
async fn exchange(
    sender: &mut Session,
    from: &Inbox,
    receiver: &mut Session,
    to: &Inbox,
    text: &str,
) {
    let packet = sender.seal(text).expect("encrypt");
    packet
        .submit(from)
        .await
        .expect("submit packet to signed switch");
    let row = next(to).await;
    assert_eq!(row.text, packet.wire());
    let plain = receiver.open(&row).expect("verify and decrypt");
    assert_eq!(plain, text);
    to.acknowledge(&row).await.expect("acknowledge");
    println!(
        "Relay frame ({} bytes)  {}…",
        row.text.len(),
        &row.text[..48]
    );
    println!("Recipient opened  {plain}\n");
}
#[tokio::main(worker_threads = 2)]
async fn main() {
    let exe = std::env::current_exe().unwrap();
    let binary = |name: &str| {
        exe.parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    };
    let (mut lab, a) =
        setup::Lab::launch(&binary("switch"), &binary("provider"), &binary("harbor"));
    let (b, _) = lab.start_harbor();
    let alice = "santosh@umi";
    let bob = "sanju@umi";
    let left = a.register_id(alice).await.expect("register Orbit");
    let right = b.register_id(bob).await.expect("register Harbor");
    let x = Device::new(alice).unwrap();
    let y = Device::new(bob).unwrap();
    // Trusted local test setup supplies both pins. Never learn a trusted pin from the relay itself.
    let trusted_y = y.pin();
    let (waiting, offer) = y.offer(x.pin()).unwrap();
    offer.submit(&right).await.unwrap();
    left.accept(bob).await.unwrap();
    let key = next(&left).await;
    let (mut sender, welcome) = x.invite(trusted_y, &key).unwrap();
    welcome.submit(&left).await.unwrap();
    left.acknowledge(&key).await.unwrap();
    let row = next(&right).await;
    let mut receiver = waiting.join(&row).unwrap();
    right.acknowledge(&row).await.unwrap();
    println!("UMI / OpenMLS   •   temporary local session\nTwo simulated users, one terminal. Test text only. Both endpoints print plaintext here.");
    println!("santosh@umi → sanju@umi");
    exchange(
        &mut sender,
        &left,
        &mut receiver,
        &right,
        "Hello from Orbit 👋",
    )
    .await;
    println!("sanju@umi → santosh@umi");
    exchange(
        &mut receiver,
        &right,
        &mut sender,
        &left,
        "నమస్తే from Harbor",
    )
    .await;
    let mut turn = true;
    loop {
        print!("{} (Enter to exit) > ", if turn { alice } else { bob });
        io::stdout().flush().unwrap();
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        let text = line.trim();
        if text.is_empty() {
            break;
        }
        if text.len() > 2048 {
            println!("Limit is 2048 UTF-8 bytes.");
            continue;
        }
        if turn {
            exchange(&mut sender, &left, &mut receiver, &right, text).await
        } else {
            exchange(&mut receiver, &right, &mut sender, &left, text).await
        }
        turn = !turn;
    }
}
