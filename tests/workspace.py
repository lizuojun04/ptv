"""Local end-to-end SSH workspace tests. Only the SSH hop is substituted."""
from contextlib import contextmanager
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile
import time


def executable(path, body):
    path.write_text("#!/bin/sh\nset -eu\n" + body)
    path.chmod(0o700)


def exercise(binary, base):
    host = base / "host"
    host.mkdir()
    file = host / "read me.md"
    file.write_text("# One\n\nTwo\n\nThree\n")
    other = host / "other.md"
    other.write_text("# Next file")
    (host / "long.md").write_text("first paragraph\n\n" * 180 + "FINDTHIS unique line\n")
    pid = base / "helper"
    stop = base / "disconnected"
    executable(base / "ssh", """
        test ! -f "$TEST_ROOT/disconnected"
        echo $$ > "$TEST_ROOT/helper"
        export PTV_HOME="$TEST_ROOT/peer" HOME="$TEST_ROOT/host"
        cd "$TEST_ROOT/host"
        echo PTV_READY
        exec "$TEST_BIN" --bridge
    """)
    executable(base / "editor", """
        if grep -q '<<<<<<< Local' "$1"; then
            echo '# Resolved' > "$1"
        else
            echo '# Editor' > "$1"
            while [ -e "$TEST_ROOT/hold" ]; do sleep 0.05; done
        fi
    """)
    env = {
        "TMPDIR": str(base), "TEST_ROOT": str(base), "EDITOR": str(base / "editor"),
        "TEST_BIN": str(binary), "PATH": str(base) + ":" + os.environ["PATH"],
        "XDG_STATE_HOME": str(base / "state"), "XDG_CONFIG_HOME": str(base),
    }
    executable(base / "run", 'echo $$ > "$TEST_ROOT/client"\nexec "$TEST_BIN" "$@"\n')
    env["PTV_HOME"] = str(base / "local")
    subprocess.run([binary, "name", "test"], check=True, env={**os.environ, **env, "PTV_HOME": str(base / "peer"), "HOME": str(host)})
    socket = f"ptv-test-{os.getpid()}"

    def tm(*args):
        return subprocess.check_output(["tmux", "-L", socket, *args], text=True)

    def screen():
        return tm("capture-pane", "-p")

    def key(*keys):
        tm("send-keys", *keys)

    def wait(check):
        until = time.monotonic() + 8
        while time.monotonic() < until:
            if check() if callable(check) else check in screen():
                return
            time.sleep(0.04)
        raise AssertionError((check, screen(), file.read_text() if file.exists() else "deleted"))

    @contextmanager
    def client():
        cmd = shlex.join(["env", *(f"{k}={v}" for k, v in env.items()),
                           str(base / "run"), "--blocks", "test:read me.md"])
        tm("-f", "/dev/null", "new-session", "-d", "-x", "112", "-y", "28",
           cmd + "; echo STATUS-$?; sleep 15")
        try:
            yield
        finally:
            tm("kill-server")
            time.sleep(0.12)

    def edit(suffix):
        key("iggi")
        wait("NORMAL")
        key("A", suffix)
        wait("INSERT")

    def disconnect():
        stop.touch()
        os.kill(int(pid.read_text()), signal.SIGKILL)
        # The host list can go offline before the document session.
        wait(lambda: " Offline" in screen().splitlines()[-1])

    with client():
        wait("✓ Synced")
        replacement = host / "tmp"
        replacement.write_text("# New\n\nTwo\n\nThree\n")
        replacement.replace(file)
        wait("# New")
        edit("X")
        file.write_text("# New\n\nChanged\n\nThree\n")
        wait("Changed")
        assert "INSERT" in screen()
        key("jkq")
        wait(lambda: file.read_text() == "# NewX\n\nChanged\n\nThree\n")
        wait("Synced")
        key("q")
        edit("Y")
        file.write_text("# Agent\n\nChanged\n\nThree\n")
        wait("Remote edit pending")
        key("jkq")
        wait("⚠ Conflict · test")
        assert "# NewXY" in screen() and "# Agent" in screen()
        key("Escape")
        wait(lambda: "Local draft" not in screen())
        key("Q")
        wait("STATUS-1")

    with client():
        wait("⚠ Conflict · test")
        assert file.read_text().startswith("# Agent")
        key("m")
        wait(lambda: file.read_text() == "# Resolved\n")
        wait("Synced")
        disconnect()
        edit("-offline")
        key("jkq")
        wait("BLOCK")
        assert file.read_text() == "# Resolved\n"
        key("Q")
        wait("STATUS-1")

    stop.unlink()
    with client():
        wait(lambda: file.read_text() == "# Resolved-offline\n")
        wait("Synced")
        # Freeze the entire host. Navigation, editing and saving a local draft
        # must remain responsive even with zero upstream progress.
        helper = int(pid.read_text())
        os.kill(helper, signal.SIGSTOP)
        try:
            edit("-pending")
            key("jkq")
            wait("Saving")
            key("v")
            wait("VISUAL")
            key("q", "q")
        finally:
            os.kill(helper, signal.SIGCONT)
        wait(lambda: file.read_text() == "# Resolved-offline-pending\n")
        wait("Synced")
        disconnect()
        edit("-against")
        key("jkq")
        wait("BLOCK")
        file.write_text("# Replacement\n")
        stop.unlink()
        wait("⚠ Conflict · test")
        key("s")
        wait("Saved copy")
        copies = list((base / "state").rglob("local-*"))
        assert len(copies) == 1 and "-against" in copies[0].read_text()
        assert file.read_text() == "# Replacement\n"
        key("q")
        (base / "hold").touch()
        key("C-e")
        wait(lambda: file.read_text() == "# Editor\n")
        (base / "hold").unlink()
        wait("Synced")
        file.unlink()
        wait("File removed")
        key("l")
        wait(lambda: file.is_file() and file.read_text() == "# Editor\n")
        wait("Synced")
        key("Space", "e")
        wait("other.md")
        key("M-l")
        wait("READ")
        disconnect()
        key("/", "editor", "Enter")
        wait(lambda: "/editor" in screen() and "n next" in screen())
        assert "1 / 1" in screen() and "Offline" in screen()
        key("n", "N", "Space", "l")
        wait(lambda: "/editor" not in screen())
        key("M-h")
        wait("FILES")
        key("/", "other", "Enter")
        wait("/other")
        wait("n next")
        assert "long.md" in screen() and "Offline" in screen()
        key("n", "N", "Space", "l")
        wait(lambda: "/other" not in screen())
        stop.unlink()
        wait("Synced")
        key("a", "fresh.md", "Enter")
        wait(lambda: (host / "fresh.md").exists())
        wait("fresh.md")
        key("r", "C-u", "renamed.md", "Enter")
        wait(lambda: (host / "renamed.md").exists())
        wait("renamed.md")
        key("d")
        wait("Delete renamed.md?")
        key("y")
        wait(lambda: not (host / "renamed.md").exists())
        assert (host / "long.md").is_file()
        key("q")
        wait("READ")
        key("Space", "f", "f")
        wait("other.md")
        key("other.md")
        wait("Next file")
        key("Enter")
        wait("# Next file")
        key("Space", "f", "l")
        wait("test:")
        time.sleep(0.2)
        key("FINDTHIS")
        wait("361 ")
        key("Enter")
        wait(lambda: "READ" in screen() and "FINDTHIS unique line" in screen())
        key("Q")
        wait("STATUS-0")

    file.write_text("# Blocks\n\nOther\n\nLast\n")
    with client():
        wait("✓ Synced")
        key("iggj")
        wait("BLOCK")
        key("d")
        wait(lambda: "Other" not in file.read_text())
        key("u")
        wait(lambda: "Other" in file.read_text())
        key("r")
        wait(lambda: "Other" not in file.read_text())
        key("p")
        wait(lambda: "Other" in file.read_text())
        key("q")
        wait("Synced")
        edit("-keep")
        file.write_text("# Conflict\n")
        wait("Remote edit pending")
        key("jkq")
        wait("⚠ Conflict · test")
        key("l")
        wait(lambda: file.read_text().startswith("# Blocks-keep"))
        wait("Synced")
        file.unlink()
        wait("File removed")
        key("r")
        wait("Open a file")
        key("Q")
        wait("STATUS-0")

    file.write_bytes(b"")
    with client():
        wait("Synced")
        file.unlink()
        wait("File removed")
        key("l")
        wait(file.is_file)
        assert not file.read_bytes()
        key("Q")
        wait("STATUS-0")
    # The first save reaches disk, but the client dies before seeing its
    # receipt. A newer saved draft must replay against the first save.
    file.write_text("# ACK\n")
    with client():
        wait("Synced")
        helper = int(pid.read_text())
        reader = int((base / "client").read_text())
        assert Path(f"/proc/{reader}/exe").resolve() == binary
        os.kill(helper, signal.SIGSTOP)
        try:
            edit("-first")
            key("jkq")
            wait("Saving")
            key("ggi")
            wait("NORMAL")
            key("A-second")
            wait("INSERT")
            key("jkq")
            wait(lambda: "BLOCK" in screen() and "ACK-first-second" in screen())
            os.kill(reader, signal.SIGSTOP)
        finally:
            os.kill(helper, signal.SIGCONT)
        try:
            wait(lambda: file.read_text() == "# ACK-first\n")
        finally:
            os.kill(reader, signal.SIGKILL)
        wait("STATUS-137")
    with client():
        wait(lambda: file.read_text() == "# ACK-first-second\n")
        wait("Synced")
        key("Q")
        wait("STATUS-0")
    assert not list((base / "state").rglob("draft-*"))
    print("PASS · live updates, disjoint writes, conflicts, draft recovery, stopped host, reconnect, editor, tree, search, undo/redo, lost ACK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        exercise(Path(sys.argv[1]).resolve(), Path(directory))
