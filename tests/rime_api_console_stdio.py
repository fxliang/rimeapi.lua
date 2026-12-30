"""Run the real console and bundled librime over pipes, without a terminal."""
from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
LUA = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / (
    "lua.exe" if os.name == "nt" else "lua"
)
RUNTIME = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else ROOT


def main():
    env = os.environ.copy()
    for name in ("PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"):
        env[name] = str(RUNTIME) + os.pathsep + env.get(name, "")
    with tempfile.TemporaryDirectory(prefix="rime console stdio ") as tmp:
        tmp = Path(tmp)
        user, log, shared = (tmp / name for name in ("user data", "log data", "shared data"))
        user.mkdir()
        log.mkdir()
        shutil.copytree(RUNTIME / "shared", shared)
        config = "patch:\n  schema_list:\n    - schema: luna_pinyin\n  menu/page_size: 3\n"
        (user / "default.custom.yaml").write_text(config, encoding="utf-8")
        for text in ("a\nexit\n", ""):
            result = subprocess.run(
                [str(LUA), str(RUNTIME / "rime_api_console.lua"), "--stdio", str(user), str(log), str(shared)],
                cwd=tmp, env=env, input=text, capture_output=True,
                text=True, encoding="utf-8", errors="replace", timeout=120,
                creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
            )
            assert result.returncode == 0, result.stdout + "\n" + result.stderr
            assert "schema: luna_pinyin" in result.stdout, result.stdout
            assert "distroying session..." in result.stdout, result.stdout
            if text:
                assert "啊" in result.stdout, result.stdout
                assert "(of size 3)" in result.stdout, result.stdout
            assert "switched console codepage" not in result.stdout
            errors = (result.stdout + result.stderr).lower()
            for message in ("could not create logging", "error opening db", "db recovery failed"):
                assert message not in errors, errors
        assert any(path.is_file() and path.stat().st_size for path in log.iterdir()), "no Rime log file"
        assert (user / "luna_pinyin.userdb/CURRENT").is_file(), "user database was not created"
        assert (user / "default.custom.yaml").read_text(encoding="utf-8") == config
    print("rime console: native librime over pipes, explicit directories, page size, candidate, exit and EOF passed")


if __name__ == "__main__":
    main()
