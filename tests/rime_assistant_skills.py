"""No-workspace HTTP regression: skill catalog first, exact on-demand reads only."""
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
    requests, errors = [], []

    class API(BaseHTTPRequestHandler):
        def do_POST(self):
            try:
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                messages = body["input" if api == "responses" else "messages"]
                requests.append(messages)
                index = len(requests)
                system = messages[0]["content"]
                assert "Test on-demand skill description" in system
                assert "SECRET-SKILL-BODY" not in system
                if index <= 2:
                    assert "SECRET-SKILL-BODY" not in json.dumps(messages)
                if index == 1:
                    content = {"message": "Ordinary chat without loading skills"}
                elif index == 2:
                    assert "Workspace available: false" in messages[-1]["content"]
                    content = {"read": ["skills/test-reference/SKILL.md"]}
                elif index == 3:
                    assert "SECRET-SKILL-BODY" in messages[-1]["content"]
                    content = {"read": ["skills/test-reference/SKILL.md"]}
                else:
                    assert index == 4
                    assert "already loaded" in messages[-1]["content"]
                    assert "SECRET-SKILL-BODY" not in messages[-1]["content"]
                    content = {"message": "On-demand skill loaded without a workspace"}
                text = json.dumps(content)
                envelope = ({"status": "completed", "output": [{"type": "message", "role": "assistant",
                             "content": [{"type": "output_text", "text": text}]}]}
                            if api == "responses" else {"choices": [{"message": {"content": text}}]})
                data = (("data: " + json.dumps({"type": "response.completed", "response": envelope}) + "\n\n").encode()
                        if api == "responses" else json.dumps(envelope).encode())
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream" if api == "responses" else "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            except Exception as error:
                errors.append(error)
                raise

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), API)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with tempfile.TemporaryDirectory(prefix="rime-skills-") as tmp:
            tmp = Path(tmp)
            skill = tmp / "test-skill.md"
            skill.write_text("---\nname: test-reference\ndescription: Test on-demand skill description\n---\nSECRET-SKILL-BODY")
            env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
                   "RIME_AI_MODEL": "mock", "RIME_AI_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1"}
            with Tui(BIN, ["tui", "--skill", str(skill), "--api", api], tmp, env) as tui:
                tui.wait("Message · Enter send")
                tui.send("Hello\r")
                tui.wait("Ordinary chat without loading skills")
                tui.send("Use the test reference\r")
                tui.wait("On-demand skill loaded without a workspace")
                tui.send("/quit\r")
                tui.finish()
            assert len(requests) == 4
            assert not errors, errors
    finally:
        server.shutdown()
        server.server_close()
        worker.join()
    print(f"rime-assistant: {api}/skill catalog/on-demand/no-workspace/no-duplicate passed")


if __name__ == "__main__":
    main("chat-completions")
    main("responses")
