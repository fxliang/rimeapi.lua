"""Floating /try console: authorization, isolated paths, input and cleanup."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from rime_assistant_pty import Tui

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rust/rime-assistant/target/debug/rime-assistant"
LUA = str(ROOT / "lua") if (ROOT / "lua").is_file() else shutil.which("lua")


def check_real_stdio(tmp):
    """Exercise the actual frontend without requiring a native librime build."""
    wrapper = tmp / "stdio-test.lua"
    wrapper.write_text('''
local function noop() end
local api = {
  setup = function(_, traits)
    assert(traits.user_data_dir == arg[1])
    assert(traits.log_dir == arg[2])
    assert(traits.shared_data_dir == arg[3])
  end,
  initialize = noop, set_notification_handler = noop,
  start_maintenance = function() return false end,
  drain_notifications = noop,
  create_session = function() return {str='test-session'} end,
  get_current_schema = function() return 'test' end,
  get_status = function(_, _, st) st.schema_id='test'; st.schema_name='Test'; return true end,
  destroy_session = function() print('SESSION-DESTROYED') end,
  finalize = function() print('FINALIZED') end,
}
RimeApi = function() return api end
RimeTraits = function() return {} end
RimeCommit = RimeTraits; RimeContext = RimeTraits; RimeStatus = RimeTraits
os.mkdir = noop
readline = function() error('embedded mode called readline') end
set_console_codepage = function() error('embedded mode changed codepage') end
require('rimeapi_completion').build = function() error('embedded mode called completion') end
''' + "dofile(" + json.dumps(str(ROOT / "rime_api_console.lua")) + ")\n")
    for interpreter in dict.fromkeys(filter(None, (LUA, shutil.which("luajit"), shutil.which("lua5.4")))):
        for input_text in ("exit\n", ""):
            result = subprocess.run([interpreter, str(wrapper), "--stdio", "trial user", "trial log", "trial shared"],
                                    cwd=ROOT, input=input_text, text=True, capture_output=True, timeout=5)
            assert result.returncode == 0, result.stderr
            assert "schema: test / Test" in result.stdout
            assert "SESSION-DESTROYED" in result.stdout and "FINALIZED" in result.stdout


def main():
    assert LUA, "lua is required"
    with tempfile.TemporaryDirectory(prefix="rime-console-") as tmp:
        tmp = Path(tmp)
        check_real_stdio(tmp)
        for name in ("user", "shared", "runtime"):
            (tmp / name).mkdir()
        (tmp / "user/test.yaml").write_text("original")
        (tmp / "shared/test.yaml").write_text("shared")
        (tmp / "runtime/schema_tester.lua").touch()
        # A real terminal editor exercises PTY forwarding independently of the
        # bundled native build. Windows' Rust integration test uses Rime readline.
        (tmp / "runtime/rime_api_console.lua").write_text('''
import os, sys, readline
from pathlib import Path
assert all(os.isatty(fd) for fd in (0, 1, 2))
assert len(sys.argv) == 4
user, log, shared = map(Path, sys.argv[1:])
assert all('try-' in str(path) for path in (user, log, shared))
assert (user / 'test.yaml').read_text() == 'edited'
assert (shared / 'test.yaml').read_text() == 'shared'
choices = ['print candidate list', 'print schema list']
readline.set_completer_delims('')
readline.set_completer(lambda text, state: ([v for v in choices if v.startswith(text)] + [None])[state])
if 'libedit' in (readline.__doc__ or ''):
    readline.parse_and_bind('bind ^I rl_complete')
else:
    readline.parse_and_bind('tab: complete')
    readline.parse_and_bind('set enable-bracketed-paste off')
print('\\033[36mCONSOLE-READY\\033[0m', flush=True)
while True:
    try:
        line = input('CONSOLE> ')
    except EOFError:
        break
    if line == 'exit':
        break
    if line == 'fail':
        raise RuntimeError('CONSOLE-FAILURE')
    (user / 'test.yaml').write_text('trial')
    print('RECEIVED:' + line, flush=True)
''')
        ws = tmp / "workspace"
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(tmp / "user"),
                        "--shared", str(tmp / "shared")], check=True, capture_output=True)
        (ws / "work/user/test.yaml").write_text("edited")
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config")}
        with Tui(BIN, ["--workspace", str(ws), "--runtime", str(tmp / "runtime"), "--lua", sys.executable], tmp, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/try\r")
            tui.wait("Run trusted Lua/plugins")
            assert not list((ws / "runs").glob("try-*")), "ran before confirmation"
            tui.send(b"\x1b")
            tui.wait_absent("Run trusted Lua/plugins")

            def launch():
                tui.send("/try\r")
                tui.wait("Run trusted Lua/plugins")
                tui.send("\r")
                tui.wait("CONSOLE-READY")
                tui.wait("CONSOLE>")
                tui.wait("Try copy")
                assert len(list((ws / "runs").glob("try-*"))) == 1

            launch()
            tui.send("print s\t")
            tui.wait("CONSOLE> print schema list")
            tui.send("\r")
            tui.wait("RECEIVED:print schema list")
            tui.send(b"\x1b[A")
            tui.wait("CONSOLE> print schema list")
            tui.send(b"\x15")  # Handled by the child's readline.
            tui.paste("中文\ntext")
            tui.send("\r")
            tui.wait("RECEIVED:中文 text")
            tui.send("exit\r")
            tui.wait("Trial console finished")
            tui.wait_absent("Try copy")
            assert not list((ws / "runs").glob("try-*"))
            launch()
            tui.send(b"\x1d")  # Ctrl+] is the host's only close shortcut.
            tui.wait_absent("Try copy")
            assert not list((ws / "runs").glob("try-*"))
            launch()
            tui.send("fail\r")
            tui.wait("CONSOLE-FAILURE")
            tui.wait_absent("Try copy")
            assert not list((ws / "runs").glob("try-*"))
            tui.send("/quit\r")
            tui.finish()
        assert (tmp / "user/test.yaml").read_text() == "original"
        assert (ws / "work/user/test.yaml").read_text() == "edited"
        assert not (ws / "reports/latest.json").exists()
        assert "CONSOLE-FAILURE" in json.dumps(json.loads((ws / "conversation.json").read_text()))
    print("rime-assistant: /try PTY, Tab completion, readline history, Unicode, exit/error/cancel cleanup passed")


if __name__ == "__main__":
    main()
