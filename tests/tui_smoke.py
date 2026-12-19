#!/usr/bin/env python3
"""End-to-end TUI smoke test for kipple.

Drives the real binary through a pty: picker → filter → form → execute →
exit. The pty byte stream is fed into a small terminal emulator (cursor
moves, SGR, alternate screen, clear) and assertions are made against the
reconstructed screen, because ratatui only emits changed cells.

Usage: python3 tests/tui_smoke.py [binary] [snippets-dir]
"""
import fcntl
import os
import pty
import re
import select
import struct
import subprocess
import sys
import termios
import time

BINARY = sys.argv[1] if len(sys.argv) > 1 else "target/debug/kipple"
SNIPPETS = sys.argv[2] if len(sys.argv) > 2 else "assets"


class Screen:
    """Minimal terminal emulator: 80x24, cursor moves, SGR, alt screen."""

    def __init__(self, rows=24, cols=80):
        self.rows, self.cols = rows, cols
        self.primary = self._blank()
        self.alt = None  # None → showing primary
        self.cx = self.cy = 0
        self.saved_cursor = (0, 0)

    def _blank(self):
        return [[" "] * self.cols for _ in range(self.rows)]

    @property
    def grid(self):
        return self.alt if self.alt is not None else self.primary

    def feed(self, data: bytes):
        text = data.decode("utf-8", "replace")
        i = 0
        while i < len(text):
            ch = text[i]
            if ch == "\x1b":
                m = re.match(r"\x1b\[[0-9;?]*[A-Za-z]", text[i:])
                if m:
                    seq = m.group(0)
                    i += len(seq)
                    final = seq[-1]
                    if final == "H":
                        nums = seq[2:-1].split(";")
                        row = int(nums[0]) if nums and nums[0] else 1
                        col = int(nums[1]) if len(nums) > 1 and nums[1] else 1
                        self.cy, self.cx = row - 1, col - 1
                    elif final == "J" and seq in ("\x1b[2J", "\x1b[3J"):
                        for r in range(self.rows):
                            for c in range(self.cols):
                                self.grid[r][c] = " "
                    elif seq == "\x1b[?1049h":
                        self.saved_cursor = (self.cy, self.cx)
                        self.alt = self._blank()
                        self.cy = self.cx = 0
                    elif seq == "\x1b[?1049l":
                        self.alt = None
                        self.cy, self.cx = self.saved_cursor
                    # SGR ('m'), cursor visibility ('?25l/h'), …: ignored
                    continue
                i += 1  # unknown escape: skip the ESC
                continue
            if ch == "\r":
                self.cx = 0
            elif ch == "\n":
                self.cy = min(self.cy + 1, self.rows - 1)
            else:
                if 0 <= self.cy < self.rows and 0 <= self.cx < self.cols:
                    self.grid[self.cy][self.cx] = ch
                self.cx += 1
            i += 1

    def view(self):
        """Text of the visible screen (alt if active)."""
        return "\n".join("".join(r) for r in self.grid)

    def everything(self):
        """Visible screen plus the primary screen (holds command output)."""
        primary = "\n".join("".join(r) for r in self.primary)
        return self.view() + "\n" + primary


failures = []


def check(desc, ok):
    print(("PASS " if ok else "FAIL ") + desc)
    if not ok:
        failures.append(desc)


class Session:
    """One kipple process attached to a pty."""

    def __init__(self):
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        env = dict(os.environ, TERM="xterm-256color")
        self.proc = subprocess.Popen(
            [BINARY, "--dir", SNIPPETS],
            stdin=slave,
            stdout=slave,
            stderr=slave,
            env=env,
            close_fds=True,
        )
        os.close(slave)
        self.master = master
        self.screen = Screen()

    def _pump(self, timeout):
        ready, _, _ = select.select([self.master], [], [], timeout)
        if not ready:
            return False
        try:
            chunk = os.read(self.master, 8192)
        except OSError:
            return False
        if not chunk:
            return False
        self.screen.feed(chunk)
        return True

    def wait_for(self, needle, timeout=15.0, all_screens=False):
        """Wait until `needle` appears on screen."""
        deadline = time.time() + timeout
        while time.time() < deadline:
            haystack = self.screen.everything() if all_screens else self.screen.view()
            if needle in haystack:
                return True
            if not self._pump(0.1):
                if self.proc.poll() is not None:
                    break
        haystack = self.screen.everything() if all_screens else self.screen.view()
        return needle in haystack

    def send(self, keys):
        os.write(self.master, keys.encode())

    def wait_exit(self, timeout=10):
        try:
            code = self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            code = None
        # Drain whatever is left so the primary screen is complete.
        while self._pump(0.05):
            pass
        os.close(self.master)
        return code


# 1. picker renders, filters, then runs greet and exits
s = Session()
check("picker renders with snippets", s.wait_for("greet") and s.wait_for("serve"))
check("picker shows count", s.wait_for("4/4 shown"))

s.send("pal")
check("filter 'pal' narrows to 1 match", s.wait_for("1/4 shown"))
check("filtered list shows palindrome", "Is a word a palindrome" in s.screen.view())
check("filtered list hides others", "serve" not in s.screen.view())

s.send("\x7f\x7f\x7f")
check("clearing filter restores list", s.wait_for("4/4 shown") and "Greet someone" in s.screen.view())

s.send("greet\r")
check("form opens for greet", s.wait_for("Who to greet"))
check("form shows all fields", s.wait_for("Greeting word") and s.wait_for("Language"))

s.send("Ada")
check("typed value appears in field", s.wait_for("Ada") and "Ada" in s.screen.view())

s.send("\r\r\r")
check("snippet executes with values", s.wait_for("Hello, Ada!", all_screens=True))
code = s.wait_exit()
check("exits after running greet (code=0)", code == 0)
check("output stays on normal screen", "Hello, Ada!" in s.screen.everything())
check("does not return to picker", "4/4 shown" not in s.screen.view())

# 2. checkbox snippet also runs and exits
s = Session()
check("second session shows picker", s.wait_for("base64"))
s.send("base64\r")
check("base64 form shows checkbox", s.wait_for("Text to encode") and s.wait_for("[ ]"))
s.send("hello\r")  # fill the required text, advance to the checkbox
s.send(" ")  # space toggles it
check("space toggles checkbox", s.wait_for("[x]"))
s.send("\r")  # last field → submit
check("checkbox snippet runs", s.wait_for("aGVsbG8=", all_screens=True))
check("exits after running base64 (code=0)", s.wait_exit() == 0)

# 3. esc quits without running
s = Session()
check("third session shows picker", s.wait_for("greet"))
s.send("\x1b")
check("exits cleanly on esc (code=0)", s.wait_exit() == 0)

if failures:
    print(f"\n{len(failures)} step(s) failed")
    sys.exit(1)
print("\nall steps passed")
