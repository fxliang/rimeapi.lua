"""Write-back routing regression with synthetic acceptance in disposable fixtures only."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def compact(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()


def revision(ws):
    inventory = {p.relative_to(ws / "work").as_posix(): digest(p.read_bytes())
                 for p in sorted((ws / "work").rglob("*")) if p.is_file()}
    return digest(compact(inventory))


def main():
    with tempfile.TemporaryDirectory(prefix="rime-writeback-") as tmp:
        tmp = Path(tmp)
        user, shared, ws = tmp / "user", tmp / "shared", tmp / "workspace"
        user.mkdir()
        shared.mkdir()
        before, after = "patch: {}\n", "patch:\n  menu/page_size: 8\n"
        (user / "test.custom.yaml").write_text(before)
        (shared / "test.schema.yaml").write_text("schema:\n  schema_id: test\n")
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(user),
                        "--shared", str(shared)], check=True, capture_output=True)
        suite = {"schema_id": "test", "cases": [{"name": "fixture", "send": "a", "options": {},
                  "assertions": [{"kind": "ascii_mode", "value": False}]}]}
        proposal = {"revision": revision(ws), "summary": "Disposable write-back fixture",
                    "edits": [{"path": "user/test.custom.yaml", "expected_sha256": digest(before.encode()),
                               "content": after}], "suite": suite}
        (ws / "proposal.json").write_text(json.dumps(proposal))
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"), "RIME_AI_MODEL": ""}
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/apply\r")
            tui.wait("Apply the displayed diff to the COPY?")
            assert (user / "test.custom.yaml").read_text() == before
            tui.send("\r")
            tui.wait("Changes applied to work/user only")
            assert (ws / "work/user/test.custom.yaml").read_text() == after
            assert (user / "test.custom.yaml").read_text() == before
            tui.send(b"\x1b")  # Do not execute any workspace Lua/plugins.
            tui.wait_absent("Confirmation required")
            tui.send("/apply-live\r")
            tui.wait("Write-back NOT performed")
            tui.send("/quit\r")
            tui.finish()
        # Synthetic report tests the UI gate only; this is not a Rime acceptance run.
        (ws / "reports").mkdir(exist_ok=True)
        (ws / "reports/latest.json").write_text(json.dumps({
            "revision": revision(ws), "suite_sha256": digest(compact(suite)),
            "baseline": False, "passed": True, "exit_code": 0, "timed_out": False,
            "cases": 1, "run": "synthetic-ui-fixture", "runtime": "fixture", "lua": "not-executed"
        }))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/apply-live\r")
            tui.wait("Write-back preview (NOT written yet)")
            tui.wait(str(user))
            assert (user / "test.custom.yaml").read_text() == before
            tui.send(b"\x1b")
            tui.wait_absent("Confirmation required")
            tui.send("/apply-live\r")
            tui.wait("Write the reviewed COPY to LIVE user files")
            tui.send("\r")
            tui.wait("Applied 1 changed file(s) to live user directory")
            assert (user / "test.custom.yaml").read_text() == after
            assert (shared / "test.schema.yaml").read_text() == "schema:\n  schema_id: test\n"
            tui.send("/quit\r")
            tui.finish()
        # A rewound COPY equals the import baseline, but LIVE still has page_size.
        # Simulate the restored file and a fresh passing fixture report (no Lua).
        (ws / "work/user/test.custom.yaml").write_text(before)
        report = json.loads((ws / "reports/latest.json").read_text())
        report["revision"] = revision(ws)
        (ws / "reports/latest.json").write_text(json.dumps(report))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/apply-live\r")
            tui.wait("Write the reviewed COPY to LIVE user files")
            assert (user / "test.custom.yaml").read_text() == after
            # Confirmation must be bound to the displayed LIVE contents.
            external = "patch: {external: true}\n"
            (user / "test.custom.yaml").write_text(external)
            tui.send("\r")
            tui.wait("LIVE user files changed since preview")
            assert (user / "test.custom.yaml").read_text() == external
            tui.send("/apply-live\r")
            tui.wait("Write the reviewed COPY to LIVE user files")
            tui.send("\r")
            tui.wait("Applied 1 changed file(s) to live user directory")
            tui.send("/quit\r")
            tui.finish()
        assert (user / "test.custom.yaml").read_text() == before
    print("rime-assistant: apply-to-copy/stale-proposal/live-preview/permission/write-back passed")


if __name__ == "__main__":
    main()
