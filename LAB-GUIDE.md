# Try UMI on one laptop

![A local Orbit and Harbor conversation](docs/lab.png)

## Start

1. Extract the entire ZIP. On Windows, install Rust 1.88 or newer using https://rust-lang.org/tools/install/ and install the Visual Studio C++ build tools with the Windows SDK if needed. Restart the terminal after setup.
2. Open the umi folder containing Cargo.toml. Double-click Start-Lab.cmd. Keep that terminal open. Internet access is needed for the first dependency download. The temporary database uses bundled SQLite. No external chat account, PostgreSQL server or Docker installation is needed.
3. If the browser stays closed, copy the full local URL from the terminal, including the part after #. Keep it private. It grants control over both test identities. Use a single tab and synthetic text.

In Antigravity, PowerShell, macOS or Linux, run these commands in the umi folder instead.

```sh
cargo build --locked --bin switch --bin provider --bin harbor --bin lab
cargo run --locked --bin lab
```

Linux and macOS also need a C compiler and linker. If the terminal says a binary is missing, build all four as shown. A fresh port and temporary folder are allocated every run.

## Five-minute experiment

1. Send from Orbit before enabling the checkboxes. The switch rejects the message.
2. Enable Allow Harbor and Allow Orbit. Click **Stop Harbor** and wait for **Provider offline**. Type Hello from Orbit and send. Note the sequence number in Switch activity.
3. Click Retry last send. The same sequence should return. Click **Start Harbor**. Expect one incoming bubble and an acknowledgement. Sequence numbers may have gaps.
4. Keep both permissions enabled and both providers running. Click **Stop switch**. The lab first resolves both approved recipients, then stops the routing process.
5. Type a message in Harbor and click **Queue**. The ticket means Harbor saved a local copy. Try **Retry last send** and check that the ticket stays the same.
6. Refresh the page while the switch is offline to verify that the queued ticket returns. Click **Stop Harbor**, then **Start Harbor**, leaving the switch offline. Click **Start switch**. Within the next few retry intervals, expect one message in Orbit and a switch sequence number on Harbor. After 12 transient failures, use **Resume retries** on the uncertain bubble once the switch is back.
7. Reply from Harbor. The other panel receives the reply. Uncheck a permission and try another send. Pending unacknowledged messages are cancelled on withdrawal. Already displayed messages remain visible.
8. To keep the conversation, click **Saved chats**, choose a retention period, enter and confirm a password of 12 or more characters, then click **Save encrypted copy**. After restarting, choose the dated copy and select **Open copy**. See [saved conversations](docs/archive.md).
9. Press Enter in the original terminal to stop all child processes and remove the temporary directory. Closing only the browser keeps the services running. Force-closing the terminal may leave processes and files behind.

## Reading the receipt under each message

| Label | Meaning |
|---|---|
| Queued locally | The sending gateway saved the text and assigned a ticket. |
| Stored by switch | The switch has the text and assigned a sequence. The recipient has yet to acknowledge it. |
| Acknowledged | The receiving app confirmed delivery. This does not indicate whether a human read the text. |
| Cancelled | Delivery was cancelled while pending. |
| Rejected | The gateway received a definitive refusal for this queued event. |
| Delivery uncertain | The gateway exhausted its retry budget without a definitive receipt. Resume the same ticket to avoid creating a second message. |

To see cancellation, pause Harbor's inbox and send from Orbit. Wait for **Stored by switch**, then uncheck **Allow Orbit** in Harbor. Orbit should show **Cancelled**. Refresh to verify the status remains visible.

## What travels over the network

The browser controls two synthetic accounts. Orbit talks to a separate provider process through the Rust SDK. Harbor is a second provider running in its own process with a separate signing key directory. It encodes and signs its own HTTP requests. Neither provider reads the other's database. Both talk to the same switch over loopback. The switch verifies the sender, enforces consent, stores text and assigns a sequence. The receiving panel polls and acknowledges messages after display. Acknowledgement does not establish human reading. Pause stops inbox polling. Stop Harbor terminates the provider process. Start Harbor launches a fresh process using its existing signing key and new local account tokens. Both processes run as your current operating-system user.

This is a local experiment. It has no end-to-end encryption or real third-party integration. The switch can read text. Refreshing restores the most recent 500 entries per side during this lab session. The activity log and pause checkboxes reset. Ending the lab clears the live session. Explicitly saved copies remain until deletion or expiry cleanup.
