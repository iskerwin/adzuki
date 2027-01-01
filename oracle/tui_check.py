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
from wcwidth import wcwidth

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
    def __init__(self, ledger, *args, size=(100, 30), editor="true", lang="en", ready="q quit"):
        self.screen = pyte.Screen(*size)
        self.stream = pyte.ByteStream(self.screen)
        self.raw = b""
        self.master, slave = pty.openpty()
        self.resize(*size)
        self.before = termios.tcgetattr(slave)
        env = {**os.environ, "TERM": "xterm-256color", "LC_ALL": "en_US.UTF-8", "EDITOR": editor}
        env.pop("VISUAL", None)
        command = [ADZUKI, "tui", str(ledger), "--today", "2026-02-10", *args]
        command += ["--lang", lang] if lang else []
        self.slave = slave

        # not the terminal's own session: with its leader gone, its modes couldn't be read any more
        self.process = subprocess.Popen(
            command, stdin=slave, stdout=slave, stderr=slave, env=env
        )
        STARTED.append(self.process)
        self.wait(ready)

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
        return "\n".join(self.line(y) for y in range(self.screen.lines))

    def line(self, y):
        out = ""
        for x in range(self.screen.columns):
            c = self.screen.buffer[y][x].data
            # the cell after a wide character is empty; a terminal makes it a space once that is written over
            wide = x > 0 and wcwidth(self.screen.buffer[y][x - 1].data or " ") == 2
            out += c or ("" if wide else " ")
        return out.rstrip()

    def wait(self, *texts, gone=(), most=15):
        end = time.time() + most
        while time.time() < end:
            self.read()
            if all(t in self.text for t in texts) and not any(t in self.text for t in gone):
                return
        raise AssertionError(f"waited for {texts} without {gone}:\n{self.text}")

    def send(self, *keys):
        for k in keys:
            drawn = len(self.raw)
            os.write(self.master, k.encode())
            self.read()
            # A lone Esc written just before an arrow's escape sequence can reach the program in the same read, where
            # "\x1b\x1b[D" is not Esc then Left but Esc, "[" and "D". A person never types them that close. A fixed
            # pause was not always long enough on a busy runner, so wait until the program has drawn what the Esc did,
            # which it does only after reading it by itself, and give up after two seconds for an Esc that changes
            # nothing on the screen.
            if k == ESC:
                end = time.time() + 2
                while len(self.raw) == drawn and time.time() < end:
                    self.read()
                time.sleep(0.05)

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
    # what was typed isn't lost
    t.wait("nothing was written", "changed or removed", "27 CNY", "Drop")
    now = now.replace("午饭", "早饭")
    expect(ledger, now, "written over a change")
    t.send(RIGHT, ENTER)
    t.wait("Journal", "早")
    # an entry put in before it meanwhile is no conflict
    first = '\n2026-01-15 * "Before"\n  Expenses:Food  2 CNY\n  Assets:Cash\n'
    head, tail = now.split("\n2026-02-01", 1)
    script(folder, "ed", f"""sed -i.bak 's/26.50/28/g' "$1"; cp '{folder}/before' '{ledger}'""")
    (folder / "before").write_text(head + first + "\n2026-02-01" + tail)
    t.send("e")
    t.wait("28 CNY", "Write")
    t.send(ENTER)
    t.wait("Written")
    now = head + first + "\n2026-02-01" + tail.replace("26.50", "28")
    expect(ledger, now, "changed after another was put in")
    # gone meanwhile: what was typed stays in its file
    script(folder, "ed", f"""sed -i.bak 's/28/31/g' "$1"; rm "$1.bak"; cp '{folder}/gone' '{ledger}'""")
    kept = now
    a, b = now.index('\n2026-02-03'), now.index('\n2026-02-05')
    (folder / "gone").write_text(now[:a] + now[b:])
    t.send("e")
    t.wait("31 CNY", "Write")
    t.send(ENTER)
    t.wait("changed or removed", "31 CNY")
    t.send(ENTER)
    t.wait("Journal")
    expect(ledger, kept[:a] + kept[b:], "written though it was gone")
    left = list(Path(tempfile.gettempdir()).glob(f"adzuki-{t.process.pid}-*.beancount"))
    assert len(left) == 1 and "31 CNY" in left[0].read_text(), left
    left[0].unlink()
    ledger.write_text(kept)
    t.wait("Before", "小")
    now = kept
    # a broken entry: the errors, and Enter changes again
    script(folder, "ed", """sed -i.bak 's/Expenses:Food/Expenses:Nowhere/' "$1" """)
    t.send(UP, "e")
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


def long(ledger, folder):
    """Entries, forms and journals longer than the window."""
    many = "".join(f"  Expenses:Food  {i}.25 CNY\n" for i in range(1, 31))
    days = "".join(
        f'\n2025-{1 + i // 28 % 12:02}-{1 + i % 28:02} * "Shop {i:04}" "x"\n  Expenses:Food  1 CNY\n  Assets:Cash\n'
        for i in range(1100)
    )
    opens = LEDGER.replace("2026-01-01 open", "2024-01-01 open")
    big = f'\n2026-02-09 * "Big" "Thirty"\n{many}  Assets:Cash\n'
    ledger.write_text(opens + days + big)
    t = Tui(ledger, size=(80, 24))
    t.send("4", DOWN * 17)
    # a row on the last line shows what it opens
    name = [line for line in t.text.splitlines() if " · x" in line][-1].split(" · ")[0].split()[-1]
    t.send(DOWN * 10, ENTER)
    lines = t.text.splitlines()
    assert sum("Assets:Cash" in line for line in lines) == 1, (name, t.text)
    t.send(ENTER, "\x1b[H", ENTER)
    t.wait("1.25 CNY")
    assert "30.25" not in t.text
    t.send(DOWN * 14)
    t.wait("30.25 CNY", "Assets:Cash")
    t.send(DOWN, ENTER)
    t.wait("Metro", "Expenses:Transport", "Assets:Cash")
    # past the end of a part is the next one, and back, from either end
    for order in ["", "o"]:
        t.send(*order)
        t.wait("1–500 / ")
        t.send("\x1b[F", DOWN)
        t.wait("501–1000 / ")
        t.send(UP)
        t.wait("1–500 / ")
        t.send("\x1b[F", DOWN, "\x1b[F", DOWN)
        t.wait("1001–")
        t.send("4")
    # an account, and the keys below without a letter
    t.send("4", "n", "Big", ENTER)
    t.wait("Date", "1.25 CNY")
    t.send(ENTER, ENTER, *[ENTER] * 60)
    t.wait("30.25 CNY", "Assets:Cash")
    t.send(*[ENTER] * 3)
    t.wait("Goes in", "Write", "↑↓")
    t.send(ENTER)
    t.wait("Written")
    assert ledger.read_text().count('"Big" "Thirty"') == 2
    # what is wrong is in sight however long the form
    t.send("n", "Big", ENTER, *[ENTER] * 4, "\x7f" * 30, "Nowhere", *[ENTER] * 61)
    assert "Nowhere" in t.line(3) and "Review" not in t.line(3), t.text
    t.send(ESC)
    t.quit()


def keys(ledger, folder):
    """An account page by the arrows, Tab, Enter and Esc alone."""
    t = Tui(ledger)
    t.send(ENTER)
    t.wait("Expenses:Food")
    t.send(TAB, *[RIGHT] * 5, ENTER)
    t.wait("New transaction")
    t.send(ESC, TAB, *[LEFT] * 2, ENTER)
    t.wait("Delete", "午饭", "Back")
    t.send(ENTER, ESC)
    t.wait("Income statement")
    t.quit()
    expect(ledger, LEDGER, "looking wrote")


def language(ledger, folder):
    """The ledger's option comes before the terminal's language, and what is said before both."""
    ledger.write_text(LEDGER + '2026-01-01 custom "fava-option" "language" "zh"\n')
    t = Tui(ledger, lang=None, ready="退出")
    t.wait("利润表", "净利润")
    t.quit()
    t = Tui(ledger)
    t.wait("Income statement")
    t.quit()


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


CASES = [look, add, complete, change, background, delete, outside, long, keys, language, closed, refuses]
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
