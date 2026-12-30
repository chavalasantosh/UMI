# Run three separate messaging services

This mode uses the Rust Messenger client on three different browser origins. Each service owns one address namespace and its own login database, sessions, contact state, drafts, local message history and gateway. A local switch holds the provider registry, grants and delivery queue. Harbor signs requests with the separate implementation in interop. Orbit and Meadow use the reference gateway. All processes run as the same OS user in the bundled walkthrough.

## One laptop

1. Open the extracted umi directory. Use Rust 1.88 or later, Cargo and a native compiler. On Windows install Visual Studio C++ Build Tools and the Windows SDK. Internet is needed to fetch dependencies the first time.
2. Double-click **Start-Federation.cmd** on Windows. On Linux or macOS run `sh Start-Federation.sh`. In Antigravity use the terminal commands below. Keep the terminal open.
3. Each provider gets its own private browser URL. Open the Orbit and Harbor links including the fragments if the browser does not open automatically. Only share synthetic data. The links change on restart.
4. Create **santosh** at Orbit and **sanju** at Harbor. Use separate disposable passwords of at least 12 characters. These profiles are separate from the original Messenger. An existing combined profile is left alone.
5. From Orbit use **+** and enter **sanju@harbor**. Select the address and send a request. On Harbor open **Requests**, select **santosh@orbit** and accept. Exchange a message and reply. Try the same flow with a Meadow account.
6. In the terminal enter `stop harbor`. Leave the Orbit window open. Send another message to Sanju and wait for **Sent**. Orbit can still talk to Meadow. Enter `start harbor`, open the new Harbor URL and sign in again. Confirm the text appears once and the sender sees **Delivered**. This means recipient software acknowledgement.
7. Enter `status` to see running Messenger processes, `restart orbit` to cycle a service, or `quit` to close all processes. Use the new URL after a restart. An empty command also exits.

```sh
cargo build --bins --locked
cargo run --locked --bin federation
```

![Harbor receiving a message from Orbit](federation.png)

## Storage and limits

The supervisor uses %LOCALAPPDATA%\.umi-federation on Windows and ~/.umi-federation elsewhere. Set UMI_FEDERATION_DIR to an absolute directory to use another profile. Keep this whole directory private. It includes private keys, plaintext messages and account data. Stop all processes before copying it. Never mix profiles or replace one relay database in isolation. This launcher enrolls the three local public keys automatically. The operator instructions below use explicit approvals.

Only an exact remote address produces a candidate. Candidates are generated locally. A match does not confirm the account exists. Remote names come from the address. Only accounts in the same service can browse its opt-in directory. A declined, blocked or unknown remote request can remain marked sent on the initiating side. Cancel it before retrying. A disconnected pair needs fresh consent. The browser polls while signed in. During a switch outage keep the application open and wait for connectivity before trying new actions. No public endpoint, cross-host authentication, independent operating organization, third-party messaging service or production capacity is claimed.

## Manual enrollment on a trusted development host

For a separately launched provider use the same binaries without the federation supervisor. The switch operator gets only the public key. The following Bash example assumes a new private working directory and an unused loopback port. Start in the umi source folder after building all binaries. Keep the same session for all commands. This bypasses automatic enrollment and uses separate paths per role.

```bash
set -eu
umask 077
bin="$PWD/target/debug"
root="$(mktemp -d)"
echo "Retain this private path for the test $root"
mkdir "$root/relay"
export UMI_NO_BROWSER=1 UMI_NETWORK_PORT=18790 UMI_STORAGE=sqlite UMI_AUDIENCE=messenger
for provider in orbit harbor; do
  export UMI_NODE="$provider" UMI_MESSENGER_DIR="$root/$provider"
  "$bin/messenger" enroll > "$root/$provider.pub"
  (cd "$root/relay" && "$bin/switch" approve "$provider" "$(cat "$root/$provider.pub")")
done
unset UMI_NODE UMI_MESSENGER_DIR
(cd "$root/relay" && exec "$bin/switch" serve) &
relay_pid=$!
echo "Use a separate terminal for each provider with bin and root set to $bin and $root"
```

In each of two other terminals set bin and root to the printed absolute directories, then run one of these lines. Wait until the switch has printed its address before signing up.

```bash
UMI_NETWORK_PORT=18790 UMI_NODE=orbit UMI_MESSENGER_DIR="$root/orbit" "$bin/messenger"
UMI_NETWORK_PORT=18790 UMI_NODE=harbor UMI_MESSENGER_DIR="$root/harbor" "$bin/messenger"
```

Press Enter in each Messenger terminal before stopping the switch with `kill "$relay_pid"` from its original shell. For a later run reuse the original keys, profile paths and switch database. Skip the enrollment and approval loop. Never copy private keys to the relay. An approval failure can leave a local account reserved. Once enrollment is fixed use Sign in with the same credentials.

## Contact protocol

The signed GET /v1/contacts endpoint returns a JSON array of incoming grants for the authenticated active account, ordered by peer. Each entry carries peer and mutual fields. An outgoing-only request is absent. The switch refuses an oversized list above 1,024 incoming grants to avoid reconciling an incomplete result. Both SQLite and PostgreSQL implement this operation.

Remote consent changes first commit an intent in the interrupted table. On an ambiguous failure the next authenticated action withdraws both grants and keeps a blocking decision when applicable. Users must agree again. Synchronization resolves mutually approved routes before enabling the outbox. A recipient commits a copy locally before acknowledging. Pending deliveries are cancelled on withdrawal. This recovery path applies to cross-provider requests in separate mode. The older combined mode keeps its original local contact flow.
