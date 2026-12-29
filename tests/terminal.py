"""Exercise the installed binary, including terminal handoff and filesystem events."""
import base64
import fcntl
import os
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time


def main(binary, vim_only=False):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        doc = root / "read.md"
        doc.write_text("# HeadingX\n\nBody\n")
        source = root / "source.py"
        source.write_text("print('Alpha')\n")
        editor = root / "external"
        editor.write_text('#!/bin/sh\nprintf "print(1234567)\\n" > "$1.new" && mv "$1.new" "$1"\n')
        editor.chmod(0o700)
        env = dict(os.environ, EDITOR=str(editor), XDG_CONFIG_HOME=folder, PTV_THEME="tide")
        if vim_only:
            tools = root / "bin"
            tools.mkdir()
            shim = tools / "vim"
            shim.write_text('#!/bin/sh\nif [ "$1" = "-N" ]; then exec "$REAL_VIM" "$@"; fi\nexec "$TEST_EDITOR" "$@"\n')
            shim.chmod(0o700)
            (tools / "mv").symlink_to(shutil.which("mv"))
            env.update(PATH=str(tools), REAL_VIM=shutil.which("vim"), TEST_EDITOR=str(editor))
            env.pop("EDITOR")
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 120, 0, 0))
        app = subprocess.Popen(
            [binary, "--blocks", doc, source], cwd=root, env=env,
            stdin=slave, stdout=slave, stderr=slave,
        )

        def expect(token):
            deadline = time.monotonic() + 5
            text = bytearray()
            while token not in text:
                ready = select.select([master], [], [], max(0, deadline - time.monotonic()))[0]
                if not ready:
                    raise AssertionError((token, text[-500:]))
                text += os.read(master, 65536)

        def copied(keys, value):
            os.write(master, keys)
            expect(b"\x1b]52;c;" + base64.b64encode(value.encode()) + b"\x07")

        def saved(keys, text):
            os.write(master, keys)
            deadline = time.monotonic() + 5
            while doc.read_text() != text:
                if time.monotonic() >= deadline:
                    raise AssertionError((keys, doc.read_text(), text))
                if select.select([master], [], [], 0.05)[0]:
                    os.read(master, 65536)

        try:
            expect(b"HeadingX")
            replacement = root / "agent"
            replacement.write_text("# UPLOADED\n\nBody\n")
            replacement.replace(doc)
            expect(b"UPLOADED")
            os.write(master, b"v")
            expect(b"VISUAL")
            copied(b"jy", "# UPLOADED\n\nBody")
            os.write(master, b"q")
            expect(b"READ")
            os.write(master, b"ii")
            expect(b"NORMAL")
            os.write(master, b"\x1b[B\x1b[Ajki")
            expect(b"INSERT")
            os.write(master, b"New jkqq")
            expect(b"READ")
            assert doc.read_text() == "New # UPLOADED\n\nBody\n"
            original = doc.read_text()
            copied(b"iy", "New # UPLOADED")
            pasted = "New # UPLOADED\n\nNew # UPLOADED\n\nBody\n"
            saved(b"p", pasted)
            saved(b"u", original)
            saved(b"r", pasted)
            saved(b"d", original)
            os.write(master, b"ggo")
            expect(b"INSERT")
            middle = "New # UPLOADED\n\nMiddle\n\n\n\nBody\n"
            saved(b"Middle\r\rjkq", middle)
            copied(b"y", "Middle\n\n")
            saved(b"iGiEndjkq", "New # UPLOADED\n\nMiddle\n\nEnd\n\nBody\n")
            saved(b"u", middle)
            saved(b"u", original)
            saved(b"OFirstjkq", "First\n\n" + original)
            saved(b"u", original)
            copied(b"q ecc", str(doc))
            copied(b"cd", str(root))
            copied(b"cf", "read.md")
            copied(b"cn", "read")
            copied(b"cr", "read.md")
            os.write(master, b"q")
            os.write(master, b" j")
            expect(b"Alpha")
            os.write(master, b"\x05")
            expect(b"1234567")
            assert source.read_text() == "print(1234567)\n"
            os.write(master, b" w")
            expect(b"UPLOADED")
            os.write(master, b" w")
            expect(b"Open a file")
            os.write(master, b"Q")
            assert app.wait(timeout=3) == 0
            assert termios.tcgetattr(slave)[3] & termios.ICANON
        finally:
            if app.poll() is None:
                app.kill()
                app.wait()
            os.close(master)
            os.close(slave)
    print("PASS ·", "Vim-only" if vim_only else "default", "· reload, normal/insert, rapid jkqq, o/O, blank lines, block history, OSC 52 paths, Space w, Ctrl+e, terminal restore")


if __name__ == "__main__":
    binary = str(Path(sys.argv[1]).resolve()) if len(sys.argv) > 1 else shutil.which("ptv")
    main(binary)
    if shutil.which("vim"):
        main(binary, vim_only=True)
