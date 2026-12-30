"""Real HTTP auth after restart, model/provider switches and env overrides."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys
import tempfile
import threading
from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main(api):
    requests = []

    class API(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.append((self.path, self.headers.get("Authorization"), body["model"]))
            content = json.dumps({"message": f"AUTH-OK-{len(requests)}"})
            envelope = ({"status": "completed", "output": [{"type": "message", "role": "assistant",
                         "content": [{"type": "output_text", "text": content}]}]}
                        if api == "responses" else
                        {"choices": [{"message": {"content": content}}]})
            data = json.dumps(envelope).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), API)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with tempfile.TemporaryDirectory(prefix="rime-provider-auth-") as tmp:
            tmp = Path(tmp)
            base = f"http://127.0.0.1:{server.server_port}"
            config = tmp / "config/rime-assistant/settings.json"
            config.parent.mkdir(parents=True)
            providers = [
                {"name": "A", "base_url": f"{base}/a/v1", "api_key_env": "AUTH_TEST_A_KEY",
                 "models": ["a-one", "a-two"], "selected_model": "a-one", "api_key": "saved-a"},
                {"name": "B", "base_url": f"{base}/b/v1", "api_key_env": "AUTH_TEST_B_KEY",
                 "models": ["b-one"], "selected_model": "b-one", "api_key": "saved-b"},
                {"name": "C", "base_url": f"{base}/c/v1", "api_key_env": "AUTH_TEST_C_KEY",
                 "models": ["c-one"], "selected_model": "c-one", "api_key": None},
                {"name": "D", "base_url": f"{base}/d/v1", "api_key_env": "AUTH_TEST_D_KEY",
                 "models": ["d-one"], "selected_model": "d-one", "api_key": "saved-d"},
            ]
            config.write_text(json.dumps({"providers": providers, "selected_provider": "A", "api": api}))
            legacy_config = config
            legacy_contents = config.read_bytes()
            config = tmp / ".rime-assistant/settings.json"
            env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
                   "RIME_AI_MODEL": "", "AUTH_TEST_A_KEY": "", "AUTH_TEST_B_KEY": "",
                   "AUTH_TEST_C_KEY": "", "AUTH_TEST_D_KEY": "env-d"}

            def send(tui, model_index=None):
                if model_index is not None:
                    tui.send("/model\r")
                    tui.wait("Choose model / provider")
                    tui.send(b"\x1b[B" * model_index + b"\r")
                    tui.wait("Message · Enter send")
                expected = len(requests) + 1
                tui.send(f"Auth check {expected}\r")
                tui.wait(f"AUTH-OK-{expected}")

            # Fresh process: no cached B key has ever existed.
            with Tui(BIN, [], tmp, env) as tui:
                tui.wait("Message · Enter send")
                send(tui)     # Startup uses saved A key.
                send(tui, 2)  # Switch to B; must load its saved key.
                send(tui, 1)  # Back to A, different model.
                send(tui, 3)  # Keyless C must not inherit A.
                send(tui, 4)  # D env overrides saved-d, without persisting env-d.
                tui.send("/quit\r")
                tui.finish()
                for secret in [b"saved-a", b"saved-b", b"saved-d", b"env-d"]:
                    assert secret not in tui.data

            # Restart with D selected, then pick B again with an empty session cache.
            with Tui(BIN, [], tmp, env) as tui:
                tui.wait("Message · Enter send")
                send(tui, 2)
                tui.send("/quit\r")
                tui.finish()

            suffix = "responses" if api == "responses" else "chat/completions"
            assert requests == [
                (f"/a/v1/{suffix}", "Bearer saved-a", "a-one"),
                (f"/b/v1/{suffix}", "Bearer saved-b", "b-one"),
                (f"/a/v1/{suffix}", "Bearer saved-a", "a-two"),
                (f"/c/v1/{suffix}", None, "c-one"),
                (f"/d/v1/{suffix}", "Bearer env-d", "d-one"),
                (f"/b/v1/{suffix}", "Bearer saved-b", "b-one"),
            ]
            assert "env-d" not in config.read_text()
            expected_providers = [
                {**provider, "selected_model": "a-two"} if provider["name"] == "A" else provider
                for provider in providers
            ]
            assert json.loads(config.read_text())["providers"] == expected_providers
            assert legacy_config.read_bytes() == legacy_contents
    finally:
        server.shutdown()
        server.server_close()
        worker.join()
    print(f"rime-assistant: {api}/saved provider key/model switching/restart/env isolation passed")


if __name__ == "__main__":
    main("chat-completions")
    main("responses")
