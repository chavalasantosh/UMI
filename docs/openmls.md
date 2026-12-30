# UMI 0.32 • Two-party OpenMLS integration

## Which program should I run?

| Launcher | What runs | Message storage |
|---|---|---|
| Start-Secure.cmd | Two test endpoints in one console, two gateway processes, one switch | MLS packets on a temporary SQLite switch. Console shows plaintext |
| Start-Federation.cmd | Existing 0.31 browser workflow with three providers | Persistent plaintext |
| Start-UMI.cmd | Existing combined browser workflow | Persistent plaintext |

Only the console experiment uses the new encryption code. Use disposable sample text. No external chat account is needed. The two console participants are simulated on one laptop. The purpose is to verify the protocol integration before enabling it in an app.

## Run the encrypted pair

1. Extract the whole ZIP to a writable directory with a short path. In Antigravity open the umi folder. Install Rust 1.94 or newer and a native compiler. Windows needs Visual Studio C++ Build Tools and the Windows SDK. The first build needs internet access for dependencies beyond the bundled OpenMLS packages.
2. On Windows open **Start-Secure.cmd**. On Linux or macOS run **sh Start-Secure.sh**. Keep the console open. Two synthetic messages go through automatically.
3. Type a sample message, press Enter and watch the receiving endpoint open the packet. The next line sends from the other endpoint. The console displays the first 48 characters of the relay packet and the entire local plaintext. Press Enter on an empty line to stop. The fixture removes its temporary directory during normal shutdown. No keys persist for a later session.

Manual commands from the project root

```sh
cargo build --locked --bin provider --bin harbor --bin switch
cargo run --locked --example secure_pair
```

## What was reused

The six packages under upstream are the complete source payloads from the specified crates.io releases. The root Cargo manifest selects these local paths with patch.crates-io. The other Cargo dependencies remain registry dependencies. The OpenMLS license is in upstream/LICENSE-OpenMLS. The import inventory contains the original archive hashes and per-file checksums. All six record upstream commit b6ba93c45caede1161d2397e1d346b819ba53d1c at https://github.com/openmls/openmls.

| Package | Version | Role |
|---|---|---|
| openmls | 0.10.0 | Group creation, Welcome handling, application encryption and message processing |
| openmls_basic_credential | 0.7.0 | Credential signatures |
| openmls_rust_crypto | 0.7.0 | Cryptographic provider |
| openmls_memory_storage | 0.7.0 | In-memory session state |
| openmls_traits | 0.7.0 | Provider interfaces |
| openmls_serialization_helpers | 0.1.1 | Serialization helpers |

The registry package versions and declared licenses appear in dependencies.csv. This includes development and target-specific packages. The inventory is a starting point for license review. It does not establish security or license compatibility for a binary distribution.

## Where UMI changes belong

- **secure/src/lib.rs** binds a UMI handle to an expected credential and signing key, enforces two participants, wraps OpenMLS messages for the UMI inbox and rejects plaintext in the encrypted session. Keep application-specific changes here first.
- **examples/secure_pair.rs** runs the two-user flow against local Orbit and Harbor gateways. This trusted fixture supplies public keys directly and automatically accepts the test invitation. A deployed app must authenticate the peer-to-key association independently and ask the user for consent.
- **tests/secure.rs** covers retries, consent, switch and gateway restart with both client sessions resident, message integrity and rejection cases, sender mismatch, replay, blocking, packet size and database inspection.
- **upstream/** stays at the imported baseline. Use Python 3.11+ to run `python scripts/verify-upstream.py` from the project root to check changes. For deliberate forks preserve attribution, document the reason, keep a diff against the baseline and rerun compatibility tests. Do not edit the hash manifest simply to make a change pass. A local comparison cannot authenticate a modified manifest.
- **scripts/dependency-inventory.py** rebuilds dependencies.csv from Cargo metadata and Cargo.lock. Recheck notices, changes and advisories for every release before distribution.

## Packet flow and boundaries

After local registration, one endpoint creates a single-use key package. The first packet waits for consent. After acceptance the other endpoint verifies the package against a pre-established pin, creates a two-member MLS group and returns a Welcome with its ratchet tree. The joining endpoint checks the expected sender, membership and its own signing key. Both endpoints now exchange private MLS application messages. The switch routes text-safe frames prefixed umi.mls1.k., umi.mls1.w. or umi.mls1.d. It still sees routing identifiers, approximate size, timing and packet type. The test inspects the letters table. It does not cover every possible operating-system log or memory copy.

The console allows 2,048 UTF-8 bytes per application message. Packets must fit the original 4,096-byte UMI text limit. Retry an uncertain submission with the same Packet object. Re-encrypting creates a new event. A production client needs transactional persistence of MLS state, pending ciphertext and acknowledgement state. The demonstration assumes an ordered single conversation and uses no durable client recovery.

A portable handle does not automatically move device keys. Device enrollment, independent trust verification, durable encrypted storage, device loss, key changes, multi-device synchronization and integration with the browser remain open. No production security audit has been performed. Do not use this console for sensitive conversations.
