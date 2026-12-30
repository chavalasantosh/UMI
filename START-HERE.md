# UMI 0.32 · Local walkthrough

**[OpenMLS encrypted pair](docs/openmls.md)** · Start-Secure.cmd runs the new two-party console experiment with Rust 1.94 or newer. The browser applications retain version 0.31 and store plaintext. Use only test messages.

**[Start with one ID](docs/one-id.md)** · Enter a recipient and a message. A first contact can accept or dismiss. See sdk/src/one_id.rs and tests/identity.rs for the Rust API and tests.

**[Universal ID walkthrough and protocol](docs/umid.md)** · Launch Start-Federation.cmd and open Universal ID. A stable UUID now owns the portable contact permissions and conversation history. The readable address stays the same when you move between participating local provider accounts. This experimental profile uses the SQLite switch. Keep using fictional data.

**New in 0.24** — [Run separate providers](docs/separate-providers.md). Start-Federation.cmd opens three provider services with separate accounts and databases. Start-UMI.cmd retains the combined mode described below. The two modes have independent local data. Neither can reach third-party networks.

Use fictional accounts, disposable passwords and sample messages. Anyone with access to the underlying files can read message content. This build runs on one laptop.

## Windows

1. Extract the entire ZIP to a short, writable path such as C:\Dev. Keep the umi folder together.
2. Install [Rust](https://rust-lang.org/tools/install/) 1.88 or newer with Cargo, Visual Studio C++ Build Tools and the Windows SDK. Reopen your terminal after installation.
3. Double-click **Start-UMI.cmd** in the umi folder. The first build downloads dependencies and can take several minutes. Keep the terminal open. If the browser stays closed, copy the entire private URL printed by the program, including the part after #. Do not share it.
4. When finished, press Enter in the terminal. Restart with the launcher to reopen the same accounts. Each run has a new private URL.

## Antigravity or another terminal

Open the extracted umi folder. Run both commands there. Linux and macOS users can also run `sh Start-UMI.sh` and open the printed link. You need Rust and a native C compiler. SQLite is bundled.

```sh
cargo build --locked --bin switch --bin provider --bin harbor --bin messenger
cargo run --locked --bin messenger
```

## Follow a message across providers

1. Create Santosh with username **santosh** and provider **@orbit**. Use a unique test password with at least 12 characters. The directory checkbox is optional.
2. Click **Open a second account tab**. Create Sanju with username **sanju** and **@harbor** there. Leave both tabs open.
3. From Santosh's tab choose **+**, type **sanju@harbor**, choose the result and click **Send request**. An unlisted user can still be found by exact address.
4. In Sanju's **Requests**, select Santosh and click **Accept**. Exchange a text and a reply. Delivered means the receiving software acknowledged the message. It says nothing about whether a person read it.
5. Sign Sanju out. Send another message from Santosh. Wait for the Sent label, then stop the app with Enter. Restart and sign in as Sanju. The queued text should arrive once. Check the sender's status after signing back in.
6. From the chat menu block Santosh. New sends should stop. Unblocking requires a fresh request and acceptance. Add a third account at **@meadow** to try a different route.

## Storage and troubleshooting

- Windows stores this profile under `%LOCALAPPDATA%\.umi-messenger`. Linux and macOS use `~/.umi-messenger`. Back up the whole folder only while stopped. It contains private keys, plaintext messages and account data. Keep it out of source control and shared drives. No password reset is implemented.
- Run one instance per profile. Set UMI_MESSENGER_DIR to a new absolute folder before launch for an isolated profile. If a tab loses connection, check the terminal and reopen the current full link. Signing in again is required after a restart or session expiry.
- Use **Start-Lab.cmd** for the separate outage simulator. Its encrypted snapshots apply only to that simulator. See [LAB-GUIDE.md](LAB-GUIDE.md).
