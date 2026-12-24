"""Drives `adzuki tui` through a pseudo-terminal: what it writes, what it refuses, and how it leaves the terminal.

    uv run tui_check.py ADZUKI

Every ledger is a fictional one in a temporary folder.
"""

import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pyte

ADZUKI = str(Path(sys.argv[1]).resolve())
UP, DOWN, RIGHT, LEFT, ENTER, ESC, TAB = "\x1b[A", "\x1b[B", "\x1b[C", "\x1b[D", "\r", "\x1b", "\t"
LEDGER = """option "title" "Fictional"
option "operating_currency" "CNY"
2026-01-01 open Assets:Bank:ICBC
2026-01-01 open Assets:Cash
2026-01-01 open Expenses:Food
2026-01-01 open Expenses:Transport
2026-01-01 open Income:Pay

2026-02-01 * "Employer" "Pay"
  Assets:Bank:ICBC   8,000.00 CNY
  Income:Pay        -8,000.00 CNY

2026-02-03 * "小店" "午饭"  ; kept as it is
  Expenses:Food   25.50 CNY
  Assets:Cash    -25.50 CNY

2026-02-05 * "Metro" "Ticket"
  Expenses:Transport   4 CNY
  Assets:Cash
"""


STARTED = []


class Tui:
    def __init__(self, ledger, *args, size=(100, 30), editor="true", stopped=False):
        self.screen = pyte.Screen(*size)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = b""
        self.master, slave = pty.openpty()
        self.resize(*size)
        self.before = termios.tcgetattr(slave)
        env = {**os.environ, "TERM": "xterm-256color", "EDITOR": editor}
        env.pop("VISUAL", None)
        command = [ADZUKI, "tui", str(ledger), "--lang", "en", "--today", "2026-02-10", *args]
        self.slave = slave

        # not the terminal's own session: with its leader gone, its modes couldn't be read any more
        self.process = subprocess.Popen(
            command, stdin=slave, stdout=slave, stderr=slave, env=env
        )
        STARTED.append(self.process)
        self.wait("q quit")

    def resize(self, columns, rows):
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        self.screen.resize(rows, columns)

    def read(self, quiet=0.06):
        while select.select([self.master], [], [], quiet)[0]:
            try:
                data = os.read(self.master, 65536)
            except OSError:
                return
            if not data:
                return
            self.raw += data
            self.stream.feed(data)

    @property
    def text(self):
        # the cell after a wide character is empty
        line = lambda y: "".join(self.screen.buffer[y][x].data for x in range(self.screen.columns))
        return "\n".join(line(y).rstrip() for y in range(self.screen.lines))

    def wait(self, *texts, gone=(), most=15):
        end = time.time() + most
        while time.time() < end:
            self.read()
            if all(t in self.text for t in texts) and not any(t in self.text for t in gone):
                return
        raise AssertionError(f"waited for {texts} without {gone}:\n{self.text}")

    def send(self, *keys):
        for k in keys:
            os.write(self.master, k.encode())
            self.read()

    def quit(self):
        self.send("q")
        self.ended(0)

    def ended(self, *codes):
        end = time.time() + 10
        while self.process.poll() is None and time.time() < end:
            self.read()
        code = self.process.poll()
        self.read()
        assert code in codes, (code, self.text)
        self.restored()
        os.close(self.slave)
        os.close(self.master)

    def restored(self):
        assert termios.tcgetattr(self.slave) == self.before, "the terminal's modes aren't as they were"
        for on, off in [(b"\x1b[?1049h", b"\x1b[?1049l"), (b"\x1b[?2004h", b"\x1b[?2004l")]:
            assert self.raw.rfind(off) > self.raw.rfind(on) >= 0, off
        assert self.raw.rfind(b"\x1b[?25h") > self.raw.rfind(b"\x1b[?25l"), "the cursor is hidden"


def script(folder, name, body):
    path = folder / name
    path.write_text(f"#!/bin/sh\n{body}\n")
    path.chmod(0o755)
    return str(path)


def expect(ledger, text, what):
    now = ledger.read_text()
    assert now == text, f"{what}:\n{now}"


def look(ledger, folder):
    t = Tui(ledger)
    t.wait("Income statement", "Net profit 7,970.50 CNY")
    t.send(ENTER)
    t.wait("Expenses:Food", "25.50")
    t.send(ESC, "4", "f", '"', ESC)
    t.wait("Journal", "Employer · Pay")
    t.send("f", 'payee:"Metro"', ENTER)
    t.wait("Metro", gone=["Employer"])
    t.send("f", *["\x7f"] * 13, ENTER)
    t.wait("Employer")
    # a filter that can't be read is said, and nothing else
    t.send("t", "nonsense", ENTER)
    t.wait("Can't read this time")
    t.send("t", *["\x7f"] * 8, "2026-01", ENTER, "]")
    t.wait("‹ 2026-02 ›", "Employer")
    t.resize(38, 12)
    t.process.send_signal(signal.SIGWINCH)
    t.wait("‹ 2026-02 ›", "8,000.00")
    t.resize(120, 40)
    t.process.send_signal(signal.SIGWINCH)
    # the keys on the last line, without letters
    t.send(ESC, LEFT, ENTER)
    t.ended(0)
    expect(ledger, LEDGER, "looking wrote")


NEW = """
2026-02-10 * "小店" "晚饭" #home
  Expenses:Food                                          30 CNY
  Assets:Cash                                           -30 CNY
"""


def add(ledger, folder):
    t = Tui(ledger)
    t.send("n", "小店", ENTER)
    # begun from the last time
    t.wait("Expenses:Food", "25.50 CNY", "Assets:Cash")
    t.send(*["\x7f"] * 2, "\x1b[200~晚\n饭\n\x1b[201~", ENTER)
    t.wait("晚", "饭")
    # the line end that was pasted is a space, and no Enter
    t.send(UP, "\x7f", "\x7f", "饭", ENTER, "#home", ENTER, ENTER)
    t.send(*["\x7f"] * 9, "30 CNY", ENTER, ENTER, *["\x7f"] * 10, "-30 CNY", ENTER, ENTER)
    t.wait("Goes in main.beancount", "#home", "Write")
    expect(ledger, LEDGER, "written before it was confirmed")
    # an Enter too many writes nothing more
    os.write(t.master, b"\r\r\r")
    t.wait("Written to main.beancount")
    t.quit()
    expect(ledger, LEDGER + NEW, "added")


def complete(ledger, folder):
    t = Tui(ledger)
    t.send("n", TAB, "x", TAB, TAB, "trans")
    t.wait("Expenses:Transport")
    t.send(ENTER, "7 CNY", ENTER, "ba", DOWN, UP, ENTER, ENTER, ENTER)
    t.wait("Goes in", "Expenses:Transport", "Assets:Bank:ICBC")
    t.send(ESC)
    t.wait("Review", "7 CNY")
    t.send(ESC)
    t.wait("Income statement")
    # an account that isn't open: the errors are said, and Enter goes back
    t.send("n", TAB, "x", TAB, TAB, "Expenses:New", ENTER, "7 CNY", ENTER, "Assets:Cash", ENTER, ENTER, ENTER)
    t.wait("It adds errors", "Expenses:New")
    t.send(ENTER)
    t.wait("Review")
    expect(ledger, LEDGER, "written with errors")
    t.send(TAB, ENTER) if "Goes in" in t.text else None
    os.kill(t.process.pid, signal.SIGTERM)
    t.ended(0)
    expect(ledger, LEDGER, "written when it was ended")


def change(ledger, folder):
    editor = script(folder, "ed", """sed -i.bak 's/25.50/26.50/g' "$1"; rm "$1.bak" """)
    t = Tui(ledger, editor=editor)
    t.send("4", DOWN, "e")
    t.wait("26.50 CNY", "Write", "Change again")
    expect(ledger, LEDGER, "written before it was confirmed")
    t.send(ENTER)
    t.wait("Written")
    now = LEDGER.replace("25.50", "26.50")
    expect(ledger, now, "changed")
    # the same entry, changed outside while it is in the editor
    editor = script(folder, "ed", f"""sed -i.bak 's/26.50/27/g' "$1"; sed -i.bak 's/午饭/早饭/' '{ledger}'""")
    t.wait("26.50 CNY")
    t.send("e")
    t.wait("27 CNY", "Write")
    t.send(ENTER)
    t.wait("nothing was written", "27 CNY")
    t.send(ENTER)
    now = now.replace("午饭", "早饭")
    expect(ledger, now, "written over a change")
    t.wait("Journal", "早")
    # a broken entry: the errors, and Enter changes again
    script(folder, "ed", """sed -i.bak 's/Expenses:Food/Expenses:Nowhere/' "$1" """)
    t.send("e")
    t.wait("Expenses:Nowhere", "Write")
    t.send(ENTER)
    t.wait("It adds errors")
    t.send(ESC)
    t.wait("Journal")
    expect(ledger, now, "written with errors")
    t.quit()
    left = list(Path(tempfile.gettempdir()).glob(f"adzuki-{t.process.pid}-*.beancount"))
    assert not left, left


def background(ledger, folder):
    """An editor that comes back at once and saves later."""
    editor = script(folder, "ed", """(sleep 1; sed -i.bak 's/25.50/29/g' "$1") >/dev/null 2>&1 &""")
    t = Tui(ledger, editor=editor)
    t.send("4", DOWN, "e")
    t.wait("25.50 CNY", "Write")
    t.wait("29 CNY")
    t.send(ENTER)
    t.wait("Written")
    t.quit()
    expect(ledger, LEDGER.replace("25.50", "29"), "changed later")


def delete(ledger, folder):
    t = Tui(ledger)
    t.send("4", "d")
    t.wait("Delete", "Metro")
    # Enter alone doesn't
    t.send(ENTER)
    t.wait("Journal", "Metro")
    expect(ledger, LEDGER, "deleted without being asked twice")
    t.send("d", RIGHT, ENTER)
    t.wait("Deleted", gone=["Metro"])
    t.quit()
    expect(ledger, LEDGER[: LEDGER.index('\n2026-02-05')], "deleted")


def outside(ledger, folder):
    t = Tui(ledger)
    t.send("4", DOWN, ENTER)
    t.wait("Expenses:Food")
    more = '\n2026-02-08 * "Later" "Added outside"\n  Expenses:Food  1 CNY\n  Assets:Cash\n'
    ledger.write_text(LEDGER + more)
    t.wait("Added outside")
    # the row is still the one that was chosen
    t.send("e")
    t.wait("kept as it is")
    t.send(ESC)
    # a file that can't be read as a ledger any more, and is again
    ledger.write_text(LEDGER + "\n2026-13-45 nonsense\n")
    t.wait("Errors 2")
    ledger.write_text(LEDGER)
    t.wait("Errors", gone=["Errors 2"])
    # stopped and brought back
    os.write(t.master, b"\x1a")
    end = time.time() + 5
    while time.time() < end and not os.waitpid(t.process.pid, os.WNOHANG | os.WUNTRACED)[0]:
        t.read()
    t.read()
    t.restored()
    os.kill(t.process.pid, signal.SIGCONT)
    t.wait("Journal", "Metro")
    t.send("\x03")
    t.ended(0)


def refuses(ledger, folder):
    done = subprocess.run([ADZUKI, "tui", str(ledger)], capture_output=True, stdin=subprocess.DEVNULL)
    assert done.returncode == 1 and b"needs a terminal" in done.stderr and not done.stdout, done
    done = subprocess.run([ADZUKI, "tui", str(folder / "none")], capture_output=True)
    assert done.returncode == 2, done


def closed(ledger, folder):
    """The window is closed: the program ends, and doesn't go round in circles."""
    t = Tui(ledger)
    os.close(t.slave)
    os.close(t.master)
    t.process.wait(10)
    expect(ledger, LEDGER, "written when the window was closed")


def run(case):
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder).resolve()
        ledger = folder / "main.beancount"
        ledger.write_text(LEDGER)
        case(ledger, folder)
    print(f"{case.__name__}: ok", flush=True)


CASES = [look, add, complete, change, background, delete, outside, closed, refuses]
try:
    with ThreadPoolExecutor() as pool:
        done = [(c, pool.submit(run, c)) for c in CASES]
    wrong = [(c.__name__, d.exception()) for c, d in done if d.exception()]
finally:
    for p in STARTED:
        if p.poll() is None:
            p.kill()
for name, e in wrong:
    print(f"{name}: {type(e).__name__}: {e}")
sys.exit(bool(wrong))
