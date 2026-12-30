"""In-chat actions and rewind; synthetic API/runner, disposable files, no Rime code."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

from rime_assistant_apply_live import compact, digest, revision
from rime_assistant_pty import Tui, normalized

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def scenario(outcome):
    with tempfile.TemporaryDirectory(prefix="rime-auto-flow-") as tmp:
        tmp = Path(tmp)
        user, shared, ws, runtime = [tmp / p for p in ("user", "shared", "workspace", "runtime")]
        for path in (user, shared, runtime):
            path.mkdir()
        before, after = "patch: {}\n", "patch:\n  menu/page_size: 8\n"
        (user / "test.custom.yaml").write_text(before)
        (shared / "test.schema.yaml").write_text("schema:\n  schema_id: test\n")
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(user),
                        "--shared", str(shared)], check=True, capture_output=True)
        if outcome != "error":
            # Python is deliberately used as a fake interpreter; no plugins are executed.
            (runtime / "schema_tester.lua").write_text(
                f"import sys\nprint('SYNTHETIC-TEST-RUN')\nsys.exit({1 if outcome == 'fail' else 0})\n")
        suite = {"schema_id": "test", "cases": [{"name": "menu size", "send": "a", "options": {},
                  "assertions": [{"kind": "page_size", "value": 8}]}]}
        proposal = {"revision": revision(ws), "summary": "Synthetic automatic flow proposal",
                    "edits": [{"path": "user/test.custom.yaml", "expected_sha256": digest(before.encode()),
                               "content": after}], "suite": suite}

        class API(BaseHTTPRequestHandler):
            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                # Existing-file proposals must first inspect complete current contents.
                content = ({"read": ["user/test.custom.yaml"]} if not getattr(server, "read_done", False)
                           else proposal)
                server.read_done = True
                body = compact({"choices": [{"message": {"content": json.dumps(content)}}]})
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), API)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
                   "NO_COLOR": "",
                   "OPENAI_API_KEY": "", "RIME_AI_MODEL": "fixture-model",
                   "RIME_AI_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1",
                   "RIME_AI_API": "chat-completions"}
            with Tui(BIN, ["--workspace", str(ws), "--runtime", str(runtime), "--lua", sys.executable], ROOT, env) as tui:
                tui.wait("Message · Enter send")
                tui.send("Change the page size to 8\r")
                tui.wait("Apply the displayed diff to the COPY?")
                tui.wait("Message · Enter send")  # Permissions no longer replace the composer.
                assert (user / "test.custom.yaml").read_text() == before
                assert (ws / "work/user/test.custom.yaml").read_text() == before
                assert not (ws / "runs").exists()
                assert b"48;2;46;34;25" in tui.data, "user messages need a distinct background"
                assert b"48;2;19;23;29" in tui.data, "code needs a distinct background"
                if outcome == "cancel":
                    tui.click("[ Cancel ]")
                    tui.wait_absent("Confirmation required")
                    assert (ws / "work/user/test.custom.yaml").read_text() == before
                    assert not (ws / "runs").exists()
                    tui.click("actions / rewind")
                    tui.wait("Message actions")
                    tui.click("Cancel")
                    tui.wait_absent("Message actions")
                else:
                    tui.send("unsent draft")
                    tui.wait("unsent draft")
                    tui.click("[ Confirm ]")
                    tui.wait("Run trusted Lua/plugins with host permissions?")
                    assert (ws / "work/user/test.custom.yaml").read_text() == after
                    assert not (ws / "runs").exists(), "applying is not permission to execute plugins"
                    tui.click("[ Confirm ]")
                    if outcome == "success":
                        tui.wait("Write-back preview (NOT written yet)")
                        tui.wait("Write the reviewed COPY to LIVE user files")
                        assert (user / "test.custom.yaml").read_text() == before
                        assert (ws / "work/user/test.custom.yaml").read_text() == after
                        tui.click("[ Confirm ]")
                        tui.wait("Applied 1 changed file(s) to live user directory")
                        assert (user / "test.custom.yaml").read_text() == after
                    else:
                        tui.wait("FAIL | 1 cases" if outcome == "fail" else "runtime must contain schema_tester.lua")
                        assert (user / "test.custom.yaml").read_text() == before
                        assert (ws / "work/user/test.custom.yaml").read_text() == after
                        assert b"Write-backpreview" not in normalized(tui.data)
                # The input checkpoint is persisted and available from a clickable header.
                # Scroll to the input if test output has pushed it out of view.
                if outcome == "success":
                    tui.send(b"\x15" + b"\x1b[5~" * 4)
                    tui.click("actions / rewind")
                    tui.wait("Message actions")
                    tui.click("Rewind to BEFORE this input")
                    tui.wait("Rewind copied files and conversation")
                    tui.click("[ Confirm ]")
                    tui.wait("Rewound copied files and conversation")
                    assert (ws / "work/user/test.custom.yaml").read_text() == before
                    assert (user / "test.custom.yaml").read_text() == after, "rewind must not silently undo live writes"
                    assert not (ws / "reports/latest.json").exists()
                    tui.send(b"\x15")  # Restored original input is editable in the composer.
                tui.send(b"\x15/quit\r")
                tui.finish()
        finally:
            server.shutdown()
            server.server_close()
            worker.join()


if __name__ == "__main__":
    for outcome in ("success", "fail", "error", "cancel"):
        scenario(outcome)
    print("rime-assistant: in-chat apply/test/live actions, separate permissions, rewind and fail/error/cancel passed")
