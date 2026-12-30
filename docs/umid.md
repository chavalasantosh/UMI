# UMID v1 • Identity portability experiment

A contact sends to **santosh@umi**. The switch maps that handle to a stable, opaque UUID. Consent and message records refer to that UUID. Only the currently bound provider account can access that identity through its signed gateway. Moving the binding leaves the contact’s address book unchanged.

![The same conversation after moving from Orbit to Meadow](identity.png)

## Reproduce the transfer on one laptop

1. Extract the project. Install Rust 1.88 or newer, Cargo and a native compiler. On Windows use Visual Studio C++ Build Tools with the Windows SDK. First build requires dependency downloads. Double-click **Start-Federation.cmd** or run **sh Start-Federation.sh**. In an Antigravity terminal you can instead run `cargo build --bins --locked` followed by `cargo run --locked --bin federation`. Keep that terminal open.
2. Open the private Orbit, Harbor and Meadow browser links printed by the launcher. Sign into three test accounts. Create them if needed, using different disposable passwords. In this walkthrough use **santosh@orbit**, **sanju@harbor** and **newhome@meadow**. Only use synthetic data.
3. Open **Universal ID** in Orbit. Claim **santosh@umi**. Do the same in Harbor for **sanju@umi**. Leave Meadow unclaimed. Handles stay reserved in this build.
4. In Orbit enter **sanju@umi**, type a first message and click Send. Select **santosh@umi** in Harbor and accept. Exchange a message. Note the UUID shown on the Orbit card.
5. In Meadow open **Universal ID → Move an existing ID here**, enter **santosh@umi** and click **Get code**. Keep the code private. It expires in five minutes.
6. Back in Orbit choose **Move ID**. Enter **newhome@meadow** and the code from Meadow. Check the destination carefully before confirming. This gives the destination access to your UMID conversations and the ability to act as you. Transferring back requires access to the new account.
7. Wait for Meadow to show the same UUID, handle and contact. **History** shows the two account bindings. Orbit should return to the claim screen. Enter `stop orbit` in the launcher terminal.
8. From Harbor send a new message in the existing **santosh@umi** conversation. Open **sanju@umi** on Meadow. Check both messages and reply. Enter `quit` in the terminal to shut down. The profiles persist in the [federation directory](separate-providers.md).

**Important** — Provider chats and universal conversations are separate. Only messages and permissions created within Universal ID follow the identity. A block in one system does not block the other. No automatic import, deletion, password recovery or lost-account recovery is provided. Do not use an existing profile without backing up the entire stopped federation directory.

## Protocol for another implementation

The signed SQLite switch advertises `umid-v1`. The reference Rust SDK exposes Gateway::identity and the Harbor implementation independently signs the same requests. Both submit JSON through POST /v1/identity using the [signed request profile](protocol-v1.md). Register the local account first. Provider credentials remain on the gateway. The switch derives the caller from the signed account, never from a user-supplied sender field.

| Action | Required JSON fields in addition to action | Effect |
|---|---|---|
| home | none | Return current identity or null, contact states, latest ten bindings |
| claim | handle | Allocate permanent UUID and revision 1. Identical retries by the same account return the current identity |
| offer | handle | Unbound destination asks for a short-lived code. A newer offer from that destination replaces the older one |
| cancel_offer | none | Invalidate this destination’s offer |
| move | id, revision, destination, code | Current owner confirms. Switch atomically checks and consumes proof, changes endpoint, advances revision, records history and clears competing offers |
| request, accept | id, revision, handle | Set personal consent. Accept requires the peer’s grant |
| disconnect, block, unblock | id, revision, handle | Withdraw both grants and cancel pending messages. Unblocking requires new consent |
| send | id, revision, handle, event, text | Store once per sender UUID and event. Payload changes for an existing event return conflict |
| thread | id, revision, handle | Latest 50 messages in chronological order. Optional before accepts an exclusive sequence number |
| ack | id, revision, handle, seq | Only the receiving identity can acknowledge an uncancelled message |

Example sequence for one provider after registration

```json
{"action":"claim","handle":"santosh@umi"}
```

Use the returned identity.id and identity.revision. In this example the UUID is illustrative. The other user must claim their handle and agree before a message can be stored.

```json
{"action":"request","id":"842d888c-7bf6-4663-b2bb-f3c97c95aca7","revision":1,"handle":"sanju@umi"}
```

```json
{"action":"send","id":"842d888c-7bf6-4663-b2bb-f3c97c95aca7","revision":1,"handle":"sanju@umi","event":"example-1","text":"Hello from Orbit"}
```

Handle grammar is a lowercase ASCII letter followed by 2–31 lowercase letters, digits or underscores and the suffix @umi. Event IDs are 1–128 ASCII letters, digits, underscores, dots or hyphens. Text is nonblank and at most 4,096 UTF-8 bytes. The browser acknowledges fetched messages in the selected thread. Received records software acknowledgement. It cannot prove human attention. Fetch older pages using before from an SDK client. The panel shows the latest 50 messages.

## Trust boundaries and open questions

- Identity records and plaintext history reside on one trusted SQLite switch. Changing providers updates access to these records. The sender does not need to discover the destination provider. This is a centrally managed registry with one active binding. Identity ownership still relies on the current provider’s account authentication.
- Codes are random UUIDs, stored as SHA-256 digests and bound to the requesting destination and current identity revision. A move cannot erase copies already displayed or saved by a former endpoint. No end-to-end encryption or authenticated remote transport is provided.
- Valid requests may reveal whether a handle exists through contact state. Abuse controls, independent device authorization, account recovery, data retention, identity governance and privacy review remain open. Retiring the active account can strand a handle. Move first.
- UMID is currently SQLite only. PostgreSQL tests cover the older provider protocol. All verified processes share a trusted computer and OS user. External providers have not participated. No novelty or production security claim is made.
