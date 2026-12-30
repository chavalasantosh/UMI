# UMI 0.2 · Two-provider Rust demo

Orbit and Harbor run in separate processes with separate SQLite databases. Each serves one predefined identity, a browser client and a provider API. Test with fictional messages on one trusted computer. No paid service, accounts or cloud deployment required.

## Start

Install Rust 1.88 with Cargo and a C compiler for bundled SQLite. On Windows use the MSVC toolchain with Visual Studio C++ Build Tools. Extract the ZIP into a writable folder. The first build downloads dependencies.

**Windows** — double-click Legacy-Pair.cmd. Keep both provider windows open.

**All systems** — open two terminals in the extracted umi folder. Run one command in each.

    cargo run --locked --bin umi -- orbit
    cargo run --locked --bin umi -- harbor

1. Open the private link printed in each terminal in a separate browser tab on that machine. Orbit is santosh@orbit, Harbor is sanju@harbor.
2. Click **Create invite** in Orbit. Copy the code into Harbor and click **Accept invite** within five minutes. Either side can initiate. Only one should create a code. Reset both sides if necessary.
3. Send a message and reply. “Accepted by peer server” means the remote database committed the message. It does not imply a person saw it.
4. Stop Harbor with Ctrl+C. Send from Orbit. Restart Harbor in the same directory and use the new terminal link. The outbox will retry automatically. Check the message appears once.
5. Click **Revoke** to remove local permission and cancel queued work. The other side discovers revocation on its next send, or can revoke manually. Reset both sides before pairing again. Old history stays visible.

## Boundaries

- Loopback HTTP only. No TLS, end-to-end encryption, external identity verification or real provider integration. Invite possession proves access to the code only. Each provider trusts the configured port. Use synthetic data on a trusted machine. Never expose these ports publicly.
- Login tokens rotate at startup. Invitation codes, link credentials and messages are plaintext in orbit.sqlite and harbor.sqlite. Treat links and database files as private. To reset fully, stop both and remove only those two demo databases. Phase 1 data is separate.
- Revoke cannot recall a request already in flight. If the pairing response is lost, reset both sides and repeat. No automatic key recovery. The fixed identity pair and single-process database lock are for local demonstrations.
- Ordered retries back off from 1 to 32 seconds without a retry limit. A malformed or unauthorized delivery closes the route on permanent rejection. Browser polling reads 100 records per page and pauses cursor advancement at pending rows, so a long outage can delay display of later rows. Reloading loses unsent drafts.
- Set ORBIT_PORT and HARBOR_PORT identically in both terminals to change defaults 8787 and 8788. Each role can use a different working directory.

## Implementation and checks

Rust, Axum, Tokio, reqwest, rusqlite and embedded HTML with JavaScript. See src/main.rs for both sides of the protocol and src/schema.sql for the persistent route and outbox. The original roadmap is in UMI-Plan.md.

    cargo fmt --check
    cargo test --locked

The tests spawn real provider processes with temporary storage. They cover account separation, forbidden sends, identity spoofing, code replay and expiry, stale credentials, interruption, repeated delivery, replies and cancellation. Linux browser checks were performed separately. Windows launcher untested.

## Protocol

Local requests use the startup bearer token. POST /v1/invite creates a five-minute code. POST /v1/join takes a JSON object with code. POST /v1/revoke invalidates both local capabilities. GET /v1/messages?after=0 returns local history, queued count and link state. POST /v1/messages accepts e.g. {"id":"a-1","to":"sanju@harbor","text":"Hello"}. IDs are 1–80 ASCII alphanumerics or hyphens. Reuse an ID only to retry the same text. Text limit is 4096 UTF-8 bytes.

POST /federation/accept consumes the invite atomically and exchanges separate bearer credentials for each direction. POST /federation/messages derives the sender from the approved peer. A unique sender and message ID prevent duplicate insertion. This protocol is experimental. Next work is a Telegram bot adapter with explicit account linking and provider-specific permission checks.
