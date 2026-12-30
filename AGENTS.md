# UMI engineering instructions

Build a Rust interoperability network for participating messaging providers. Users should exchange messages and replies from their preferred apps with explicit consent. Each provider integrates once. Preserve a provider-neutral core. Treat Telegram and WhatsApp as possible integrations. Their participation and access are unverified.

Read HANDOFF.md before implementing the next milestone. Review the existing code and plan, identify risks, then implement and verify in the same session. Keep the project working between changes. The owner wants one hands-on acceptance session at Phase 5. Run engineering checks throughout development.

## Boundaries

- Work on the signed switch, provider and Rust SDK. The legacy browser pair and Telegram experiment are separate.
- Preserve account binding, mutual consent, revocation, nonce replay protection, duplicate detection, stable message IDs and offline recovery. Keep local account tokens at their gateway.
- Use loopback and synthetic accounts for development. Never commit secrets, databases or build output. Do not publish, send external messages or provision paid services without authorization.
- Report local tests, independently operated integrations and live provider tests separately. A switch receipt establishes storage. It cannot prove a human read the message.
- Use the lockfile. Before handoff run cargo fmt --all --check and cargo test --workspace --locked. For changes to shared storage or failover, also run bash scripts/test-postgres.sh on an isolated Linux environment with PostgreSQL tools. State exactly what ran and any blockers.
