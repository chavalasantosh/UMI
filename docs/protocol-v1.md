# UMI-SWITCH/1 local direct text profile

The operator sets UMI_AUDIENCE, runs switch keygen FILE privately per provider and approves the printed public key with switch approve NAME PUBLIC. Use the same operator directory for the SQLite switch commands. Only the corresponding provider holds its PKCS#8 key. A valid signed request activates a pending key. To disable the provider run switch revoke NAME. Provider and audience names use 1–63 lowercase ASCII letters, digits or internal hyphens. Account addresses use local@provider with 1–128 lowercase ASCII letters, digits, dots, underscores or hyphens in the local part.

## Request bytes

Send HTTP to the configured loopback switch. Never forward local bearer tokens. Use the literal path without URL escapes or query. For POST send application/json encoded as UTF-8. GET has an empty body. Sign the following seven lines including the LF after the nonce, then the exact transmitted body bytes without any additional separator. Use no CR characters in the prefix.

```text
UMI-SWITCH/1
<audience>
<account>
<uppercase method>
<absolute path>
<decimal Unix seconds>
<lowercase hyphenated UUID>
```

Set x-umi-account, x-umi-time and x-umi-nonce to those same field values. Set x-umi-signature to the Ed25519 signature over the assembled bytes encoded as unpadded URL-safe Base64. Each attempt uses a fresh UUID. Timestamp skew may be at most 60 seconds. The provider namespace scopes nonce reuse. See request-v1.txt for exact synthetic bytes with no trailing LF. Its timestamp is fixed for testing. Run cargo test -p harbor-provider signed_fixture to verify framing.

## Operations

All routes start with /v1/. A successful operation returns HTTP 200 and JSON.

| Method and suffix | Input | Result |
|---|---|---|
| POST accounts/register | {} | address and account_id |
| POST consent | {"peer":"a@orbit","allow":true} | requested records intent. Both registered accounts must allow each other. False withdraws permission and cancels pending messages. |
| POST send | {"id":"1","to":"a@orbit","text":"hi"} | seq and state |
| GET inbox | empty | Up to 100 pending messages ordered by seq with from, to, text and id |
| POST ack/{seq} | {} | accepted true for the recipient. Repeating an accepted acknowledgement is safe. |
| GET status/{seq} | empty | Sender sees state pending, accepted or cancelled |

Use different sender and destination addresses. Text must contain non-whitespace content and fit 4096 UTF-8 bytes. IDs use 1–128 ASCII letters, digits, dots, underscores or hyphens. On uncertain delivery reuse the sender, ID, destination and text with a fresh signature. Changing the payload under a used sender ID gives 409. Deduplicate received seq values in persistent storage before acknowledging in a durable client.

HTTP 400 signals malformed input, 401 missing authentication fields, 403 denied access, 409 conflict and 503 temporary unavailability. Treat transport errors and 5xx as uncertain outcomes. Avoid blind retries of consent or lifecycle changes. Do not send private data over this unencrypted experimental profile.

## Consent-bound queued delivery

POST /v1/accounts/resolve with {"peer":"a@orbit"} after both sides grant consent. Save the returned route_version for that exact sender and peer. The signed provider sends POST /v1/dispatch with {"route_version":"<saved version>","event":{"id":"1","text":"hi","to":"a@orbit"}}. Use the same event and version with a new nonce for each attempt. The switch checks current permissions and version before submission. Never silently upgrade a pending job to a newer route. The local outbox API is documented in README.md and does not forward local bearer tokens.
