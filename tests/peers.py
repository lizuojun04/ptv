"""Exercise real daemons, SSH bridge framing and the TUI in three private homes."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time


def exercise(binary, root):
    ssh = root / "ssh"
    ssh.write_text("""#!/bin/sh
set -eu
while [ "$1" != -- ]; do shift; done
alias=$2
case "$alias" in
    alternate) alias=b ;;
    broken) exit 1 ;;
esac
export HOME="$LAB/$alias"
export PTV_HOME="$HOME/.ptv"
cd "$HOME"
echo PTV_READY
exec "$BINARY" --bridge
""")
    ssh.chmod(0o700)
    for key in "abc":
        (root / key / "docs" / "sub").mkdir(parents=True)
    docs = root / "b/docs"
    (docs / "read.txt").write_text("".join(f"Line {i}\n" for i in range(1, 501)))
    (docs / "test.md").write_text("# Peer test\n\n## Outline\n")
    sock = f"ptv-peers-{os.getpid()}"

    def env(key):
        return dict(HOME=str(root / key), PTV_HOME=str(root / key / ".ptv"),
                    PATH=str(root) + ":" + os.environ["PATH"],
                    LAB=str(root), BINARY=str(binary), XDG_CONFIG_HOME=str(root / key))

    def cli(key, *args, fail=False):
        task = subprocess.run([binary, *args], env={**os.environ, **env(key)}, text=True,
                              capture_output=True, timeout=15)
        assert (task.returncode != 0) == fail, (key, args, task.stdout, task.stderr)
        return task.stderr if fail else task.stdout

    def tm(*args):
        return subprocess.check_output(["tmux", "-L", sock, *args], text=True)

    def screen():
        return tm("capture-pane", "-p")

    def send(*keys):
        tm("send-keys", *keys)

    def wait(check):
        end = time.monotonic() + 12
        while time.monotonic() < end:
            if check() if callable(check) else check in screen():
                return
            time.sleep(0.05)
        raise AssertionError((check, screen() if not callable(check) else cli("a", "hive")))

    def start(key, *args):
        nonlocal sock
        sock = f"ptv-peers-{os.getpid()}-{time.monotonic_ns()}"
        cmd = shlex.join(["env", *(f"{k}={v}" for k, v in env(key).items()),
                          str(binary), "--blocks", *args])
        tm("-f", "/dev/null", "new-session", "-d", "-x", "130", "-y", "36",
           cmd + "; echo STATUS-$?; sleep 10")

    def quit_ui():
        send("Q")
        wait("STATUS-0")
        tm("kill-server")

    def db(key):
        return json.loads((root / key / ".ptv/host.json").read_text())

    try:
        assert os.uname().nodename in cli("a", "hosts")
        for key in "abc":
            cli(key, "name", f"Host-{key}")
        ids = {key: db(key)["id"] for key in "abc"}
        assert len(set(ids.values())) == 3
        cli("a", "connect", "b")
        cli("b", "connect", "c")

        def topology(key, name="Host-c", edges=2):
            hive = cli(key, "hive")
            return name in hive and hive.count(" ── ") == edges and hive.count("Online") == 2

        wait(lambda: all(topology(key) for key in "abc"))
        cli("c", "name", "Mountain")
        wait(lambda: all(topology(key, "Mountain") for key in "abc"))
        for key, peer in (("a", "Mountain"), ("c", "Host-b"), ("b", "Host-a")):
            assert "directly" in cli(key, "windows", peer, fail=True)
        cli("a", "connect", "alternate")
        assert cli("a", "hosts").count("Host-b") == 1
        cli("a", "disconnect", "alternate")
        cli("a", "connect", "c")
        wait(lambda: all(topology(key, "Mountain", 3) for key in "abc"))
        cli("a", "disconnect", "c")
        wait(lambda: all(topology(key, "Mountain") for key in "abc"))
        start("a", "b:docs/read.txt", "b:docs/test.md")
        wait("Line 1")
        send("Space", "ff", "test.md")
        wait("Find files")
        wait("Peer test")
        assert "Line 1" in screen()
        rows = screen().splitlines()
        header = next(i for i, row in enumerate(rows) if "Find files" in row)
        assert "Host-b:" in rows[header + 1] and "❯ test.md" in rows[header + 2], rows
        send("Escape")
        wait("READ")
        send("Space", "fl", "Peer")
        wait("Live grep")
        wait("test.md:1:3:")
        send("Escape")
        wait("READ")
        send("100j", "C-w", "v", "Space", "j", "Space", "h")
        wait("HOSTS")
        wait("2 tabs")
        assert not any(row.startswith("▎") for row in screen().splitlines() if "2 tabs" in row)
        wait("Line 101")
        wait("Peer test")
        send("H")
        wait("Hive")
        send("q", "r", "C-u", "Research", "Enter")
        wait(lambda: any("Research" in r and "2 tabs" in r for r in screen().splitlines()))
        send("n", "Enter")
        wait("0 tabs")
        wait("Open a file")
        assert len(db("b")["windows"]) == 2
        assert not db("a")["windows"]
        send("M-k", "k", "Enter")
        wait("Line 101")
        wait("Peer test")
        send("Space", "h", "k", "r", "C-u", "Lab", "Enter")
        wait("Lab")
        wait(lambda: "Lab" in cli("c", "hive"))
        wait(lambda: "Lab:0" in cli("b", "windows"))
        quit_ui()
        cli("a", "stop")
        cli("b", "stop")
        start("b", "attach", "0")
        wait("Line 101")
        wait("Peer test")
        wait("Research")
        assert db("b")["id"] == ids["b"]
        quit_ui()
        start("a")
        wait("Line 101")
        wait("Research")
        wait("Lab")
        (docs / "test.md").write_text("# External save\n")
        wait("External save")
        cli("a", "disconnect", "b")
        wait("Offline")
        send("C-w", "l", "40j")
        wait("Line 141")
        quit_ui()
        assert list((root / "a/.ptv/pending").rglob("*.json"))
        cli("a", "connect", "b")
        wait(lambda: not list((root / "a/.ptv/pending").rglob("*.json")))
        start("a", "attach", "Lab:0")
        wait("Line 141")
        send("Space", "h", "j", "d", "y")
        wait(lambda: len(db("b")["windows"]) == 1 and "0 tabs" not in screen())
        assert (docs / "test.md").is_file()
        send("g", "j", "n", "Enter")
        wait("Open a file")
        wait("Local")
        wait("0 tabs")
        quit_ui()
        assert len(db("a")["windows"]) == 1
        start("a", "attach", "Lab:0")
        wait("Line 141")
        other = sock
        try:
            start("b", "attach", "0")
            wait("Line 141")
            send("12j")
            wait("Line 153")
            quit_ui()
        finally:
            sock = other
        send("30j")
        wait("Line 171")
        wait("Concurrent changes")
        quit_ui()
        windows = db("b")["windows"]
        assert set(windows) == {"0", "1"}
        assert windows["0"]["view"]["panes"]["1"]["positions"]["0"][0] == 152
        assert windows["1"]["view"]["panes"]["1"]["positions"]["0"][0] == 170
        cli("a", "name", "")
        assert os.uname().nodename in cli("a", "hosts")
        cli("a", "disconnect", "b")
        wait(lambda: cli("a", "hosts").count("Offline") == 2)
        cli("a", "connect", "broken", fail=True)
        assert cli("a", "hosts").count("Offline") == 2
        cli("a", "name", "Desk")
        config = root / "a/.ssh/config"
        config.parent.mkdir()
        config.write_text("Host broken * !ignored\n")
        start("a", "attach", "0")
        wait("Open a file")
        send("Space", "h", "a")
        wait("Manage hosts")
        wait("2 entries")
        send("j")
        wait("from ~/.ssh/config")
        send("Enter")
        wait("Failed · broken")
        config.write_text("Host b broken\n")
        send("R")
        wait("3 entries")
        send("/", "no-match")
        wait("No matching hosts")
        send("C-u", "b", "Enter")
        wait("Connected · b → Lab")
        wait("Research")
        send("a")
        wait("3 entries")
        wait("● Online")
        assert "Saved connections" not in screen()
        send("/", "LaB", "Down")
        wait("1 entry")
        send("r", "C-u", "Office", "Enter")
        wait(lambda: "Office" in cli("a", "hosts"))
        wait("Office")
        wait("3 entries")
        send("/", "C-u", "office", "Down")
        wait("1 entry")
        send("x")
        wait("Disconnect b?")
        send("y")
        wait(lambda: cli("a", "hosts").count("Offline") == 2)
        wait("3 entries")
        send("Escape")
        wait("HOSTS")
        send("g", "j", "j", "j", "Enter")
        wait("→ Mountain")
        send("Enter")
        wait("SSH alias points to a different host")
        assert cli("a", "hosts").count("Offline") == 2
        send("Escape")
        wait("HOSTS")
        quit_ui()
        print("PASS · Manage hosts, alias reload, filtering, failed connection, connect, rename and disconnect")
        print("PASS · 3 independent hosts, cyclic discovery, aliases, SSH permissions, rename, window tree, splits, offline replay, concurrent views, detach and restart")
    finally:
        subprocess.run(["tmux", "-L", sock, "kill-server"], stderr=subprocess.DEVNULL)
        for key in "abc":
            if (root / key / ".ptv/host.sock").exists():
                cli(key, "stop")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(sys.argv[1]).resolve(), Path(folder))
