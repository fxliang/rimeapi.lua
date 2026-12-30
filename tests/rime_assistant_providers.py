"""Slash command popups and persistent multi-provider/multi-model selection."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main():
    with tempfile.TemporaryDirectory(prefix="rime-providers-") as tmp:
        tmp = Path(tmp)
        user, shared, ws = tmp / "user", tmp / "shared", tmp / "task"
        user.mkdir()
        shared.mkdir()
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(user),
                        "--shared", str(shared)], check=True, capture_output=True)
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"), "RIME_AI_MODEL": ""}
        config = tmp / ".rime-assistant/settings.json"

        def prefs():
            return json.loads(config.read_text())

        with Tui(BIN, ["--workspace", str(ws), "--runtime", str(ROOT)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/provider\r")
            tui.wait("Providers")
            tui.send(b"\r")
            tui.wait("Provider form")
            tui.paste("Local A")
            tui.send(b"\t\x15")
            tui.paste("http://127.0.0.1:9/v1")
            tui.send(b"\t\x15")
            tui.paste("LOCAL_A_KEY")
            tui.send(b"\t")
            tui.paste("a-fast, a-smart")
            tui.send(b"\t")
            tui.paste("a-session-only-secret")
            tui.wait("********")
            tui.send(b"\t")
            tui.wait("[ Save provider ]")
            tui.send(b"\r")
            tui.wait("Providers")
            tui.wait("Local A")
            # Add independent second provider.
            tui.send(b"\x1b[B\r")
            tui.wait("Provider form")
            tui.paste("Local B")
            tui.send(b"\t\x15")
            tui.paste("http://127.0.0.1:10/v1")
            tui.send(b"\t\x15")
            tui.paste("LOCAL_B_KEY")
            tui.send(b"\t")
            tui.paste("b-fast, b-smart")
            tui.send(b"\t")
            tui.paste("b-session-only-secret")
            tui.send(b"\x13")  # Ctrl+S, no function keys on phone keyboards
            tui.wait("Local B")
            tui.send(b"\x1b[B\r")
            tui.wait("Provider: Local B")
            tui.send(b"\r")
            tui.wait("Choose model")
            tui.send(b"\x1b[B\r")
            tui.wait("Model selected: b-smart")
            tui.wait("Provider: Local B · Model: b-smart")
            assert prefs()["selected_provider"] == "Local B"
            # /model provides one combined provider/model picker.
            tui.send("/model\r")
            tui.wait("Choose model / provider")
            tui.send(b"\x1b[B\r")
            tui.wait("Model selected: a-smart")
            tui.wait("Provider: Local A · Model: a-smart")
            assert prefs()["selected_provider"] == "Local A"
            assert len(prefs()["providers"]) == 2
            tui.send("/")
            tui.wait("Commands")
            tui.send(b"\x1b")
            tui.wait("Message · Enter send")
            tui.send("/test\r")
            tui.wait("Run trusted Lua/plugins")
            tui.send(b"\x1b")
            tui.wait("Message · Enter send")
            tui.send("/quit\r")
            tui.finish()
            for secret in [b"a-session-only-secret", b"b-session-only-secret"]:
                assert secret not in tui.data
                for path in tmp.rglob("*"):
                    if path.is_file():
                        if path.name == "settings.json":
                            assert secret in path.read_bytes()
                        else:
                            assert secret not in path.read_bytes()
        # Selected provider, model and saved key restore across process restart.
        with Tui(BIN, ["--workspace", str(ws), "--runtime", str(ROOT)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.wait("Provider: Local A · Model: a-smart")
            tui.send("/settings\r")
            tui.wait("API settings")
            tui.wait("a-smart")
            tui.wait("********")
            tui.send(b"\x1b")
            tui.wait("Message · Enter send")
            tui.send("/quit\r")
            tui.finish()
    print("rime-assistant: slash popups/multi-provider/multi-model/masked-key/resume smoke passed")


if __name__ == "__main__":
    main()
