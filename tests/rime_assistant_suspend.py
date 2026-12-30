"""Exercise real shell job control, not SIGCONT on an orphaned PTY session."""
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile

from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main():
    bash = shutil.which("bash")
    assert bash, "bash required for job-control regression"
    with tempfile.TemporaryDirectory(prefix="rime-suspend-") as tmp:
        tmp = Path(tmp)
        user, shared, ws = tmp / "user", tmp / "shared", tmp / "workspace"
        user.mkdir()
        shared.mkdir()
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(user),
                        "--shared", str(shared)], check=True, capture_output=True)
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"), "LC_ALL": "C",
               "RIME_AI_MODEL": "", "PS1": "JOB-CONTROL-SHELL> ", "PROMPT_COMMAND": ""}
        with Tui(bash, ["--noprofile", "--norc", "-i"], ROOT, env) as tui:
            tui.wait("JOB-CONTROL-SHELL>")
            tui.send(f"{shlex.quote(str(BIN))} --workspace {shlex.quote(str(ws))}\r")
            tui.wait("Message · Enter send")
            tui.send("DRAFT-SURVIVES-SUSPEND")
            tui.wait("DRAFT-SURVIVES-SUSPEND")
            tui.send(b"\x1a")  # Ctrl+Z, intercepted in raw mode.
            tui.wait("Stopped")
            # Successful shell commands also prove cooked terminal handling.
            tui.send("printf '\\nSHELL-AFTER-STOP\\n'\r")
            tui.wait("SHELL-AFTER-STOP")
            tui.send("fg\r")
            tui.wait_absent("JOB-CONTROL-SHELL>")
            # The empty-input hint is hidden while the preserved draft is shown.
            tui.wait_composer("DRAFT-SURVIVES-SUSPEND")
            tui.send(b"\x15/settings\r")
            tui.wait("[ Save API settings ]")
            tui.send(b"\x1a")  # Suspend must work in a modal dialog too.
            tui.wait("Stopped")
            tui.send("fg\r")
            tui.wait_absent("JOB-CONTROL-SHELL>")
            tui.wait("[ Save API settings ]")
            tui.send(b"\x1b")
            tui.wait("Message · Enter send")
            tui.send("/quit\r")
            tui.wait("JOB-CONTROL-SHELL>")
            tui.send("exit\r")
            tui.finish()
    print("rime-assistant: Linux Ctrl+Z/shell job control/fg/draft/modal/terminal restore passed")


if __name__ == "__main__":
    main()
