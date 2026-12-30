# UMI 0.32

**[OpenMLS encrypted pair](docs/openmls.md)** · Start-Secure.cmd runs the new two-party console experiment with Rust 1.94 or newer. The browser applications retain version 0.31 and store plaintext. Use only test messages.

**[Start with one ID](docs/one-id.md)** · Enter a recipient and a message. A first contact can accept or dismiss. See sdk/src/one_id.rs and tests/identity.rs for the Rust API and tests.

**[Universal ID walkthrough and protocol](docs/umid.md)** · Launch Start-Federation.cmd and open Universal ID. A stable UUID now owns the portable contact permissions and conversation history. The readable address stays the same when you move between participating local provider accounts. This experimental profile uses the SQLite switch. Keep using fictional data.

**New in 0.24** — [Run separate providers](docs/separate-providers.md). Start-Federation.cmd opens three provider services with separate accounts and databases. Start-UMI.cmd retains the combined mode described below. The two modes have independent local data. Neither can reach third-party networks.

[Run on your laptop](START-HERE.md) · [Engineering plan](UMI-Plan.md) · [Protocol](docs/protocol-v1.md) · [Lab and network tests](NETWORK.md)

![Two local accounts exchanging text](docs/messenger.png)

An address such as sanju@harbor tells the switch which provider can receive the message. Orbit and Meadow run separate instances of the reference gateway. Harbor uses the separately implemented Rust gateway under interop. The launcher runs the gateways and signed switch as local processes under one operating system user. All three provider names are fictional. The browser client is shared across providers.

## From sign-up to receipt

- The local Axum service stores a salted password verifier, issues a tab session lasting up to eight hours and rotates gateway access tokens when adding an account. The local limit is 64 accounts per provider.
- Finding a person by address enables a request. The recipient must accept before text can flow. Disconnecting or blocking removes permission. Sign out of one tab or revoke all sessions for an account.
- The sender submits an event ID through the Rust SDK. Persistent queues support retry. The receiver saves a message before acknowledgement. Repeating the same event ID does not create another copy. The UI polls while signed in.
- SQLite keeps conversations, unread indicators, stars, pins and drafts between restarts. The conversation view requests at most the latest 1,000 messages. Search and directory results are bounded. See [sign-up](docs/welcome.png) and [narrow layout](docs/mobile.png).

## Deployment boundary

This is a local engineering build. Registration and trust provisioning happen on a single machine. No independent operator, public federation, end-to-end encryption, production recovery, capacity target or third-party delivery has been verified. Do not expose the server publicly or put sensitive content in this profile. Participating apps need a compatible gateway or authorized integration. The legacy experiment is separate from Messenger. Lab archives do not encrypt Messenger.

Review [HANDOFF.md](HANDOFF.md) for test steps and outstanding work. The older network guide documents the lab and lower-level components.
