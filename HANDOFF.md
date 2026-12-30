# Continue UMI from 0.32.0

**[OpenMLS encrypted pair](docs/openmls.md)** · Start-Secure.cmd runs the new two-party console experiment with Rust 1.94 or newer. The browser applications retain version 0.31 and store plaintext. Use only test messages.

Use Rust 1.94 or newer for the whole workspace. Run python scripts/verify-upstream.py and cargo test --locked --test secure in addition to the full checks below. Review secure/src/lib.rs before changing any imported code. Do not enable the feature in the browser until trust enrollment, session persistence, replay behavior after crashes and explicit opt-in have been reviewed.

**[Start with one ID](docs/one-id.md)** · Enter a recipient and a message. A first contact can accept or dismiss. See sdk/src/one_id.rs and tests/identity.rs for the Rust API and tests.

**[Universal ID walkthrough and protocol](docs/umid.md)** · Launch Start-Federation.cmd and open Universal ID. A stable UUID now owns the portable contact permissions and conversation history. The readable address stays the same when you move between participating local provider accounts. This experimental profile uses the SQLite switch. Keep using fictional data.

Review src/identity.rs, src/identity.sql and tests/identity.rs. Run cargo test --locked --test identity and python scripts/check-identity.py after building all binaries. Verify the full suite as below. Next investigate independent device authorization for transfers, loss recovery, namespace discovery and provider-independent protected content. Avoid coupling UMID to the reference Messenger UI.

**New in 0.24** — [Run separate providers](docs/separate-providers.md). Start-Federation.cmd opens three provider services with separate accounts and databases. Start-UMI.cmd retains the combined mode described below. The two modes have independent local data. Neither can reach third-party networks.

Run python scripts/federation_test.py, python scripts/check-enrollment.py and python scripts/check-federation.py after building all binaries. The last script requires Playwright and Chromium. Format the included Rust file with rustfmt --edition 2021 src/bin/messenger/federated.rs. Next, review how the switch authenticates itself to the gateway before any cross-host deployment. Keep the default loopback boundary. Verify independently operated providers, test prolonged outage recovery, address request abuse limits and review data protection.

Read AGENTS.md and START-HERE.md. Messenger is now the default launcher. src/bin/messenger.rs owns local browser sessions. Its network module starts the signed switch and child gateways. actions.rs coordinates contact permission, message sync and history. The older lab remains available independently.

Run cargo fmt --all --check, cargo build --bins --locked and cargo test --workspace --locked. Then run python scripts/verify-messenger.py for integration coverage. With Python Playwright and Chromium, run python scripts/check-messenger.py, python scripts/check-lab.py and python scripts/check-archive.py. LAB_BROWSER can point to a Chromium executable. Browser checks update screenshots. Run bash scripts/test-postgres.sh with PostgreSQL tools on a disposable Linux cluster. PostgreSQL testing concerns the switch. Messenger uses SQLite.

The next engineering priority is independent administration across hosts with authenticated transport and reviewed key provisioning. Exercise crash boundaries between provider consent updates and local database writes. Add retention, recovery, abuse controls, higher concurrency and measured load tests before a production pilot. Verify Windows launch on a Windows host. Keep official provider integrations opt-in and subject to access.

## Earlier network and lab checkpoint


Read START-HERE.md, AGENTS.md, NETWORK.md and docs/protocol-v1.md. The first independent implementation milestone passes locally. Harbor is a crate under interop with its own manifest and no UMI dependencies. The binary in src/bin/harbor.rs exposes it as a separate gateway alongside Orbit. Both use independent keys and directories under the same OS user. See docs/harbor.md for the tested failure cases. Both are operated on one machine.

Run cargo fmt --all --check and cargo test --workspace --locked. The latter includes tests/interop.rs. Run the isolated PostgreSQL script separately as documented in NETWORK.md. To repeat the optional browser check, build all binaries and run python scripts/check-lab.py with Python Playwright and Chromium installed. LAB_BROWSER can select a Chromium executable. This refreshes docs/lab.png.

## Verified in 0.16

The optional archive saves independent encrypted snapshots of both views. Read docs/archive.md. Run python scripts/check-archive.py with Playwright and Chromium after building all binaries. This uses a temporary directory for two lab launches, checks recovery and password changes, then deletes the saved copy. The earlier messaging and outage browser suite remains scripts/check-lab.py.

## Verified in 0.15

The host maintains bounded session history, exposes per-message status, and restores queued tickets after refresh. Chromium checks exercise offline reload, provider restart, acknowledgement, cancelled delivery and manual recovery from 12 failed attempts. The test accelerates retry timing in an isolated disposable SQLite file. Normal program timing is unchanged. Use scripts/check-lab.py only with the local test lab. Its Python environment needs sqlite3 and Playwright.

## Verified in 0.14

Harbor supports the local outbox and consent-bound dispatch. Run cargo test --locked --test network to exercise both implementations during an outage, including provider restart, replacement of its signing key, ordered delivery and rejection of a stale ticket after consent renewal. The browser has separate switch and Harbor process controls. The current account and database separation is local to a single test operator.

## Suggested next milestone

Verify independent administration using distinct OS accounts and private key directories on a suitable host. Exercise credential rotation without sharing an operator account. Exercise archive concurrency, expiry and restore policies under an independently reviewed deployment model. Audit the network boundary before enabling external endpoints. Keep the lab on loopback. Preserve the user-facing demo.

## Following milestones

Validate an official opt-in adapter against a provider-approved test account. Add a second eligible integration and a usable interface. Review encryption boundaries, abuse controls, retention, backup restoration and load behavior before Phase 5. Document the exact supported routes. Universal coverage depends on provider participation.
