# UMI Homework — Home Testing Sandbox

This folder lets you test UMI on your own machine across **normal browser messaging**, **Telegram**, **WhatsApp**, or **any custom app/script**.

---

## Option A: Normal Browser Messaging (No external accounts needed)

If you just want to test two people messaging across separate providers on your laptop:
- Double-click **`Start-Home.cmd`** (without creating `.env`), or run `Start-Federation.cmd` in the project root.
- It opens three local providers (**Orbit**, **Harbor**, **Meadow**) in your browser. Create two test accounts (e.g. `you@orbit` and `friend@harbor`), send a request, accept, and exchange messages.

---

## Option B: Telegram ↔ WhatsApp at Home

1. **Copy the template**:
   Copy `homework/.env.example` to `homework/.env` (never commit `.env`).

2. **Telegram side (your phone)**:
   - Message `@BotFather` on Telegram → `/newbot` → copy the bot token into `TELEGRAM_BOT_TOKEN`.
   - Optionally set `TELEGRAM_ALLOWED_CHAT_ID` to your numeric Telegram ID.

3. **WhatsApp side (the other person's phone)**:
   - Create a free app in **Meta for Developers** → add **WhatsApp** → copy the temporary/system **Access Token**, **Phone Number ID**, and **App Secret** into `homework/.env`.
   - Set `WHATSAPP_PEER_PHONE` to their number (country code + digits, no `+`, e.g. `919876543210`).
   - Expose port `8795` with an HTTPS tunnel (for example `cloudflared tunnel --url http://127.0.0.1:8795`), then set the Webhook URL in Meta's dashboard to `https://<your-tunnel>/webhook` with verify token `umi-home-verify`.
   - Have the WhatsApp user message your Meta test number once (to opt in and open the 24-hour window).

4. **Run**:
   Double-click **`Start-Home.cmd`** (or run `powershell -File homework/Start-Home.ps1`).
   - In Telegram: send `/start <code>` (if not pre-linked), then `/connect friend@whatsapp`.
   - In WhatsApp: the other person sends `!accept me@telegram`.
   - Once both sides accept, normal messages flow **Telegram → UMI Switch → WhatsApp** and back!

---

## Option C: Any Other App or Script

When `Start-Home.cmd` runs, it prints the local `provider` URL (`http://127.0.0.1:<port>/v1`) and Bearer token. Any script or app can use UMI's standard HTTP API directly:
- `POST /v1/accounts/register`
- `POST /v1/consent` (`{"peer":"friend@whatsapp","allow":true}`)
- `POST /v1/send` (`{"id":"unique-id","to":"friend@whatsapp","text":"hello"}`)
- `GET /v1/inbox`
- `POST /v1/ack/<seq>`

---

## Self-Test (Offline)

Run the local loopback tests for both bridges without any external tokens:

```powershell
py -3 -m unittest discover -s homework -p "test_*.py" -v
```
