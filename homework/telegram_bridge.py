"""UMI Home Test: Telegram Bot <-> Local UMI Provider Gateway bridge.

Uses only Python standard library. Keeps TELEGRAM_BOT_TOKEN local to this bridge
and talks to the local UMI provider gateway over loopback HTTP with a Bearer token.
"""

import json
import os
import secrets
import sys
import time
import urllib.error
import urllib.request
import uuid


class UmiClient:
    def __init__(self, base_url: str, token: str):
        self.base_url = base_url.rstrip("/")
        self.token = token

    def call(self, method: str, path: str, payload: dict | None = None):
        data = json.dumps(payload).encode("utf-8") if payload is not None else None
        headers = {"Authorization": f"Bearer {self.token}"}
        if data is not None:
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(
            f"{self.base_url}{path}", data=data, headers=headers, method=method
        )
        try:
            with urllib.request.urlopen(req, timeout=8) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as e:
            return e.code, None
        except Exception:
            return 503, None


class TelegramBot:
    def __init__(self, token: str):
        self.base = f"https://api.telegram.org/bot{token}"

    def call(self, method: str, payload: dict):
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            f"{self.base}/{method}",
            data=data,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=25) as resp:
                out = json.loads(resp.read().decode("utf-8"))
                return out.get("ok", False), out.get("result")
        except Exception:
            # Never log raw URLs or exceptions containing the bot token.
            return False, None


def handle_command(
    text: str,
    chat_id: int,
    linked_chat: int | None,
    link_code: str,
    umi: UmiClient,
    default_peer: str,
) -> tuple[int | None, str | None]:
    parts = text.strip().split(maxsplit=1)
    cmd = parts[0].lower()
    arg = parts[1].strip() if len(parts) > 1 else ""

    if cmd == "/start":
        if arg == link_code or (linked_chat == chat_id):
            return chat_id, f"Linked to UMI. Default peer: {default_peer or '(none)'}.\nCommands: /connect <addr>, /accept <addr>, /block <addr>, /unlink"
        return linked_chat, "Invalid link code."

    if linked_chat != chat_id:
        return linked_chat, "Not linked. Send /start <code> first."

    if cmd == "/unlink":
        return None, "Unlinked from UMI."

    if cmd == "/connect" and arg:
        code, _ = umi.call("POST", "/v1/consent", {"peer": arg, "allow": True})
        return linked_chat, f"Consent request to {arg}: HTTP {code}"

    if cmd == "/accept" and arg:
        code, _ = umi.call("POST", "/v1/consent", {"peer": arg, "allow": True})
        return linked_chat, f"Accepted {arg}: HTTP {code}"

    if cmd == "/block" and arg:
        code, _ = umi.call("POST", "/v1/consent", {"peer": arg, "allow": False})
        return linked_chat, f"Blocked {arg}: HTTP {code}"

    return linked_chat, "Unknown command. Use /connect <addr>, /accept <addr>, /block <addr>, or /unlink."


def main():
    bot_token = os.environ.get("TELEGRAM_BOT_TOKEN", "").strip()
    umi_url = os.environ.get("UMI_PROVIDER_URL", "").strip()
    umi_token = os.environ.get("UMI_ACCOUNT_TOKEN", "").strip()
    default_peer = os.environ.get("UMI_DEFAULT_PEER", "").strip()
    allowed_chat_raw = os.environ.get("TELEGRAM_ALLOWED_CHAT_ID", "").strip()
    allowed_chat = int(allowed_chat_raw) if allowed_chat_raw else None

    if not bot_token or not umi_url or not umi_token:
        print("Set TELEGRAM_BOT_TOKEN, UMI_PROVIDER_URL, and UMI_ACCOUNT_TOKEN.", file=sys.stderr)
        sys.exit(1)

    umi = UmiClient(umi_url, umi_token)
    bot = TelegramBot(bot_token)

    code, _ = umi.call("POST", "/v1/accounts/register", {})
    if code != 200:
        print(f"Failed to register UMI account (HTTP {code}).", file=sys.stderr)
        sys.exit(1)

    link_code = secrets.token_urlsafe(12)
    linked_chat: int | None = allowed_chat
    offset = 0

    print(f"Telegram bridge ready. Default peer: {default_peer or '(none)'}")
    if linked_chat is None:
        print(f"Send this to your Telegram bot to link: /start {link_code}")
    else:
        print(f"Pre-linked to TELEGRAM_ALLOWED_CHAT_ID={linked_chat}")

    while True:
        # 1. Poll Telegram updates
        ok, updates = bot.call(
            "getUpdates",
            {"offset": offset, "timeout": 2, "allowed_updates": ["message"]},
        )
        if ok and isinstance(updates, list):
            for u in updates:
                uid = u.get("update_id")
                if isinstance(uid, int):
                    offset = max(offset, uid + 1)
                msg = u.get("message") or {}
                chat = msg.get("chat") or {}
                frm = msg.get("from") or {}
                chat_id = chat.get("id")
                text = msg.get("text")
                if (
                    not isinstance(chat_id, int)
                    or chat_id <= 0
                    or chat.get("type") != "private"
                    or frm.get("id") != chat_id
                    or frm.get("is_bot") is True
                    or not isinstance(text, str)
                ):
                    continue
                if allowed_chat is not None and chat_id != allowed_chat:
                    continue

                if text.startswith("/"):
                    linked_chat, reply = handle_command(
                        text, chat_id, linked_chat, link_code, umi, default_peer
                    )
                    if reply:
                        bot.call("sendMessage", {"chat_id": chat_id, "text": reply})
                elif linked_chat == chat_id and text.strip():
                    if not default_peer:
                        bot.call(
                            "sendMessage",
                            {"chat_id": chat_id, "text": "No UMI_DEFAULT_PEER configured."},
                        )
                        continue
                    event_id = f"tg-{chat_id}-{uid}"
                    status, _ = umi.call(
                        "POST",
                        "/v1/send",
                        {"id": event_id, "to": default_peer, "text": text[:4096]},
                    )
                    if status != 200:
                        bot.call(
                            "sendMessage",
                            {
                                "chat_id": chat_id,
                                "text": f"UMI send failed (HTTP {status}). Make sure both sides ran /accept.",
                            },
                        )

        # 2. Poll UMI inbox and deliver to Telegram
        if linked_chat is not None:
            status, items = umi.call("GET", "/v1/inbox")
            if status == 200 and isinstance(items, list):
                for item in items:
                    seq = item.get("seq")
                    sender = item.get("from", "unknown")
                    body = item.get("text", "")
                    if not isinstance(seq, int):
                        continue
                    ok_send, _ = bot.call(
                        "sendMessage",
                        {
                            "chat_id": linked_chat,
                            "text": f"[{sender}] {body}",
                            "link_preview_options": {"is_disabled": True},
                        },
                    )
                    if ok_send:
                        umi.call("POST", f"/v1/ack/{seq}", {})

        time.sleep(0.5)


if __name__ == "__main__":
    main()
