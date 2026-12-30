# UMI 0.16 | Provider network

See [LAB-GUIDE.md](LAB-GUIDE.md) for the interactive lab and [the wire profile](docs/protocol-v1.md) for the independent provider.
The product under development is a shared messaging network. A provider integrates a gateway once. The switch routes by namespace and holds messages while the recipient is offline. This internal release supports text between participating providers on a trusted machine.

## Optional encrypted archive

Use [Saved chats](docs/archive.md) to keep a read-only copy across lab runs. Saving is manual. The switch and provider databases remain temporary and unencrypted.

## Session history and delivery status

During a single lab run, the lab host retains up to 500 recent entries per account in memory. The browser reloads them using the private session link. Pending tickets are checked at the gateway, and submitted sequences are checked against the switch. Cancellation and acknowledgement come from the sender's status endpoint. The client records received rows before acknowledging and deduplicates replays by switch sequence. This view does not survive stopping the lab. The feed may show more entries until refreshed.

The browser offers Resume retries if a ticket becomes uncertain. It uses the existing ticket and route. The ordinary Retry last send control repeats an event ID and cannot reset an exhausted retry budget. An expired consent route requires a new authorization and a new message. The browser does not resend automatically on consent renewal.

## Local queue recovery

Both providers now implement local enqueue, ticket status, manual retry and consent-bound dispatch. They share the durable queue in src/outbox.rs. Each provider has its own SQLite file, identity binding and signing implementation. The Harbor wire client remains independent of the UMI SDK. Run the outage exercise in LAB-GUIDE.md. The browser demonstration controls one local switch.

## Independent process recovery

The lab launches switch, provider (Orbit) and harbor as separate child processes with distinct working directories. Both implementations serve the direct text profile. See [Harbor configuration and recovery checks](docs/harbor.md). In the lab, Stop Harbor terminates the process. Pause inbox only suspends browser polling. A stopped Harbor cannot submit local messages. Orbit can send to an already registered and consenting Harbor recipient while the switch remains online.

## When to test

Run `cargo test --workspace --locked` from this directory with Rust 1.88 or a compatible newer toolchain and a C compiler. The first build downloads dependencies. The local tests use fictional accounts. The separate PostgreSQL test below stops a switch during a conversation and verifies retries and a live reply on the original gateway. The legacy browser client exercises a different service.

For personal acceptance testing wait for the Stage 5 release candidate in UMI-Plan.md. No external messaging account is needed for the engineering tests.

## Shared PostgreSQL switch

The signed switch can use PostgreSQL as a shared backend. Multiple switch processes can operate on the same provider registry, replay records, accounts, consent grants, messages, receipts and audit history. Gateway outboxes remain in local SQLite. Existing SQLite installations retain their original default. This release does not copy existing data between backends.

### Configuration

Use a dedicated empty local development database with a role permitted to create the umi schema. Set these variables for every switch command, including approval, rotation and revocation. Keep database credentials out of gateway and client environments.

| Variable | Purpose |
|---|---|
| UMI_STORAGE | postgres for shared storage, sqlite or unset for local storage |
| UMI_PG_POOL_SIZE | Data connections per PostgreSQL switch, 1–32, default 4. Each switch also opens one notification listener. |
| UMI_PG_PORT | Local PostgreSQL TCP port |
| UMI_PG_DB | Dedicated database name |
| UMI_PG_USER | PostgreSQL login |
| UMI_PG_PASSWORD | Supply through the operator environment when required |
| UMI_AUDIENCE | Same unique network name for all switches and gateways |
| UMI_NETWORK_PORT | Distinct listener port per switch. Gateway default when UMI_SWITCH_PORTS is unset. |

The first PostgreSQL connection applies migrations/001_switch.sql under a transaction lock. A database with a conflicting audience is rejected. A PostgreSQL connection failure never silently falls back to SQLite. The database endpoint is fixed to loopback with no TLS. Only use synthetic messages on a trusted machine. PostgreSQL text rejects embedded NUL characters.

### Consistency and limitations

Each switch opens a fixed pool at startup. Size the database for all switch pools, one listener per switch and additional administrator and maintenance sessions. For example, two switches using the default pool consume ten connections before administrative commands. SQLite retains one serialized connection. A checkout waits up to 750 milliseconds and returns HTTP 503 if the pool remains busy. Connection work runs on blocking threads. Waiting for a live notification does not hold a data connection. Retry temporary failures with the same message ID.

Ordinary requests share a lock on the network instance. Provider administration, account registration and retirement, and key activation require exclusive access. A request signed by a pending key restarts validation under the exclusive lock. This avoids an in-place lock upgrade and checks the signature again before activation.

Send, consent and contact resolution lock both account rows in the same address order. Unrelated conversations can proceed while another pair is blocked. The target remains locked until commit so a live cursor cannot miss an earlier sequence due to commit order. This preserves switch sequence order, not client wall-clock submission order. Conversations sharing a busy sender or recipient can still queue behind one another. Expired nonce cleanup uses bounded batches and skips locked rows.

A committed insert publishes an address digest via LISTEN/NOTIFY. A digest may still be correlated with known addresses. Treat the database as private. Notifications contain no message bodies or credentials. On missed notifications the three-second wait timeout prompts a new authorized read.

### Automatic switch failover

On the Orbit gateway set `UMI_SWITCH_PORTS=8790,8791` to use two local switches. Up to three unique nonzero ports are supported. All must share the same PostgreSQL database and audience. Verify this before enabling the list. The gateway cannot detect independent databases with matching names. Separate SQLite databases can cause duplicate delivery or inconsistent permissions.

The gateway starts with the first port and remembers a successful fallback until another failure or restart. Each attempt signs a fresh nonce. A connection failure before submission permits another attempt. After an uncertain response or server error only reads, resolution, same-ID sends, dispatch and acknowledgements can be retried automatically. Check current state before repeating any uncertain consent or account change. HTTP 4xx responses stop retries. A request has a seven-second total budget with up to five seconds per attempt. A slow switch can exhaust the budget before all ports are tried.

The shared database remains a single point of failure. There is no database replication, sharding or multi-region availability. No capacity claim is made. The administrative CLI currently needs schema privileges. Production deployment requires separate migration privileges, transport protection, audited end-to-end protection and measured load and failure tests.

### Reproducible verification

Run cargo test --workspace --locked for the standard suite. It marks the dedicated PostgreSQL case ignored to prevent execution on an existing database. Run bash scripts/test-postgres.sh separately as a non-root user on an isolated Linux host with initdb, postgres and pg_ctl on PATH. The script creates a temporary password-authenticated cluster, starts two switches and multiple gateways, runs the dedicated test, restarts the database, checks the audit history, and cleans up. TEST_PORT overrides the temporary loopback port. The recorded run used PostgreSQL 19.0. See test-results.txt and postgres-results.txt. The PostgreSQL test sets two data connections per switch, deliberately blocks one pair, and verifies another pair can still send and acknowledge on the same switch. It exercises 32 concurrent sends, 12 consent-withdrawal races, competing activation requests and cross-switch recovery. This is a functional check. The single notification timing does not measure sustainable throughput or tail latency.

## Live message delivery

The Orbit gateway supports authenticated WebSockets between the Rust client and its local gateway. The gateway uses signed HTTP long polling to the switch. Run the current versions of all three components together. The wire format remains experimental and restricted to loopback. Test with synthetic messages.

1. Register accounts and complete mutual consent as described below. Check for live in the provider directory.
2. Open GET /v1/live as a WebSocket upgrade using the account Authorization bearer header. No account selector or query token is accepted. See sdk/README.md for the Rust API. The connection is receive-only for application data. Keep using HTTP for sends, queue tickets, acknowledgements and consent.
3. Each text frame carries one pending envelope with seq, from, id, to and text. The gateway checks the destination before writing. It advances a connection-local cursor after each write and fetches at most 100 messages per switch request.
4. Persist by switch sequence before acknowledging. A new connection starts again at the oldest pending item. Replays are expected after a disconnect before acknowledgement. Acknowledging on one device affects every connection to this account. Already transmitted frames cannot be recalled.

The switch registers waiters under the database lock after an authorized empty read. A committed send or outbox dispatch wakes the recipient's waiters. Signals carry no message bodies. A fresh signed read obtains pending rows. A three-second timeout covers lost signals. This implementation keeps one long poll per live socket, so capacity and database costs need measurement before deployment.

While the app is connected, the gateway retries transient switch errors with delays from 1 to 8 seconds. It sends pings every 15 seconds, closes unresponsive sessions and limits each frame write to five seconds. Client disconnection or gateway restart requires the app to reopen its stream. Authentication failures close the connection. Account retirement takes effect on the next signed read.

## Durable delivery at the provider

Signed gateways now offer two delivery methods. The original send method requests an immediate switch receipt. The optional enqueue method commits to the local gateway before attempting delivery. Use one method consistently for each conversation. No switch connection is needed for enqueue once the sender has resolved the consenting recipient through that gateway.

1. Both accounts register and approve one another online. The sender calls resolve to cache a version of that permission at the gateway. Repeat after any withdrawal and renewal.
2. POST /v1/outbox with the same id, to and text fields as /v1/send. The result contains a local ticket, state, attempts and nullable switch seq. Preserve the exact event ID and payload when retrying. A conflicting payload returns 409. A missing route returns 403.
3. GET /v1/outbox/{ticket} works while the switch is offline. Only the submitting account can read this receipt. Treat the ticket as local to this gateway database.
4. Once submitted, use GET /v1/status/{seq} to follow the switch receipt. Only the recipient can acknowledge it. A local ticket alone never confirms delivery.
5. After the retry limit, POST /v1/outbox/{ticket}/retry to resume an uncertain ticket on its original route. This creates no new message ID. A different route version or an ineligible state returns 409. A retry may arrive after later submissions.

| Local state | Meaning |
|---|---|
| queued | Stored locally, waiting or in flight |
| submitted | A switch sequence was returned. Query the switch for the current disposition. |
| rejected | The latest dispatch received a permanent refusal, or the local account was removed. |
| cancelled | Local retries stopped after withdrawal or retirement. Previously delivered copies cannot be recalled. |
| uncertain | Retry budget exhausted without a definitive receipt. The switch may already hold the event. |

Each signed provider uses outbox-PROVIDER-AUDIENCE.sqlite in its working directory. Preserve the database and WAL across restarts. Two workers claim jobs with 10-second leases, issue fresh signatures, and process at most one outstanding ticket per sender and recipient pair. A late result from an expired attempt cannot overwrite a newer claim. Attempts back off from 1 to 32 seconds. After 12 transient failures the ticket becomes uncertain. The local queue allows up to 1,000 waiting jobs per sender. The switch enforces the original route version, current consent and active accounts. Reconnecting after consent withdrawal does not revive a stale dispatch.

This build uses local plaintext storage, including completed tickets. There is no automatic retention policy, geographic replication or encrypted transport. A local cache can be stale until dispatch. A provider outage requires the gateway to return with its original storage. The original direct send method bypasses local ordering. Sequence numbers indicate switch storage order only. These are local reliability checks, not production throughput measurements.

## Account directory and Rust SDK

The signed switch now requires account registration before consent or messaging. Each provider asserts a local identity, and the switch assigns a stable UUID to its address. This proves only that the enrolled provider asserted the account. The switch does not independently verify the person's identity. An account ID is a reference, never a login credential.

The separate umi-sdk crate in sdk/ calls the local provider gateway. It has no SQLite or provider signing dependency. See sdk/README.md for an integration example. The SDK test runs three signed gateways and all six directed text routes. These are local reference gateways, not third-party integrations.

### Signed account workflow

1. Start with a fresh development database and follow the membership runbook below. Each gateway authenticates its own user.
2. POST /v1/accounts/register with {} on each gateway. The caller cannot specify the address. Repeating registration returns the same address and account_id.
3. Each participant independently submits consent for the other's exact address. To limit account discovery, a successful consent response only confirms receipt of the request. Requests for unknown users at a known provider are discarded. Both users must register before submitting consent.
4. POST /v1/accounts/resolve with {"peer":"bob@harbor"}. Self lookup and mutual contacts can resolve. Unapproved and missing contacts return 403. No public user search exists. The UUID is stable across approved contacts and could be correlated by them.
5. Send, receive and acknowledge as described below. A consent withdrawal removes both grants and cancels pending messages. Previously fetched copies cannot be recalled.
6. POST /v1/accounts/retire with the caller's own account_id to permanently disable that address. Provider revocation retires all its addresses. Removing a gateway credential alone does not retire an address. Providers must retire a user before releasing the name and must never assign an existing credential or live account to someone else.

Retirement removes permissions and cancels queued messages. Stored plaintext history remains on disk. This build has no erasure workflow. Existing 0.5 addresses with message or consent history are blocked from fresh registration to prevent implicit transfer. No automatic migration is provided.

## Signed membership · current engineering path

The switch keeps a live provider registry in signed.sqlite by default or in the configured PostgreSQL database. A local operator authorizes a namespace and public key. The gateway signs its requests with Ed25519 using ring. The switch accepts only accounts under that namespace. The operator is responsible for verifying the real provider and its public key through an independent channel. Proof of signing key possession alone does not verify an organization or an end user.

The switch and gateway are separate processes on a trusted machine. Use only synthetic messages. The transport is loopback HTTP and responses are unsigned. Messages are readable by the switch. No end-to-end encryption, remote deployment or real third-party participation is included. A local operator with write access to the database controls this registry.

### Operator runbook

Build all binaries using `cargo build --locked --bins`. The commands below use the built switch executable. In the operator's working directory set UMI_AUDIENCE to a unique lowercase switch name, e.g. lab-one. Set UMI_NETWORK_PORT consistently on all processes, default 8790. Keep the provider's private key outside the operator directory.

1. Run `switch serve` in the operator directory. All registry commands must run from this same directory and audience. Keep signed.sqlite separate from the older databases. No automatic migration is performed.
2. On the provider side use `switch keygen orbit.pk8` in a private directory. This creates a new PKCS#8 file and prints only its public key. The file cannot overwrite an existing key. On Unix creation requests mode 0600. Restrict access using OS permissions on other systems. Recover the public value with `switch public orbit.pk8`.
3. After independently checking the key, use `switch approve orbit PUBLIC_KEY` on the operator side. One pending key is permitted per provider. Keys cannot be reused, including after retirement.
4. Start the provider executable with UMI_PROVIDER=orbit, UMI_SIGNING_FILE pointing to its private file, UMI_AUDIENCE matching the switch and UMI_ACCOUNTS holding a JSON array of local username and secret pairs. Use unique randomly generated credentials. Leave UMI_MEMBER_KEY unset. UMI_PROVIDER_PORT defaults to a random local port printed at launch.
5. Call GET /v1/providers through the gateway with a local user bearer token. The first authenticated signed request activates the key, even if the application operation itself is refused. Repeat enrollment for other providers. No switch restart is required.
6. Rotate by generating a new file and approving its public key. Start a replacement gateway on a separate port. Activation retires the old key immediately. Move traffic to the replacement. Existing gateways do not reload keys in place. Use `switch cancel orbit` to discard a pending key before activation. For a compromised active key revoke immediately.
7. Use `switch revoke orbit` to retire all its keys, clear consent and cancel pending messages in both directions. Previously fetched copies cannot be recalled. `switch audit` shows the most recent 100 lifecycle events without message bodies. It is a local operational log, not tamper-proof evidence.

### Signature contract

The gateway sets X-UMI-Account, X-UMI-Time (Unix seconds), X-UMI-Nonce (canonical UUID) and X-UMI-Signature (unpadded URL-safe base64). The signed bytes concatenate the following values, each terminated by one LF, then the exact body bytes.

1. UMI-SWITCH/1
2. Switch audience
3. Full account address
4. HTTP method
5. Request path without query
6. Decimal timestamp
7. Nonce

The switch checks a 60-second clock window, provider scope and nonce uniqueness. Nonces persist across restarts. Each retry needs a fresh signature and nonce with the original message ID. The wire format is specific to UMI. Independent interoperability and security review remain open.

## Decisions and scope

| Question | Decision |
|---|---|
| Who authenticates users? | Each gateway holds local credentials. The switch authenticates the provider and accepts assertions only in that provider's namespace. |
| How do providers discover one another? | The operator provisions a directory. Authenticated clients can list providers and common capabilities. User lists and provider secrets stay out of the directory. |
| Who permits contact? | Both users must approve. Revocation cancels pending messages and removes both grants. |
| What does acceptance mean? | The sender first receives a pending receipt. A recipient acknowledgement marks acceptance. This does not prove that a human read it. |
| What happens during an outage? | The switch stores pending text in the configured database. When the switch is offline, direct send can return 503. The signed gateway outbox can accept previously resolved routes and retry automatically. |

The protocol is UMI-specific. [Matrix server discovery and transactions](https://spec.matrix.org/latest/server-server-api/) informed the separation of naming and delivery. UMI uses a controlled registry instead of DNS delegation. The [MIMI draft](https://datatracker.ietf.org/doc/html/draft-ietf-mimi-protocol-07) separates hub acceptance from distribution. UMI does not implement MIMI rooms, MLS or the Matrix wire protocol.

## Engineering verification

Rust 1.88 or newer with Cargo and C build tools for bundled SQLite. Run `cargo test --workspace --locked`. The independent_gateways test launches a switch and three gateway processes with random credentials in temporary storage. It exercises every direction, credential isolation, acknowledgement, offline recovery, duplicate suppression and cancellation. The offboarding test checks removal and reenrollment. See test-results.txt for the captured run.

## Historical 0.4 bearer mode for regression tests only

Use synthetic data only. Bindings are loopback HTTP. The switch stores plaintext. No end-to-end encryption, external host authentication or public deployment is configured. Protect credentials and the database. Never reuse account or provider identifiers. Do not pass provider secrets to clients.

1. Start the switch with `cargo run --locked --bin network`. UMI_MEMBERS is a JSON array of pairs of provider name and unique random secret. Configure at least two members. Leave UMI_ENDPOINTS unset. Provider names are lowercase letters, numbers and internal hyphens, up to 63 bytes. Use at least 32 random bytes encoded as hex for each credential.
2. Start one `cargo run --locked --bin provider` process per provider with UMI_PROVIDER set to its name, UMI_MEMBER_KEY to its assigned credential, and UMI_ACCOUNTS to a JSON array of local username and secret pairs. Supply only this provider's configuration. Local names exclude the @ suffix. UMI_PROVIDER_PORT defaults to an automatically selected port printed on stdout. All processes use UMI_NETWORK_PORT, default 8790.
3. Registry changes take effect when the switch restarts. Removing a member cancels pending messages involving it and clears consent. Validate the complete list before restart. The switch.sqlite database retains message history. Removing an individual local account does not perform network-wide erasure.

## HTTP contract

Use a local account bearer token at the gateway. It reconstructs the request to the fixed switch with its own credential and server-derived X-UMI-Account. Clients cannot choose the sender. JSON bodies are limited to 32 KiB.

| Method and path | Input or result |
|---|---|
| POST /v1/accounts/register | Empty JSON object. Returns the authenticated address and stable account_id |
| POST /v1/accounts/resolve | Exact peer address. Requires mutual consent or self lookup |
| POST /v1/accounts/retire | Caller account_id. Permanently reserves the address |
| GET /v1/providers | Active namespaces, common version, features, byte limit and encryption flag |
| POST /v1/consent | {"peer":"bob@harbor","allow":true} from each side with the other's address |
| POST /v1/send | {"id":"client-1","to":"bob@harbor","text":"Hello"} returns seq and state |
| GET /v1/live | Signed gateway WebSocket. Pending deliveries stream until disconnection. |
| GET /v1/inbox | First 100 pending envelopes ordered by seq. Repeated reads can return the same message. |
| POST /v1/ack/{seq} | Recipient acknowledges after durable acceptance. Repeated acknowledgement is safe. |
| GET /v1/status/{seq} | Only the sender can inspect pending, accepted or cancelled state. |

Use a unique ID per sender. Preserve it on retry. Reusing an ID for a different body or destination returns 409. A cancelled ID stays cancelled. Deduplicate receipts by switch sequence. Limit text to 4096 UTF-8 bytes. Provider presence does not verify that a particular account exists.

## Remaining release gates

The gateways share storage and a client API with separate implementations of switch requests. The new signed path has separate tests for key rotation, retirement, request scope and persistent replay rejection. Validate a separately implemented adapter, enrollment and credential rotation, account lifecycle, anti-abuse controls, message expiry, retry policies under load, encrypted delivery, external audit, load and recovery testing before any public rollout. No third-party app has been connected to this switch. Legacy-Switch.md and Legacy-Pair.md cover previous isolated paths including the separately tested Telegram adapter. UMI-Plan.md is the original historical plan.
