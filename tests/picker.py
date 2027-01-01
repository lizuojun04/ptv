"""Exercise embedded fzf in a real terminal, including paths that look like rg output."""
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time


def test(binary, width):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder) / "long-directory-for-the-picker" / "test-workspace" / "文档" / "project"
        root.mkdir(parents=True)
        full_path = f"~/{root.relative_to(folder)}/"
        url = "https://example.org/a?x=1&y=2#part"
        (root / "first.md").write_text(f"# Starter\n\n[web]({url})\n")
        opener = Path(folder) / "xdg-open"
        opener.write_text('#!/bin/sh\nprintf "%s" "$1" > "$CHECK_URL"\nexit 1\n')
        opener.chmod(0o700)
        (root / "one :42: item.md").write_text(
            "# FirstMatch\n\n" + "body\n\n" * 45 + "DestinationHere\n")
        env = dict(os.environ, HOME=folder, CHECK_URL=folder+"/opened", PATH=folder+":"+os.environ["PATH"],
                   SHELL="/bin/sh", FZF_DEFAULT_OPTS="--color=prompt:#07c5b4",
                   PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, PTV_THEME="tide")
        for var in ["NO_COLOR", "FZF_DEFAULT_OPTS_FILE", "TMUX", "TMUX_PANE"]:
            env.pop(var, None)
        sock = folder + "/mux"

        def tm(*args):
            return subprocess.check_output(["tmux", "-S", sock, "-f", "/dev/null", *args],
                                           text=True, env=env, cwd=root)

        def wait(*tokens):
            end = time.monotonic() + 6
            while time.monotonic() < end:
                rows = tm("capture-pane", "-p")
                if all(t in rows for t in tokens):
                    return rows.splitlines()
                time.sleep(.025)
            raise AssertionError((tokens, rows))

        def send(*keys):
            tm("send-keys", *keys)

        def panel(title, *tokens, query=""):
            prompt = f"❯ {query}".rstrip()
            rows = wait(title, "FIND", "", prompt, *tokens)
            assert "" in rows[20] and "project/" in rows[20], rows
            assert prompt in rows[21] and "project/" not in rows[21], rows
            assert title in rows[19], rows  # 30 reading rows, 12 for the picker
            assert "FIND" in rows[-1]
            return rows

        cmd = shlex.join([binary, "--blocks", "first.md"])
        tm("new-session", "-d", "-x", str(width), "-y", "32", cmd + "; echo STATUS-$?; sleep 10")
        try:
            wait("Starter")
            send("F")
            wait("LINK")
            send("a")
            wait("xdg-open")
            assert (Path(folder) / "opened").read_text() == url
            send("Space", "ff")
            rows = panel("Find files", "item.md")
            if width == 132:
                assert "…/" in rows[20] and "│" in rows[20], rows
            else:
                assert full_path in rows[20], rows
            assert "Starter" in rows[1]
            assert "7;197;180" in tm("capture-pane", "-pe")
            send("item")
            panel("Find files", "FirstMatch", query="item")
            tm("resize-window", "-x", "220", "-y", "32")
            panel("Find files", full_path, "FirstMatch", query="item")
            tm("resize-window", "-x", str(width), "-y", "32")
            wait("FirstMatch", "❯ item")
            send("M-k")
            wait("READ", "Find files", "FirstMatch")
            send("M-j")
            panel("Find files", "FirstMatch", query="item")
            send("Enter")
            wait("FirstMatch", "READ", "1 / 47")
            send("Space", "fa")
            panel("Jump to anchor", "#firstmatch")
            send("first")
            panel("Jump to anchor", query="first")
            send("M-k", "Space", "j")
            wait("READ", "Starter", "Jump to anchor")
            send("M-j")
            panel("Jump to anchor", query="first")
            send("Enter")
            wait("READ", "FirstMatch")
            send("Space", "fb")
            panel("Buffers", "first.md")
            send("first")
            panel("Buffers", "Starter", query="first")
            send("M-k", "i")
            wait("BLOCK", "Buffers", "Starter")
            send("M-j")
            panel("Buffers", "Starter", query="first")
            send("Enter")
            wait("Starter", "READ")
            send("Space", "fl")
            panel("Live grep")
            send("Destination")
            panel("Live grep", "DestinationHere", ":93:1:", query="Destination")
            send("M-k")
            wait("READ", "Live grep", ":93:1:")
            send("M-j")
            panel("Live grep", ":93:1:", query="Destination")
            send("Enter")
            wait("DestinationHere", "READ")
            send("Space", "h")
            wait("HOSTS")
            send("Tab", "H")
            wait("Hive")
            send("q", "M-j")
            wait("FILES", "Alt+k")
            send("Tab", "/", "first")
            wait("FILES", "/first")
            send("Escape")
            wait("FILES", "Alt+k")
            send("M-k")
            wait("HOSTS", "Alt+j")
            send("M-l")
            wait("READ")
            send("M-h")
            wait("HOSTS")
            send("M-j", "M-l", "Space", "o", "M-h")
            original = wait("Hosts", "Outline", "READ", "2 tabs")
            send("Space", "ff")
            rows = wait("Find files", "FIND", "❯")
            assert rows[:19] == original[:19], [(a,b) for a,b in zip(original[:19],rows[:19]) if a!=b]
            assert "Hosts" in rows[0] and "Outline" in rows[0]
            tm("resize-window", "-x", "172", "-y", "42")
            assert "Find files" in wait("Space ff", "Outline")[25]
            send("first")
            wait("Starter", "FIND")
            for key, mode in [
                ("M-l", "OUTLINE"), ("M-h", "FIND"), ("M-h", "FILES"),
                ("M-k", "HOSTS"), ("M-l", "READ"), ("M-j", "FIND"),
                ("M-k", "READ"), ("M-l", "OUTLINE"), ("M-h", "READ"), ("M-j", "FIND"),
            ]:
                send(key)
                rows = wait(mode, "Find files", "Starter")
                assert mode in rows[-1], rows
            send("Escape")
            wait("READ", "DestinationHere")
            send("C-w", "v")
            wait("●", "○")
            send("Space", "ff")
            split = wait("Find files", "FIND", "●", "○")
            assert "Find files" in split[24] and split[24].index("Find files") < 87, split
            send("M-l")
            other = wait("READ", "Find files", "●", "○")
            assert other[24].index("Find files") == split[24].index("Find files")
            send("M-h")
            wait("FIND", "Find files")
            tm("resize-window", "-x", "40", "-y", "8")
            wait("Enlarge")
            tm("resize-window", "-x", "132", "-y", "32")
            wait("Outline", "DestinationHere")
            send("Q")
            wait("STATUS-0")
        finally:
            tm("kill-server")
            subprocess.run([binary,"stop"], env=env, check=True)


if __name__ == "__main__":
    for width in (132, 76):
        test(str(Path(sys.argv[1]).resolve()), width)
    print("PASS · independent path and query rows, five-pane navigation, retained queries, 40% pane, resize, splits, colors, files, anchors, buffers, live grep and jump")
