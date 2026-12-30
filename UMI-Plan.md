# UMI | Engineering plan

**[OpenMLS encrypted pair](docs/openmls.md)** · Start-Secure.cmd runs the new two-party console experiment with Rust 1.94 or newer. The browser applications retain version 0.31 and store plaintext. Use only test messages.

**[Start with one ID](docs/one-id.md)** · Enter a recipient and a message. A first contact can accept or dismiss. See sdk/src/one_id.rs and tests/identity.rs for the Rust API and tests.

**[Universal ID walkthrough and protocol](docs/umid.md)** · Launch Start-Federation.cmd and open Universal ID. A stable UUID now owns the portable contact permissions and conversation history. The readable address stays the same when you move between participating local provider accounts. This experimental profile uses the SQLite switch. Keep using fictional data.

Local identity portability is a separate research milestone within Stage 2. The independent operator and production acceptance gates remain open.

Stage 2 now has three separate Messenger services with distinct local stores, manual public-key enrollment and signed contact synchronization. Separate operators and protected transport across computers remain open.
30 December 2026 · Rust · 0.32 engineering checkpoint

## Outcome
Santosh on one service can send Sanju on another a text. Sanju can reply from his own client. Neither needs an account on the other service. Demonstrate the path with two independent local clients and a shared Rust relay before approaching external providers.

## Current status

Messenger now adds persistent accounts and a shared client across three local provider namespaces. Two gateway implementations run locally. Stage 2 remains open until independent operation is demonstrated.

Stage 2 now includes a second Rust implementation of the signed direct text profile and a two-panel local lab with provider and switch restarts, persistent outgoing queues, signing key replacement and session-scoped delivery tracking. Independent provider operation remains unverified. Some Stage 5 reliability work and a Rust SDK are available early. No live third-party route is verified. The provider examples below are candidates. The goal covers any participating app.

For a single personal acceptance session, wait until a Stage 5 release candidate is available. On two devices with distinct participating apps, link consenting test accounts, exchange a message and reply, take one device offline and reconnect, check for duplicates, then block the sender and verify that delivery stops. Require approved test integrations, a usable interface, and the reviews and recovery checks below before this session.

## Milestones and acceptance criteria

| Stage | Work | Evidence needed to proceed |
|---|---|---|
| 1. Local relay | Define two provider identities, authenticate clients, route text and retain offline messages. | Exchange Unicode text both ways, reject unknown routes and invalid credentials, retry without duplicates, recover history after restart. |
| 2. Separate providers | Move credentials to provider servers, verify account binding and implement consent, blocking and revocation. | Run two separately administered services. Test forged senders, replay and revoked routes. |
| 3. Telegram pilot | Use a bot, explicit opt-in and one-time account linking. | Verify two consenting test accounts, disconnect and retry handling with real updates. |
| 4. WhatsApp feasibility | Confirm permitted business use, obtain test number, validate webhook signatures and messaging rules. | Run a permitted round trip on test accounts. Stop if the proposed relay is ineligible. |
| 5. Production pilot | Define retention, abuse reporting and encryption boundaries. Use managed PostgreSQL, transactional outbox and monitored workers. | Privacy and security review, backup restore, provider failure tests and measured load report. |
| 6. Native interoperability | Publish versioned protocol, SDK and conformance suite. | Independent providers implement compatible addressing, discovery, delivery and key management. |

## Design
Start with a single Cargo project. Separate the transport, authenticated identity, routing and durable storage in code. Use a stable client request ID per sender and an ordered server cursor for reads. A successful write means stored by the relay. Device delivery and read receipts require separate evidence. Never silently switch recipients or downgrade encryption.

## Scaling decision
Measure throughput, tail latency, backlog, connection count and recovery time first. Introduce Kafka for sustained worker backlogs, Redis for proven hot reads and Kubernetes for independently scaled services. Previous capacity figures remain untested goals.

## Feasibility review before implementation

**Initial feasibility review.** The routing and retry model can be tested locally. A commercial bridge depends on provider access and approval. Meta describes opt-in interoperability in Europe for participating apps. Its business API does not grant arbitrary personal inbox access. A Telegram bot requires a user to initiate contact. No native WhatsApp to Telegram route in India is assumed.

| Risk | Decision | Remaining limitation |
|---|---|---|
| Misdelivery | Bind each local bearer token to one identity and allow only its configured peer. | Fixed pair, no global directory. |
| Duplicate submission | Unique sender and request ID, compare payload on retries. | External sends will need separate reconciliation. |
| Loss during outage | Commit to local SQLite before success, read by cursor after reconnect. | One machine, one database, no replication. |
| Privacy | Loopback only, synthetic text, no third-party traffic. | The relay sees plaintext and history persists on disk. |
| Premature infrastructure | Axum with short polling and SQLite for local demonstration. | No evidence for internet-scale performance. |
| Misleading demonstration | Use fictional networks and label acceptance precisely. | Two browser clients share the same relay and trust domain. |

## Provider references
- [Meta interoperability announcement](https://about.fb.com/news/2026/12/messaging-interoperability-whatsapp-brings-group-messaging-to-third-party-chats-in-europe/)
- [Meta WhatsApp Cloud API](https://www.postman.com/meta/whatsapp-business-platform/documentation/wlk6lh4/whatsapp-cloud-api)
- [Telegram bot restrictions](https://core.telegram.org/bots#how-are-bots-different-from-users)
