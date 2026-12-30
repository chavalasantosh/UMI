# UMI · Interoperability infrastructure · Engineering source

This is an internal development checkpoint. No user acceptance test is due. The goal is a network that any participating provider can join once. The original paired clients remain a separate regression fixture.

## Architecture decision
Evaluate [Matrix federation](https://matrix.org/docs/guides/introduction/) for operational cross-server exchange and track [IETF MIMI](https://datatracker.ietf.org/doc/draft-ietf-mimi-protocol/) for encrypted messaging between providers. Neither is implemented here. Keep common governance (provider registry, conformance, discovery, abuse rules and revocation) separate from delivery. Avoid making a central service read private conversations in production.

## Internal development
Rust 1.88, Cargo and C compiler required. Use cargo test --locked. For the network service, set UMI_ENDPOINTS to a JSON array of pairs, each containing an address and a separate random secret of at least 32 printable ASCII characters. Use unique lowercase user@provider names. Keep secrets outside version control. Run cargo run --locked --bin network. Binds 127.0.0.1 on UMI_NETWORK_PORT or 8790. Test data only. Plaintext network.sqlite persists in the current directory. Never reuse names for different people. No production key management or verified identity discovery yet.

Each request uses an endpoint-specific bearer credential. JSON API under /v1
- POST consent with peer and allow. Both sides must allow. Revocation clears both grants and cancels pending messages.
- POST send with id, to and text. Origin comes from authentication. Reuse the same id and payload on retry.
- GET inbox returns up to 100 pending envelopes. POST ack/{seq} after destination acceptance. GET status/{seq} as sender. Use seq to deduplicate retries.

src/lib.rs defines the adapter contract and common router. The JSON implementation is the current wire format. Tests exercise six directions on one local switch using three synthetic identities. They do not prove interoperability with real apps.

## Separate paired provider path
See Legacy-Pair.md. The optional Harbor client uses UMI_TELEGRAM_TOKEN from the environment and requires a dedicated bot with no webhook. Only enable for authorized accounts. After pairing, Link Telegram issues a short-lived command for the owner's private chat. Future incoming messages are forwarded. Use /unlink to disconnect. Running without a token removes the link. Messages already in flight may arrive. Retries can duplicate Telegram sends. Local tests simulate Bot API responses. No live validation or connection to the generic switch yet.

## Release gates
Replace static enrollment with verified provider and device registration, agree on identity discovery and protocol versions, prove cross-implementation routing, integrate real approved adapters, test account removal and recovery, implement audited end-to-end protection and transparent bridge boundaries, and complete abuse controls, operations, independent review and measured load tests before public release.
