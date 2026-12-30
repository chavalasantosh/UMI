# One ID • UMI 0.31

**Use one public address for messages.** The sender types a handle and the text. The receiver can change their active provider and keep the same handle. Signing in to a participating provider and claiming a handle are still required to establish ownership.

![The one-ID composer](one-id.png)

## Local trial

1. Install Rust 1.88 or newer and a native compiler. Windows needs C++ Build Tools with the Windows SDK. Extract the ZIP. Open Start-Federation.cmd on Windows, or run `sh Start-Federation.sh` elsewhere. The first build downloads dependencies.
2. Open the Orbit and Harbor links printed by the terminal. Create a test account at each. Choose **Universal ID** in each window and claim **santosh@umi** and **sanju@umi** respectively. Use disposable passwords and sample data.
3. On Orbit enter **sanju@umi** in **To**, type your message and click **Send** once. You can omit @umi in the browser. The sender needs no information about Harbor.
4. On Harbor select the incoming request from **santosh@umi**. At this point only the sender’s handle is visible. Choose **Accept**. The first message appears without a resend. Reply in the conversation.
5. To test portability, follow steps 5–8 of the [transfer walkthrough](umid.md) with a third unclaimed account on Meadow. Keep using **santosh@umi** from Harbor.

## Rust integration

The client library targets an authenticated local provider gateway. The following lines use two distinct test sessions to illustrate both sides. In real use each application holds only its own session.

```rust
let me = orbit.register_id("santosh@umi").await?;
let them = harbor.register_id("sanju@umi").await?;
let ticket = me.send("sanju@umi", "Hello!").await?;
// Only after the recipient explicitly chooses Accept
them.accept("santosh@umi").await?;
let messages = them.receive().await?;
```

Call contacts() for incoming requests. Call acknowledge(&message) after saving a message. Receive returns up to 50 unacknowledged messages and may repeat them until acknowledged. Deduplicate by sequence. For retries after ambiguous failures, generate and persist a unique event ID before the initial submission and call send_with_id with the same handle, text and event each time. Calling send again creates a new event.

## Wire behavior

The SQLite switch advertises one-id-v1 atop umid-v1. Signed POST /v1/identity adds two operations to the [existing profile](umid.md). The SDK supplies the logged-in identity UUID and binding revision.

- **compose** takes handle, text and event. Mutual contacts get a sent receipt. Otherwise one waiting message and a grant are stored together. An existing incoming request requires acceptance first. Another first message for a pending pair returns conflict. A repeat of the same event and payload returns the stored receipt when permitted. An unknown or blocked destination is unavailable.
- **receive** lists sent messages for mutually approved contacts, oldest first. Results include seq, from, text and stamp. Existing ack transitions sent to received. Accept releases the waiting message. A decline, withdrawal or block cancels it. Renewed consent does not release cancelled messages.

Only use synthetic messages. The switch stores plaintext, including waiting and cancelled records. Hiding content before consent is an application access rule. It does not provide encryption. Contact existence may be inferred. There is no waiting-message expiry or production abuse protection. The switch remains required, the PostgreSQL profile does not implement UMID, and external services have not integrated. Existing provider-only chats and their blocks remain separate from Universal ID. Back up any previous test profile while stopped before first use.
