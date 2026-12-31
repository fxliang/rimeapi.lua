"""Real HTTP round trips: Enter sends immediately, history, no scheme required."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys
import tempfile
import threading
from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main(api="chat-completions"):
    requests = []
    release_reply = threading.Event()

    class API(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert self.path == ("/v1/responses" if api == "responses" else "/v1/chat/completions")
            if api == "responses":
                assert "messages" not in body and body["store"] is False
                assert body["stream"] is True
                assert body["text"]["format"]["type"] == "json_object"
                body["messages"] = body["input"]
            requests.append(body)
            assert self.headers.get("User-Agent") == "test-client/1.0"
            if len(requests) == 1:
                release_reply.wait(10)
            content = json.dumps({"message": "First conversational reply" if len(requests) == 1 else "Second reply remembers context"})
            envelope = ({"status": "completed", "output": [
                {"type": "reasoning", "summary": [{"text": "PRIVATE-NOT-TO-SAVE"}]},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": content}]}
            ]} if api == "responses" else
                {"choices": [{"message": {"content": content, "reasoning_content": "PRIVATE-NOT-TO-SAVE"}}]})
            envelope["usage"] = ({"input_tokens": 120, "output_tokens": 30,
                                  "input_tokens_details": {"cached_tokens": 80},
                                  "output_tokens_details": {"reasoning_tokens": 10}}
                                 if api == "responses" else
                                 {"prompt_tokens": 120, "completion_tokens": 30,
                                  "prompt_tokens_details": {"cached_tokens": 80},
                                  "completion_tokens_details": {"reasoning_tokens": 10}})
            envelope["usage"].update({"total_tokens": 150, "cost": 0.0012})
            data = (("event: response.created\ndata: {\"type\":\"response.created\"}\n\n"
                     "data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"PRIVATE-NOT-TO-SAVE\"}\n\n"
                     "event: response.completed\ndata: " + json.dumps({"type": "response.completed", "response": envelope}) + "\n\n").encode()
                    if api == "responses" else json.dumps(envelope).encode())
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8" if api == "responses" else "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), API)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with tempfile.TemporaryDirectory(prefix="rime-chat-") as tmp:
            tmp = Path(tmp)
            env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
                   "RIME_AI_MODEL": "chat-model", "RIME_AI_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1",
                   "RIME_AI_USER_AGENT": "test-client/1.0", "RIME_AI_API": api}
            with Tui(BIN, [], tmp, env) as tui:
                tui.wait("Message · Enter send")
                tui.send("Explain Rime configuration\r")
                tui.wait("⠋ Assistant · working")
                tui.wait("⠼ Assistant · working")
                tui.send("下一条草稿")
                tui.wait("下一条草稿")
                assert b"\x1b[?25h" in tui.data, "composer cursor is hidden"
                tui.send(b"\x15")
                release_reply.set()
                tui.wait("First conversational reply")
                tui.wait("Total tokens ↑120 ↓30 · total 150 · cache 80 · reasoning 10 · last ↑120 ↓30")
                assert b"0.001200" not in tui.data
                tui.wait("Provider: 127.0.0.1 · Model: chat-model")
                tui.send("What about shared settings?\r")
                tui.wait("Second reply remembers context")
                assert len(requests) == 2
                sent = requests[1]["messages"]
                assert any("Explain Rime configuration" in m["content"] for m in sent)
                assert any(m["role"] == "assistant" and m["content"] == "First conversational reply" for m in sent)
                assert "PRIVATE-NOT-TO-SAVE" not in json.dumps(requests)
                assert not (tmp / ".rime-assistant").exists()
                tui.send("/quit\r")
                tui.finish()
                assert b"PRIVATE-NOT-TO-SAVE" not in tui.data
    finally:
        release_reply.set()
        server.shutdown()
        server.server_close()
        worker.join()
    print(f"rime-assistant: {api}/Enter sends directly/conversational API/multi-turn/context passed")


if __name__ == "__main__":
    main()
    main("responses")
