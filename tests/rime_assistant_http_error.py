"""HTTP failure diagnostics reveal routing, not provider request echoes."""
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
    class API(BaseHTTPRequestHandler):
        def do_POST(self):
            self.rfile.read(int(self.headers["Content-Length"]))
            data = json.dumps({"error": {
                "param": "text.format" if api == "responses" else "response_format",
                "message": "Unsupported parameter; echoed key=private-key, prompt=private-prompt",
                "code": "private-error-code"
            }}).encode()
            self.send_response(400)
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
        with tempfile.TemporaryDirectory(prefix="rime-http-error-") as tmp:
            tmp = Path(tmp)
            base = f"http://127.0.0.1:{server.server_port}"
            env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
                   "RIME_AI_BASE_URL": base, "RIME_AI_MODEL": "test-model",
                   "RIME_AI_API": api, "OPENAI_API_KEY": "private-key"}
            with Tui(BIN, [], tmp, env) as tui:
                tui.wait("Message · Enter send")
                tui.send("hi\r")
                tui.wait("AI HTTP error 400")
                tui.send(b"\x0f")  # Expand a long diagnostic on smaller terminals.
                suffix = "responses" if api == "responses" else "chat/completions"
                tui.wait(f"Request URL: {base}/{suffix}")
                tui.wait("Bearer key sent (hidden)")
                tui.wait("flagged the JSON")
                tui.send("/quit\r")
                tui.finish()
                for secret in [b"private-key", b"private-prompt", b"private-error-code"]:
                    assert secret not in tui.data
    finally:
        server.shutdown()
        server.server_close()
        worker.join()
    print(f"rime-assistant: {api}/HTTP 400 routing diagnostics/provider echo suppression passed")


if __name__ == "__main__":
    main("chat-completions")
    main("responses")
