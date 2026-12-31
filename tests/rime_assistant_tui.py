"""Composer is always active; ordinary letters are not workflow hotkeys."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from rime_assistant_pty import Tui, normalized, screen_rows

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "rime-assistant"


def main():
    with tempfile.TemporaryDirectory(prefix="rime-assistant-tui-") as tmp:
        # macOS temp paths can use /var, which canonicalizes to /private/var.
        # Match the canonical source paths stored and displayed by the assistant.
        tmp = Path(tmp).resolve()
        user, shared, ws = tmp / "user", tmp / "shared", tmp / "task"
        user.mkdir()
        shared.mkdir()
        subprocess.run([str(BIN), "--workspace", str(ws), "init", "--user", str(user),
                        "--shared", str(shared)], check=True, capture_output=True)
        env = {"HOME": str(tmp), "XDG_CONFIG_HOME": str(tmp / "config"), "RIME_AI_MODEL": ""}
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            rows = screen_rows(tui.data)
            assert rows[0].strip() == f"User: {user}", rows[0]
            assert rows[1].strip() == f"Shared: {shared}", rows[1]
            assert "Conversation" not in "".join(rows)
            assert "PgUp/PgDn" not in "".join(rows)
            tui.send("iaqrytbesc")
            tui.wait("iaqrytbesc")
            tui.send(b"\x15")
            tui.paste("先看看配置，不要修改")
            tui.wait("先看看配置")
            tui.send(b"\x15")
            tui.send("FIRST-EDITOR-ROW")
            tui.send(b"\x1b\r")  # Alt+Enter inserts a newline, not a submission.
            tui.send("SECOND-EDITOR-ROW")
            tui.wait("SECOND-EDITOR-ROW")
            rows = screen_rows(tui.data)
            metadata = next(i for i, row in enumerate(rows) if "Provider:" in row and "Model:" in row)
            assert "FIRST-EDITOR-ROW" in rows[metadata - 2]
            assert "SECOND-EDITOR-ROW" in rows[metadata - 1]
            assert not rows[metadata + 1].strip(), "leave bottom padding below composer metadata"
            assert "Total tokens" in rows[metadata + 2]
            tui.send(b"\x1b\r")
            tui.send("THIRD-EDITOR-ROW")
            tui.wait("THIRD-EDITOR-ROW")
            rows = screen_rows(tui.data)
            assert "SECOND-EDITOR-ROW" in rows[metadata - 2]
            assert "THIRD-EDITOR-ROW" in rows[metadata - 1]
            assert "FIRST-EDITOR-ROW" not in "".join(rows)
            tui.send(b"\x15")
            tui.send("/test\r")
            tui.wait("Run trusted Lua/plugins")
            tui.wait("[ Confirm ]  [ Cancel ]")
            rows = screen_rows(tui.data)
            action_row = next(row for row in rows if "[ Confirm ]" in row)
            assert "[ Confirm ]  [ Cancel ]" in action_row
            tui.click("[ Cancel ]")
            tui.wait_absent("Confirmation required")
            tui.send("/diff\r")
            tui.wait("No changes to copied resources")
            tui.send("/review\r")
            tui.wait("No saved proposal to review")
            assert b"Proposalnotapplied" not in normalized(tui.data)
            tui.send("/quit\r")
            tui.finish()
        assert not (ws / "runs").exists()
        assert not (ws / "proposal.json").exists()
        assert (ws / "conversation.json").is_file()
        saved = json.loads((ws / "conversation.json").read_text())
        assert [m["content"] for m in saved if m["role"] == "user"] == ["/test", "/diff", "/review"]
        review_index = next(i for i, m in enumerate(saved) if m["content"] == "/review")
        assert saved[review_index + 1]["content"].startswith("No saved proposal to review")
        assert saved[review_index + 1]["command_output"] is True
        assert all("command_output" not in m for m in saved if m["role"] == "user")
        proposal = {"revision": "outdated", "summary": "Old proposal", "edits": [],
                    "suite": {"schema_id": "test", "cases": []}}
        (ws / "proposal.json").write_text(json.dumps(proposal))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send(b"\x1b[A")  # Commands survive restart and can be recalled.
            tui.wait("/review — inspect saved proposal")
            tui.wait_composer("/review")
            rows = screen_rows(tui.data)
            metadata = next(i for i, row in enumerate(rows) if "Provider:" in row and "Model:" in row)
            assert rows[metadata - 2].strip() == "/review"
            tui.send("\r")
            tui.wait("The saved proposal is out of date")
            assert b"Proposalnotapplied" not in normalized(tui.data)
            assert b"Confirmationrequired" not in normalized(tui.data)
            tui.send("/quit\r")
            tui.finish()
        assert json.loads((ws / "proposal.json").read_text()) == proposal
        markdown = [
            {"role": "user", "content": "**literal**"},
            {"role": "assistant", "content": "## 结果\n\n- **通过** `page_size`\n\n|键|值|\n|---|---|\n|大小|8|"},
        ]
        (ws / "conversation.json").write_text(json.dumps(markdown))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            screen = "\n".join(screen_rows(tui.data))
            assert "**literal**" in screen and "## 结果" not in screen
            assert "• 通过 page_size" in screen and "│大小│" in screen
            tui.send("/quit\r")
            tui.finish()
        assert json.loads((ws / "conversation.json").read_text()) == markdown
        messages = [
            {"role": "assistant", "content": "\n".join([f"FIRST-{n}" for n in range(13)] + ["FIRST-TAIL"])},
            {"role": "assistant", "content": "\n".join([f"SECOND-{n}" for n in range(14)] + ["SECOND-TAIL"])},
        ]
        (ws / "conversation.json").write_text(json.dumps(messages))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("9 more lines")
            rows = screen_rows(tui.data)
            headers = [i for i, row in enumerate(rows) if row.startswith("▶ Assistant")]
            assert len(headers) == 2, "assistant fold markers must not have a rail"
            for header in headers:
                assert all(not rows[y].startswith("▏") for y in range(header, header + 8)), "assistant replies must not have a rail"
                assert not rows[header + 8].strip(), "leave a clear gap between message rails"
            assert b"SECOND-TAIL" not in normalized(tui.data)
            tui.send(b"\x0f")  # Ctrl+O expands only the latest visible message.
            tui.wait("SECOND-13")  # The header stays anchored; the tail may be below the viewport.
            assert b"FIRST-TAIL" not in normalized(tui.data)
            tui.send(b"\x0f")
            tui.wait("9 more lines")
            assert b"SECOND-TAIL" not in normalized(tui.data)
            tui.send(b"\x1b[<0;1;12M")  # Click the second message's header below the two directory rows.
            tui.wait("SECOND-13")
            tui.send(b"\x0f")
            tui.wait("9 more lines")
            tui.send("/fold\r")
            tui.wait("SECOND-TAIL")
            tui.send("/quit\r")
            tui.finish()
        assert json.loads((ws / "conversation.json").read_text()) == messages, "folding must not add chat messages"
        inputs = [
            {"role": "user", "content": "OLDER-INPUT\nsecond line"},
            {"role": "assistant", "content": "DO-NOT-RECALL"},
            {"role": "user", "content": "RECENT-INPUT"},
        ]
        (ws / "conversation.json").write_text(json.dumps(inputs))
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            rows = screen_rows(tui.data)
            user_header = next(i for i, row in enumerate(rows) if row.startswith("▏ You"))
            assert all(rows[y].startswith("▏ ") for y in range(user_header, user_header + 3)), "user rail must cover title and both input lines"
            tui.send(b"\x1b[A")  # Recall the latest single-line input and edit it.
            tui.send("-edited")
            tui.wait_composer("RECENT-INPUT-edited")
            tui.send(b"\x15\x1b[A\x1b[A")  # Clear and recall multiline input.
            tui.wait("second line")
            tui.send(b"\x1b[A\x1b[B")  # Multiline history uses arrows for cursor movement.
            tui.send("-multiline")
            tui.wait("second line-multiline")
            tui.send(b"\x15\x1b[A\x1b[B")  # Down past latest returns to empty.
            tui.send("FRESH-DRAFT")
            tui.wait_composer("FRESH-DRAFT")
            rows = screen_rows(tui.data)
            metadata = next(i for i, row in enumerate(rows) if "Provider:" in row and "Model:" in row)
            assert rows[metadata - 2].strip() == "FRESH-DRAFT"
            assert not rows[metadata - 1].strip()
            tui.send(b"\x15/quit\r")
            tui.finish()
        assert json.loads((ws / "conversation.json").read_text()) == inputs
        # /clear is explicit, cancellable, persistent, and does not reset edits.
        for directory in ["runs/old", "checkpoints/old", "reports"]:
            (ws / directory).mkdir(parents=True, exist_ok=True)
        for name in ["runs/old/cache", "checkpoints/old/snapshot.json", "reports/latest.json",
                     "suite.json", "writeback.json", "work/user/keep.yaml"]:
            (ws / name).write_text("keep")
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait("Message · Enter send")
            tui.send("/clear\r")
            tui.wait("Clear conversation, input history")
            tui.wait("[ Confirm ]  [ Cancel ]")
            assert (ws / "runs/old/cache").exists()
            assert (ws / "checkpoints/old/snapshot.json").exists()
            tui.send(b"\x1b")
            tui.wait_absent("Confirmation required")
            assert (ws / "runs/old/cache").exists()
            assert (ws / "checkpoints/old/snapshot.json").exists()
            tui.send("/clear\r")
            tui.wait("Clear conversation, input history")
            tui.click("[ Confirm ]")
            cleared_notice = "History, token totals and test cache cleared"
            tui.wait(cleared_notice)
            assert not (ws / "runs").exists()
            assert not (ws / "checkpoints").exists()
            assert b"RECENT-INPUT" not in normalized(tui.data)
            tui.send(b"\x1b[A")
            tui.send("FRESH-AFTER-CLEAR")
            tui.wait_composer("FRESH-AFTER-CLEAR")
            rows = screen_rows(tui.data)
            metadata = next(i for i, row in enumerate(rows) if "Provider:" in row and "Model:" in row)
            assert rows[metadata - 2].strip() == "FRESH-AFTER-CLEAR"
            tui.send(b"\x15/quit\r")
            tui.finish()
        cleared = json.loads((ws / "conversation.json").read_text())
        assert len(cleared) == 1 and cleared[0]["content"].startswith(cleared_notice)
        assert json.loads((ws / "proposal.json").read_text()) == proposal
        for name in ["reports/latest.json", "suite.json", "writeback.json", "work/user/keep.yaml"]:
            assert (ws / name).read_text() == "keep"
        with Tui(BIN, ["--workspace", str(ws)], ROOT, env) as tui:
            tui.wait(cleared_notice)
            tui.send("/rewind\r")
            tui.wait("No rewind checkpoint is available")
            tui.send("/baseline\r")
            tui.wait("Unknown command")
            assert not (ws / "runs").exists()
            tui.send("/quit\r")
            tui.finish()
    print("rime-assistant: always-active composer/Unicode/permission/cancel/restore passed")


if __name__ == "__main__":
    main()
