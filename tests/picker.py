"""Exercise fzf itself in a controlling PTY, including paths that look like rg output."""
import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import sys
import tempfile
import termios
import time


def test(binary, width):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        url = "https://example.org/a?x=1&y=2#part"
        (root / "first.md").write_text(f"# Starter\n\n[web]({url})\n")
        opener = root / "xdg-open"
        opener.write_text('#!/bin/sh\nprintf "%s" "$1" > "$CHECK_URL"\nexit 1\n')
        opener.chmod(0o700)
        (root / "one :42: item.md").write_text(
            "# FirstMatch\n\n" + "body\n\n" * 45 + "DestinationHere\n")
        pid, fd = pty.fork()
        if not pid:
            os.chdir(folder)
            os.environ.update(CHECK_URL=str(root/"opened"), PATH=folder+":"+os.environ["PATH"])
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 32, width, 0, 0))
            os.environ.update(TERM="xterm-256color", SHELL="/bin/sh",
                              FZF_DEFAULT_OPTS="--color=prompt:#07c5b4",
                              PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, PTV_THEME="tide")
            for var in ["NO_COLOR", "FZF_DEFAULT_OPTS_FILE"]:
                os.environ.pop(var, None)
            os.execl(binary, binary, "--blocks", "first.md")

        def key(value, *tokens):
            os.write(fd, value)
            data = bytearray()
            deadline = time.monotonic() + 5
            while not all(t in data for t in tokens):
                if not select.select([fd], [], [], max(0, deadline-time.monotonic()))[0]:
                    raise AssertionError((value, tokens, data[-500:]))
                chunk = os.read(fd, 65536)
                data.extend(chunk)
                if b"\x1b[6n" in chunk:
                    os.write(fd, b"\x1b[1;1R")
        try:
            key(b"", b"Starter")
            key(b"F", b"LINK")
            key(b"a", b"xdg-open")
            assert (root / "opened").read_text() == url
            key(b" ff", b"7;197;180")
            key(b"item", b"FirstMatch")
            key(b"\r", b"FirstMatch", b"READ")
            key(b" fa", b"Anchors", b"FirstMatch")
            key(b"first", b"first")
            key(b"\r", b"READ", b"FirstMatch")
            key(b" fb", b"Buffers")
            key(b"first", b"Starter")
            key(b"\r", b"Starter", b"READ")
            key(b" fl", b"Grep")
            key(b"Destination", b"DestinationHere", b":93:1:")
            key(b"\r", b"DestinationHere", b"READ")
            os.write(fd, b"Q")
            _, status = os.waitpid(pid, 0)
            assert status == 0, status
        finally:
            os.close(fd)
            try:
                os.waitpid(pid, 0)
            except ChildProcessError:
                pass


if __name__ == "__main__":
    for width in (132, 76):
        test(str(Path(sys.argv[1]).resolve()), width)
    print("PASS · wide/narrow fzf, inherited colors, files, anchors, buffers, live grep and jump")
