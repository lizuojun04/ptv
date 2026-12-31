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
        env = dict(os.environ, EDITOR=str(editor), PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, PTV_THEME="tide")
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

        def expect(*tokens):
            deadline = time.monotonic() + 5
            text = bytearray()
            while not all(token in text for token in tokens):
                ready = select.select([master], [], [], max(0, deadline - time.monotonic()))[0]
                if not ready:
                    raise AssertionError((tokens, text[-500:]))
                text += os.read(master, 65536)
            return text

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
            expect(b"VISUAL", b"\x1b[?25l")
            copied(b"jy", "# UPLOADED\n\nBody")
            os.write(master, b"q")
            expect(b"READ")
            os.write(master, b"ii")
            expect(b"NORMAL", b"\x1b[2 q", b"\x1b[?25h", b"\x1b[2;3H")
            os.write(master, b"$")
            assert b"\x1b[?25l" not in expect(b"\x1b[2;12H")
            os.write(master, b"0")
            expect(b"\x1b[2;3H")
            os.write(master, b":")
            expect(b"\x1b[6 q", b"\x1b[8;4H")
            os.write(master, b"\x1b")
            expect(b"\x1b[2 q", b"\x1b[2;3H")
            os.write(master, b"\x1b[B\x1b[Ajki")
            expect(b"INSERT", b"\x1b[6 q")
            os.write(master, "中".encode())
            expect(b"\x1b[2;5H")
            os.write(master, b"\x7fNew jkqq")
            expect(b"READ", b"\x1b[?25l")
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
            expect(b"\x1b[0 q", b"\x1b[?25h")
            assert app.wait(timeout=3) == 0
            assert termios.tcgetattr(slave)[3] & termios.ICANON
        finally:
            if app.poll() is None:
                app.kill()
                app.wait()
            os.close(master)
            os.close(slave)
    print("PASS ·", "Vim-only" if vim_only else "default", "· reload, normal/insert, rapid jkqq, o/O, blank lines, block history, OSC 52 paths, Space w, Ctrl+e, terminal restore")


def handoff(binary, warm=False):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        doc = root / "sample # & % 文档.md"
        doc.write_text("BeforeEdit\n")
        config = root / "nvim/init.vim"
        config.parent.mkdir()
        config.write_text("""
set shortmess+=I
if has('nvim-0.9')
  call writefile([string(getpid())], 'init-pid')
  autocmd BufReadPost * call writefile([string(getpid())], 'read-pid')
endif
if exists(':detach') == 2
  call writefile([], 'detachable')
endif
function! Finish()
  if exists(':detach') == 2 && v:exiting == 0
    call wait(3000, {-> filereadable('release')})
  endif
  call writefile([string(v:exiting)], 'finished')
endfunction
autocmd VimLeave * call Finish()
""")
        env = dict(os.environ, EDITOR=f"nvim -n -i NONE -u {config}", TERM="xterm-256color",
                   PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, XDG_STATE_HOME=folder, XDG_DATA_HOME=folder,
                   PTV_THEME="tide", LC_ALL="C")
        if warm:
            env.update(EDITOR="nvim", XDG_CACHE_HOME=folder)
            env.pop("NVIM_APPNAME",None)
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 120, 0, 0))
        app = subprocess.Popen([binary, "--blocks", doc], cwd=root, env=env,
                               stdin=slave, stdout=slave, stderr=slave)

        def press(keys, expected):
            os.write(master, keys)
            deadline = time.monotonic() + 5
            output = bytearray()
            while expected not in output:
                if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                    raise AssertionError((keys, expected, output[-500:]))
                data = os.read(master, 65536)
                # Answer the terminal query Neovim waits for before releasing the TTY.
                if b"\x1b[c" in data:
                    os.write(master, b"\x1b[?1;2c")
                output.extend(data)
            return output

        try:
            press(b"", b"READ")
            if warm:
                deadline = time.monotonic() + 3
                while not (root / "init-pid").exists() and time.monotonic() < deadline:
                    time.sleep(.01)
                server = (root / "init-pid").read_text()
                assert not (root / "read-pid").exists()
            press(b"\x05", b"BeforeEdit")
            if warm:
                assert (root / "read-pid").read_text() == server
            press(b":call setline(1, 'SavedByNvim')\r:q\r", b"E37")
            assert doc.read_text() == "BeforeEdit\n"
            screen = press(b"\x1b:wq\r", b"READ")
            assert b"SavedByNvim" in screen
            assert doc.read_text() == "SavedByNvim\n"
            press(b"i", b"BLOCK")
            if (root / "detachable").exists():
                assert not (root / "finished").exists()
            (root / "release").touch()
            deadline = time.monotonic() + 3
            while not (root / "finished").exists() and time.monotonic() < deadline:
                time.sleep(.01)
            assert (root / "finished").read_text().strip() == "0"
            press(b"q", b"READ")
            press(b"\x05", b"SavedByNvim")
            press(b":cq 7\r", b"Editor exited")
            os.write(master, b"Q")
            assert app.wait(timeout=3) == 0
        finally:
            if app.poll() is None:
                app.terminate()
                app.wait(timeout=3)
            os.close(master)
            os.close(slave)
    print("PASS · Neovim Ctrl+e", "preheated" if warm else "custom", "· unsaved buffer, write, asynchronous exit, error status")


if __name__ == "__main__":
    binary = str(Path(sys.argv[1]).resolve()) if len(sys.argv) > 1 else shutil.which("ptv")
    main(binary)
    if shutil.which("nvim"):
        handoff(binary)
        version = subprocess.check_output(["nvim", "--version"],text=True).splitlines()[0]
        if tuple(int(n) for n in version.split("v",1)[1].split(".")[:2]) >= (0,9):
            handoff(binary, warm=True)
    if shutil.which("vim"):
        main(binary, vim_only=True)
