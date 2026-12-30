"""Chat-first startup; optional resource dialog, API settings, cache and restore."""
import json
from pathlib import Path
import sys
import tempfile
from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main():
    with tempfile.TemporaryDirectory(prefix="rime-assistant-setup-") as tmp:
        # Workspace/source paths are canonicalized by the application. macOS
        # temporary directories can use symlink aliases (e.g. /var -> /private/var).
        tmp = Path(tmp).resolve()
        user, shared = tmp / "user", tmp / "shared"
        user.mkdir()
        shared.mkdir()
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"),
               "RIME_AI_BASE_URL": "https://api.openai.com/v1", "RIME_AI_MODEL": ""}
        secret = "session-only-test-secret-DO-NOT-PERSIST"
        ws = tmp / ".rime-assistant/workspaces/default"
        # A migrated settings file can still point to an old workspace whose
        # entire parent directory was removed from the application directory.
        old_workspace = tmp / "application/.rime-assistant/workspace"
        config = tmp / ".rime-assistant/settings.json"
        config.parent.mkdir()
        config.write_text(json.dumps({"last_workspace": str(old_workspace)}))
        with Tui(BIN, [], tmp, env) as tui:
            tui.wait("Message · Enter send")
            assert not ws.exists(), "Startup must not create/import a workspace"
            tui.wait("User: not set")
            tui.send("/directories\r")
            tui.wait("Rime assistant setup")
            tui.send(b"\r")
            tui.wait("Choose directory")
            tui.paste(str(user))
            tui.send(b"\r")
            tui.wait("/user")
            tui.send(b"\r")
            tui.wait("Rime assistant setup")
            tui.send(b"\t\r")
            tui.wait("Choose directory")
            tui.send(b"\x0c\x15")
            tui.paste(str(shared))
            tui.send(b"\r")
            tui.wait("/shared")
            tui.send(b"\r\t")
            tui.wait("[ Use these directories ]")
            tui.send(b"\r")
            tui.wait("Working on a copied snapshot")
            tui.wait("User:")
            tui.wait("Shared:")
            tui.send("/settings\r")
            tui.wait("[ Save API settings ]")
            tui.send(b"\r\x15")
            tui.paste("http://127.0.0.1:9/v1")
            tui.send(b"\r\t\r\x15")
            tui.paste("test-model")
            tui.send(b"\r\t\r\x15")
            tui.paste(secret)
            tui.wait("********")
            tui.send(b"\r\t")
            tui.paste("opencode")
            tui.wait("opencode")
            tui.send(b"\r\t\r")  # Commit UA, focus API and toggle to Responses.
            tui.send(b"\x13")
            tui.wait("API settings updated")
            (ws / "runs/old").mkdir(parents=True)
            (ws / "runs/old/cache").write_text("cache")
            tui.send("/clean-cache\r")
            tui.wait("Delete runs/")
            assert (ws / "runs/old/cache").is_file()
            tui.send(b"\r")
            tui.wait("Test cache cleared")
            assert not (ws / "runs").exists()
            assert (ws / "work/user").is_dir()
            tui.send("/quit\r")
            tui.finish()
            assert secret.encode() not in tui.data
        prefs = json.loads((tmp / ".rime-assistant/settings.json").read_text())
        assert Path(prefs["last_workspace"]) == ws
        assert not old_workspace.parent.exists(), "Do not recreate the removed application workspace"
        assert Path(prefs["user_source"]) == user
        assert Path(prefs["shared_source"]) == shared
        assert prefs["model"] == "test-model"
        assert prefs["user_agent"] == "opencode"
        assert prefs["api"] == "responses"
        assert "schema" not in json.loads((ws / "workspace.json").read_text())
        assert (ws / "conversation.json").is_file()
        for path in tmp.rglob("*"):
            if path.is_file():
                if path.name == "settings.json":
                    assert secret.encode() in path.read_bytes(), "API key should be saved in local settings"
                else:
                    assert secret.encode() not in path.read_bytes(), f"Secret leaked to {path}"
        elsewhere = tmp / "elsewhere"
        elsewhere.mkdir()
        with Tui(BIN, [], elsewhere, env) as tui:
            tui.wait("Message · Enter send")
            tui.wait("Test cache cleared")
            assert not (elsewhere / ".rime-assistant").exists()
            tui.send("/directories\r")
            tui.wait("Rime assistant setup")
            tui.send(b"\t\t\r")
            tui.wait_absent("Rime assistant setup")
            tui.send("/quit\r")
            tui.finish()
        next_workspace = Path(json.loads(config.read_text())["last_workspace"])
        assert next_workspace.parent == ws.parent
        assert next_workspace.name.startswith("rime-task-")
        assert (next_workspace / "workspace.json").is_file()
        assert (ws / "work/user").is_dir(), "Keep the previous workspace"
    print("rime-assistant: chat-first startup/optional resources/API/cache/history passed")


if __name__ == "__main__":
    main()
