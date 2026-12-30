# Harbor text gateway

Build with `cargo build --locked --bin harbor`. The standalone gateway reads a local account table and a provider signing key. It does not open the switch database. The Rust implementation of the signed wire protocol resides in the interop crate. The executable exposes a loopback HTTP interface using the same direct text routes as the original gateway.

| Environment variable | Meaning |
|---|---|
| UMI_AUDIENCE | Network name shared with the switch |
| UMI_NETWORK_PORT | Single nonzero loopback switch port |
| UMI_PROVIDER | Approved provider namespace |
| UMI_SIGNING_FILE | Path to the provider PKCS#8 key matching the approved public key |
| UMI_PROVIDER_PORT | Local listener port. Zero chooses a free port printed to stdout. |
| UMI_ACCOUNTS | JSON array of pairs of local username and unique random bearer token, 32–256 visible ASCII characters |

The lab provisions configuration automatically. For a separate operator, generate the key in the provider's private directory using switch keygen, supply only the public key to the switch administrator for approval, and set the above variables for the Harbor process. Never give Harbor database credentials. Keep the listener on the trusted host. The lab uses a shared OS identity, so the directories alone do not provide access isolation from sibling processes.

Each client authenticates with a bearer token. Harbor determines the account from that token, rejects extra fields on send and consent requests, and signs fresh requests according to [the wire profile](protocol-v1.md). Registration, consent, direct send, inbox, acknowledgement and status are supported. Both gateways support account resolution, local outbox tickets and queued delivery. Switch failover, retirement and live WebSockets remain specific to Orbit.

## Keeping a message during a switch outage

Resolve the recipient after mutual consent while connected. Use the SDK enqueue method with a stable event ID, then poll ticket on the same gateway. Preserve the gateway working directory across restarts, including SQLite WAL files. A submitted ticket proves switch storage. Use the switch status endpoint with its sequence number for recipient acknowledgement. The browser lab deletes its temporary directory at normal shutdown.

The worker uses the route version recorded at enqueue. Withdrawal by the local sender cancels pending tickets after the switch confirms the withdrawal. A recipient withdrawal invalidates the route at the switch even if permission is later restored. A stale dispatch is rejected. Use a new event ID only for a genuinely new message after resolving the route again.

The automatic retry budget, ordering limits and uncertain ticket handling are described in README.md. Run cargo test --locked --test network to check recovery under a replacement key for both sender implementations.

## Reproduce the checks

Run `cargo test --locked --test interop`. The test harness provisions new keys, separate temporary directories, new tokens and loopback ports. The same scenario runs with the provider executables assigned to the opposite namespaces. It checks both directions, permission refusal, isolation between users, offline retrieval, replay after an unacknowledged read, conflict handling, duplicate suppression across restarts, withdrawal and provider revocation.

The lost-response case uses a test relay that confirms upstream storage internally and withholds the response. The test cancels the waiting client, restarts the sending provider and resubmits the identical message ID and body. It verifies one sequence number, one inbox entry and an accepted receipt. The test retains the event in memory. Applications must persist their own outbound IDs and payloads to recover after an application crash.

Run the optional browser test in HANDOFF.md to check stopping and restarting Harbor from the control panel. The browser restores the last 500 entries per side from the running lab host after a page reload. Unacknowledged deliveries remain at the switch. All traffic in the lab is local plaintext.
