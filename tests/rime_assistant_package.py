"""Extract a CI archive and run its assistant/runtime away from the checkout."""
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parent.parent


def main():
    archive = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="rime package smoke ") as tmp:
        tmp = Path(tmp)
        extracted = tmp / "extracted"
        extracted.mkdir()
        if zipfile.is_zipfile(archive):
            with zipfile.ZipFile(archive) as package:
                package.extractall(extracted)
        else:
            with tarfile.open(archive) as package:
                package.extractall(extracted, filter="data")
        roots = list(extracted.iterdir())
        assert len(roots) == 1 and roots[0].is_dir(), "expected one package root"
        runtime = roots[0]
        windows = sys.platform == "win32"
        extension = ".dll" if windows else ".dylib" if sys.platform == "darwin" else ".so"
        binary = runtime / ("rime-assistant.exe" if windows else "rime-assistant")
        lua = runtime / ("lua.exe" if windows else "lua")
        required = [
            binary.name, lua.name, "rimeapi_lua" + extension,
            "rime.dll" if windows else "librime" + extension,
            "rimeapi.lua", "rimeapi_ffi.lua", "rimeapi_completion.lua", "rimeapi_key_table.lua",
            "rime_api_console.lua", "schema_tester.lua", "schema_tester_config.lua",
            "shared/default.yaml", "shared/luna_pinyin.schema.yaml",
            "docs/rime-assistant.zh-CN.md", "skills/rime-assistant/SKILL.md",
            "skills/rime-schema-edit/SKILL.md", "skills/schema-tester/SKILL.md",
            "portable-pty.LICENSE.md",
        ]
        for name in required:
            assert (runtime / name).is_file(), f"package missing {name}"
        assert not (runtime / ".rime-assistant").exists(), "package contains local workspace/settings"
        # Do not let Lua's search path or the launch directory mask missing files.
        elsewhere = tmp / "unrelated directory"
        elsewhere.mkdir()
        subprocess.run([str(binary), "--version"], cwd=elsewhere, check=True)
        for script, executable in [
            ("rime_assistant_smoke.py", binary),
            ("rime_api_console_stdio.py", lua),
        ]:
            subprocess.run(
                [sys.executable, str(ROOT / "tests" / script), str(executable), str(runtime)],
                cwd=elsewhere, check=True, timeout=300,
            )
    print("rime-assistant: extracted archive, bundled files, native acceptance and console passed")


if __name__ == "__main__":
    main()
