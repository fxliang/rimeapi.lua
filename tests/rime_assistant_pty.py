"""Small Unix PTY driver shared by workbench and first-launch UI smoke tests."""
import errno
import fcntl
import os
import pty
import re
import select
import signal
import struct
import termios
import time
import unicodedata


def screen_rows(value):
    rows = [[" "] * 200 for _ in range(45)]
    row = col = 0
    text = bytes(value).decode("utf-8", errors="replace")
    for match in re.finditer(r"\x1b\[[0-?]*[ -/]*[@-~]|[^\x1b]", text):
        token = match.group()
        if token.startswith("\x1b["):
            args, command = token[2:-1], token[-1]
            if command in "Hf":
                parts = (args or "1;1").split(";")
                row, col = int(parts[0] or 1) - 1, int(parts[1] or 1) - 1
            elif command == "J" and args == "2":
                rows = [[" "] * 200 for _ in range(45)]
            elif command == "K" and 0 <= row < 45:
                rows[row][col:] = [" "] * (200 - col)
            elif command in "ABCD":
                amount = int(args or 1)
                row += amount if command == "B" else -amount if command == "A" else 0
                col += amount if command == "C" else -amount if command == "D" else 0
            continue
        if token == "\r":
            col = 0
        elif token == "\n":
            row += 1
        elif 0 <= row < 45 and 0 <= col < 200:
            rows[row][col] = token
            width = 2 if unicodedata.east_asian_width(token) in "WF" else 1
            if width == 2 and col + 1 < 200:
                rows[row][col + 1] = ""
            col += width
    return ["".join(r) for r in rows]


def normalized(value):
    return re.sub(r"\s+", "", "".join(screen_rows(value))).encode()


class Tui:
    def __init__(self, binary, args, cwd, env=None):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH",
                        int(os.environ.get("RIME_TEST_TUI_ROWS", 36)),
                        int(os.environ.get("RIME_TEST_TUI_COLS", 140)), 0, 0))
            os.chdir(cwd)
            os.execve(str(binary), [str(binary), *args],
                      {**os.environ, "TERM": "xterm-256color", **(env or {})})
        self.data = bytearray()

    def __enter__(self):
        return self

    def send(self, value):
        os.write(self.fd, value.encode() if isinstance(value, str) else value)

    def paste(self, text):
        self.send(b"\x1b[200~" + text.encode() + b"\x1b[201~")

    def _wait_screen(self, matches, failure):
        start = time.monotonic()
        while True:
            matched = matches()
            # A draw can span multiple PTY reads. Drain it before accepting a
            # match: while a permission card is being erased, its title can
            # disappear before its old label does. Acting on that mixed frame
            # can send the next command and confirmation together as a paste.
            ready = select.select([self.fd], [], [], 0.05 if matched else 0.1)[0]
            if matched and not ready:
                return
            if time.monotonic() - start > 10:
                raise AssertionError(failure())
            if ready:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError as err:
                    if err.errno != errno.EIO:
                        raise
                    raise AssertionError("TUI exited unexpectedly") from err
                if not chunk:
                    raise AssertionError("TUI exited unexpectedly")
                self.data.extend(chunk)

    def wait(self, text):
        text = text.encode() if isinstance(text, str) else text
        # Show screen cells, never raw streams (which might include sensitive input).
        self._wait_screen(
            lambda: normalized(text) in normalized(self.data),
            lambda: f"TUI missing {text!r}; screen={normalized(self.data)[:3500]!r}",
        )

    def wait_absent(self, text):
        text = text.encode() if isinstance(text, str) else text
        self._wait_screen(
            lambda: normalized(text) not in normalized(self.data),
            lambda: f"TUI still shows {text!r}",
        )

    def wait_composer(self, text):
        """Wait for a complete editor frame, not the same text in chat/menu."""
        def matches():
            rows = screen_rows(self.data)
            for row, value in enumerate(rows):
                if "Provider:" in value and "Model:" in value and row >= 2:
                    if rows[row - 2].strip() == text and not rows[row - 1].strip():
                        return True
            return False

        self._wait_screen(matches, lambda: "TUI composer did not reach the expected input")

    def click(self, text):
        self.wait(text)
        for row, line in enumerate(screen_rows(self.data)):
            column = line.find(text)
            if column >= 0:
                prefix = line[:column]
                cell = sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in prefix)
                self.send(f"\x1b[<0;{cell + 1};{row + 1}M")
                return
        raise AssertionError(f"No clickable text {text!r}")

    def finish(self):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            done, status = os.waitpid(self.pid, os.WNOHANG)
            if done:
                self.pid = None
                break
            if select.select([self.fd], [], [], 0.1)[0]:
                try:
                    self.data.extend(os.read(self.fd, 65536))
                except OSError as err:
                    if err.errno != errno.EIO:
                        raise
        else:
            raise AssertionError("TUI did not exit")
        while select.select([self.fd], [], [], 0)[0]:
            try:
                chunk = os.read(self.fd, 65536)
            except OSError as err:
                if err.errno == errno.EIO:
                    break
                raise
            if not chunk:
                break
            self.data.extend(chunk)
        assert os.waitstatus_to_exitcode(status) == 0
        assert b"\x1b[?1049l" in self.data, "alternate screen was not restored"

    def __exit__(self, *_):
        if self.pid is not None:
            os.kill(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        os.close(self.fd)
