# UMI Rust SDK

A local client for a participating app. The application authenticates to its own gateway. Signing keys and SQLite stay on the server. This crate requires a Tokio runtime with time and networking enabled. Add the sdk folder as a local path dependency named umi-sdk.

The example uses two already provisioned local sessions for integration testing. Real apps hold only their own token. Each user independently opts in. The caller supplies a unique client ID that remains stable across retries. Acknowledge only after committing the received message to the application's own storage.

```rust,no_run
use umi_sdk::{Gateway,Event,Failure,Receipt};

async fn exchange(sender: &Gateway, receiver: &Gateway, id: String) -> Result<Receipt,Failure> {
    let from = sender.register().await?;
    let to = receiver.register().await?;
    sender.consent(&to.address, true).await?;
    receiver.consent(&from.address, true).await?;
    let destination = sender.resolve(&to.address).await?;
    sender.send(&Event { id, to: destination.address, text: "Hello".into() }).await
}
```

Construct a session with Gateway::local(port, token). The gateway must point to a signed switch. Check providers() for the accounts feature. Poll inbox() for up to 100 messages and deduplicate by switch sequence. Use ack(seq) for durable acceptance and status(seq) to check a sent receipt.

Transport failures can occur after the switch has committed. Retry with the same sender, ID, destination and text. Rejected(403) can mean missing permission, a nonexistent address, or an inactive account. Rejected(409) signals a conflicting ID or a reserved address. Do not infer presence or registration from a consent request. Retiring an address is permanent for this switch's database.

## Offline delivery with a signed gateway

Call resolve while connected after mutual consent. Use enqueue instead of send to persist messages on that gateway. Save the resulting ticket number. Poll ticket locally, then use status with the switch sequence once submitted. A queued event can be rejected at dispatch if permissions changed. After the automatic retry limit, retry_ticket restarts an uncertain event without changing the original message ID. Do not submit a replacement message with a different ID.

```rust,no_run
use umi_sdk::{Event, Failure, Gateway, Ticket};

async fn queue_text(app: &Gateway, event: &Event) -> Result<Ticket, Failure> {
    let stored = app.enqueue(event).await?;
    app.ticket(stored.ticket).await
}
```

## Live delivery

Check the signed switch's live feature before opening an authenticated connection. Call recv continuously so the SDK can respond to heartbeats. On connection loss, reopen with live() and bounded backoff. Stop retrying on authentication failures. A switch restart alone does not require the app to reconnect while the provider gateway remains available.

```rust,no_run
use umi_sdk::{Gateway, Delivery, Failure};

async fn listen(app: &Gateway, persist_once: impl Fn(&Delivery) -> std::io::Result<()>)
    -> Result<(), Failure>
{
    let mut stream = app.live().await?;
    loop {
        let delivery = stream.recv().await?;
        if persist_once(&delivery).is_err() {
            // Leave the sequence pending for replay on the next connection.
            return stream.close().await;
        }
        app.ack(delivery.seq).await?;
    }
}
```

The persistence callback should commit once per switch and sequence, treating an already committed sequence as success. It should run quickly. In an asynchronous application, move slow writes off the socket reader and apply bounded backpressure. The switch stores one acknowledgement per account. Separate device histories require additional synchronization.
