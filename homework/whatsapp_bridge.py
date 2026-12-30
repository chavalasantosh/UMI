"""UMI Home Test: WhatsApp Business Cloud API <-> Local UMI Provider Gateway bridge.

Uses only Python standard library. Verifies Meta X-Hub-Signature-256 on webhooks,
keeps WHATSAPP_ACCESS_TOKEN local to this bridge, and routes via local UMI provider.
"""

import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request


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


def verify_signature(app_secret: str, body: bytes, header_value: str | None) -> bool:
    if not app_secret:
        return False
    if not header_value or not header_value.startswith("sha256="):
        return False
    expected = "sha256=" + hmac.new(
        app_secret.encode("utf-8"), body, hashlib.sha256
    ).hexdigest()
    return hmac.compare_digest(expected, header_value)


def send_whatsapp_text(
    access_token: str, phone_number_id: str, to_phone: str, text: str
) -> bool:
    url = f"https://graph.facebook.com/v21.0/{phone_number_id}/messages"
    payload = {
        "messaging_product": "whatsapp",
        "to": to_phone,
        "type": "text",
        "text": {"body": text[:4096]},
    }
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": f"Bearer {access_token}",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            return 200 <= resp.status < 300
    except Exception:
        return False


def make_handler(
    verify_token: str,
    app_secret: str,
    allowed_phone: str,
    umi: UmiClient,
    default_peer: str,
):
    class WebhookHandler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            # Suppress noisy default logging
            pass

        def do_GET(self):
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path != "/webhook":
                self.send_response(404)
                self.end_headers()
                return
            qs = urllib.parse.parse_qs(parsed.query)
            mode = qs.get("hub.mode", [""])[0]
            token = qs.get("hub.verify_token", [""])[0]
            challenge = qs.get("hub.challenge", [""])[0]
            if mode == "subscribe" and hmac.compare_digest(token, verify_token):
                body = challenge.encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "text/plain")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            else:
                self.send_response(403)
                self.end_headers()

        def do_POST(self):
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path != "/webhook":
                self.send_response(404)
                self.end_headers()
                return
            length = int(self.headers.get("Content-Length", "0"))
            if length <= 0 or length > 131072:
                self.send_response(400)
                self.end_headers()
                return
            body = self.rfile.read(length)
            sig = self.headers.get("X-Hub-Signature-256")
            if not verify_signature(app_secret, body, sig):
                self.send_response(403)
                self.end_headers()
                return
            try:
                data = json.loads(body.decode("utf-8"))
            except Exception:
                self.send_response(400)
                self.end_headers()
                return

            for entry in data.get("entry", []):
                for change in entry.get("changes", []):
                    value = change.get("value") or {}
                    for msg in value.get("messages", []):
                        if msg.get("type") != "text":
                            continue
                        sender_phone = str(msg.get("from", "")).strip()
                        if allowed_phone and sender_phone != allowed_phone:
                            continue
                        text = (msg.get("text") or {}).get("body", "")
                        msg_id = str(msg.get("id", "")).strip()
                        if not text.strip() or not msg_id:
                            continue
                        # Safe event ID for UMI (ASCII alnum, _, ., -)
                        safe_id = "wa-" + "".join(
                            c if (c.isalnum() or c in "_.-") else "_" for c in msg_id
                        )[:120]
                        if text.strip().lower().startswith("!accept "):
                            peer = text.strip().split(maxsplit=1)[1]
                            umi.call("POST", "/v1/consent", {"peer": peer, "allow": True})
                        elif text.strip().lower().startswith("!block "):
                            peer = text.strip().split(maxsplit=1)[1]
                            umi.call("POST", "/v1/consent", {"peer": peer, "allow": False})
                        elif default_peer:
                            umi.call(
                                "POST",
                                "/v1/send",
                                {"id": safe_id, "to": default_peer, "text": text[:4096]},
                            )

            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"OK")

    return WebhookHandler


def inbox_loop(
    umi: UmiClient, access_token: str, phone_id: str, peer_phone: str
):
    while True:
        status, items = umi.call("GET", "/v1/inbox")
        if status == 200 and isinstance(items, list):
            for item in items:
                seq = item.get("seq")
                sender = item.get("from", "unknown")
                body = item.get("text", "")
                if not isinstance(seq, int):
                    continue
                if send_whatsapp_text(access_token, phone_id, peer_phone, f"[{sender}] {body}"):
                    umi.call("POST", f"/v1/ack/{seq}", {})
        time.sleep(0.5)


def main():
    access_token = os.environ.get("WHATSAPP_ACCESS_TOKEN", "").strip()
    phone_id = os.environ.get("WHATSAPP_PHONE_NUMBER_ID", "").strip()
    app_secret = os.environ.get("WHATSAPP_APP_SECRET", "").strip()
    verify_token = os.environ.get("WHATSAPP_VERIFY_TOKEN", "umi-home-verify").strip()
    peer_phone = os.environ.get("WHATSAPP_PEER_PHONE", "").strip()
    port = int(os.environ.get("WHATSAPP_WEBHOOK_PORT", "8795"))
    umi_url = os.environ.get("UMI_PROVIDER_URL", "").strip()
    umi_token = os.environ.get("UMI_ACCOUNT_TOKEN", "").strip()
    default_peer = os.environ.get("UMI_DEFAULT_PEER", "").strip()

    if not all([access_token, phone_id, app_secret, peer_phone, umi_url, umi_token]):
        print(
            "Set WHATSAPP_ACCESS_TOKEN, WHATSAPP_PHONE_NUMBER_ID, WHATSAPP_APP_SECRET, "
            "WHATSAPP_PEER_PHONE, UMI_PROVIDER_URL, and UMI_ACCOUNT_TOKEN.",
            file=sys.stderr,
        )
        sys.exit(1)

    umi = UmiClient(umi_url, umi_token)
    code, _ = umi.call("POST", "/v1/accounts/register", {})
    if code != 200:
        print(f"Failed to register UMI account (HTTP {code}).", file=sys.stderr)
        sys.exit(1)

    t = threading.Thread(
        target=inbox_loop,
        args=(umi, access_token, phone_id, peer_phone),
        daemon=True,
    )
    t.start()

    handler = make_handler(verify_token, app_secret, peer_phone, umi, default_peer)
    server = ThreadingHTTPServer(("127.0.0.1", port), handler)
    print(f"WhatsApp webhook listening on http://127.0.0.1:{port}/webhook")
    print(f"Default UMI peer: {default_peer or '(none)'}")
    server.serve_forever()


if __name__ == "__main__":
    main()
