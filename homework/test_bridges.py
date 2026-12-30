"""Local loopback self-tests for homework bridges (zero external network calls)."""

import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import unittest
import urllib.error
import urllib.request

import telegram_bridge as tg
import whatsapp_bridge as wa


class MockUmiState:
    def __init__(self):
        self.sent = []
        self.consents = []


def start_mock_umi(state: MockUmiState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            length = int(self.headers.get("Content-Length", "0"))
            body = json.loads(self.rfile.read(length).decode("utf-8")) if length else {}
            if self.headers.get("Authorization") != "Bearer test-token-123456789012345678901234":
                self.send_response(401)
                self.end_headers()
                return
            if self.path == "/v1/consent":
                state.consents.append(body)
            elif self.path == "/v1/send":
                state.sent.append(body)
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b'{"ok":true}')

    srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


class BridgeTests(unittest.TestCase):
    def test_telegram_commands_and_consent(self):
        state = MockUmiState()
        srv = start_mock_umi(state)
        try:
            client = tg.UmiClient(
                f"http://127.0.0.1:{srv.server_port}",
                "test-token-123456789012345678901234",
            )
            linked, reply = tg.handle_command(
                "/start wrong", 100, None, "secret", client, "friend@whatsapp"
            )
            self.assertIsNone(linked)
            self.assertIn("Invalid", reply)

            linked, reply = tg.handle_command(
                "/start secret", 100, None, "secret", client, "friend@whatsapp"
            )
            self.assertEqual(linked, 100)
            self.assertIn("Linked", reply)

            linked, _ = tg.handle_command(
                "/connect friend@whatsapp", 100, linked, "secret", client, "friend@whatsapp"
            )
            self.assertEqual(
                state.consents, [{"peer": "friend@whatsapp", "allow": True}]
            )
        finally:
            srv.shutdown()

    def test_whatsapp_webhook_signature_and_forward(self):
        state = MockUmiState()
        umi_srv = start_mock_umi(state)
        secret = "test-app-secret"
        verify = "test-verify-token"
        umi_client = wa.UmiClient(
            f"http://127.0.0.1:{umi_srv.server_port}",
            "test-token-123456789012345678901234",
        )
        handler = wa.make_handler(
            verify, secret, "919876543210", umi_client, "me@telegram"
        )
        wh_srv = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=wh_srv.serve_forever, daemon=True).start()
        try:
            # 1. GET challenge verification
            with urllib.request.urlopen(
                f"http://127.0.0.1:{wh_srv.server_port}/webhook?hub.mode=subscribe&hub.verify_token={verify}&hub.challenge=abc123"
            ) as resp:
                self.assertEqual(resp.status, 200)
                self.assertEqual(resp.read(), b"abc123")

            # 2. Bad signature rejected
            payload = json.dumps(
                {
                    "entry": [
                        {
                            "changes": [
                                {
                                    "value": {
                                        "messages": [
                                            {
                                                "from": "919876543210",
                                                "id": "wamid.123",
                                                "type": "text",
                                                "text": {"body": "hello from whatsapp"},
                                            }
                                        ]
                                    }
                                }
                            ]
                        }
                    ]
                }
            ).encode("utf-8")
            bad_req = urllib.request.Request(
                f"http://127.0.0.1:{wh_srv.server_port}/webhook",
                data=payload,
                headers={"X-Hub-Signature-256": "sha256=deadbeef"},
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as ctx:
                urllib.request.urlopen(bad_req)
            self.assertEqual(ctx.exception.code, 403)

            # 3. Valid signature forwards to UMI
            sig = "sha256=" + hmac.new(
                secret.encode("utf-8"), payload, hashlib.sha256
            ).hexdigest()
            good_req = urllib.request.Request(
                f"http://127.0.0.1:{wh_srv.server_port}/webhook",
                data=payload,
                headers={"X-Hub-Signature-256": sig},
                method="POST",
            )
            with urllib.request.urlopen(good_req) as resp:
                self.assertEqual(resp.status, 200)

            self.assertEqual(len(state.sent), 1)
            self.assertEqual(state.sent[0]["to"], "me@telegram")
            self.assertEqual(state.sent[0]["text"], "hello from whatsapp")
        finally:
            wh_srv.shutdown()
            umi_srv.shutdown()


if __name__ == "__main__":
    unittest.main()
