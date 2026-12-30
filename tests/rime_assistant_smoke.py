"""Real bundled-librime acceptance smoke, without an AI account or live user data.

Usage: python tests/rime_assistant_smoke.py [path/to/rime-assistant] [runtime-directory]
"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / (
    "rime-assistant.exe" if sys.platform == "win32" else "rime-assistant"
)
RUNTIME = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else ROOT


def main():
    with tempfile.TemporaryDirectory(prefix="rime-assistant-smoke-") as tmp:
        tmp = Path(tmp)
        user, ws = tmp / "source user", tmp / "workspace with spaces"
        user.mkdir()
        original = b"patch:\n  schema_list:\n    - schema: luna_pinyin\n"
        (user / "default.custom.yaml").write_bytes(original)

        def run(*args, ok=True):
            result = subprocess.run(
                [str(BIN), "--workspace", str(ws), "--runtime", str(RUNTIME), *args],
                capture_output=True, text=True, encoding="utf-8", errors="replace",
            )
            if (result.returncode == 0) != ok:
                raise AssertionError(f"{args}: exit {result.returncode}\n{result.stdout}\n{result.stderr}")
            return result.stdout

        run("init", "--user", str(user), "--shared", str(RUNTIME / "shared"))
        suite = {
            "schema_id": "luna_pinyin",
            "cases": [{"name": "normal pinyin and default mode", "send": "a", "assertions": [
                {"kind": "candidate_contains", "text": "啊"},
                {"kind": "ascii_mode", "value": False},
            ]}],
        }
        suite_path = ws / "suite.json"
        suite_path.write_text(json.dumps(suite, ensure_ascii=False), encoding="utf-8")

        def check_native_run(*args):
            output = run(*args)
            for message in ("could not create logging", "error opening db", "db recovery failed"):
                assert message not in output.lower(), output
            report_name = "baseline.json" if "--baseline" in args else "latest.json"
            report = json.loads((ws / "reports" / report_name).read_text(encoding="utf-8"))
            run_dir = ws / report["run"]
            assert any(p.is_file() and p.stat().st_size for p in (run_dir / "log").iterdir()), "missing Rime logs"
            # schema_tester intentionally deletes its userdb after each deployment.
            # The console transport regression checks CURRENT before cleanup.

        check_native_run("test", "--baseline", "--trust-code")
        check_native_run("test", "--trust-code")
        first_report = json.loads((ws / "reports/latest.json").read_text(encoding="utf-8"))
        assert first_report["passed"]
        before = (ws / "work/user/default.custom.yaml").read_bytes()
        proposal = {
            "revision": first_report["revision"], "summary": "Set menu page size to 9 and retain ordinary input",
            "edits": [{"path": "user/default.custom.yaml", "expected_sha256": hashlib.sha256(before).hexdigest(),
                       "content": before.decode() + "  menu/page_size: 9\n"}],
            "suite": suite,
        }
        (ws / "proposal.json").write_text(json.dumps(proposal, ensure_ascii=False), encoding="utf-8")
        assert "page_size" in run("review")
        run("apply")
        run("export", "--output", str(tmp / "stale export"), ok=False)
        assert "page_size" in run("diff")
        run("test", "--trust-code")
        run("export", "--output", str(tmp / "accepted export"))
        assert (tmp / "accepted export/changes.diff").is_file()
        assert (user / "default.custom.yaml").read_bytes() == original
        assert (ws / "work/user/default.custom.yaml").read_bytes().endswith(b"  menu/page_size: 9\n")
        # A changed acceptance suite cannot reuse an older PASS, and genuine failures exit nonzero.
        suite["cases"][0]["assertions"][0]["text"] = "__intentionally_wrong_candidate__"
        suite_path.write_text(json.dumps(suite), encoding="utf-8")
        run("export", "--output", str(tmp / "invalid export"), ok=False)
        run("test", "--trust-code", ok=False)
        assert not json.loads((ws / "reports/latest.json").read_text(encoding="utf-8"))["passed"]
        run("export", "--output", str(tmp / "failed export"), ok=False)
    print("rime-assistant: real librime baseline/edit/accept/export/failure smoke passed")


if __name__ == "__main__":
    main()
