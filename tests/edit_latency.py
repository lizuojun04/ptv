"""Input-to-PTY benchmarks using the real embedded Neovim and a selected paragraph."""
import argparse
import fcntl
import os
import pty
import re
import select
import statistics
import struct
import subprocess
import tempfile
import termios
import time
from pathlib import Path


def measure(binary, legacy, count, delay):
    timings = {}
    with tempfile.TemporaryDirectory() as folder:
        doc = Path(folder) / "edit.md"
        doc.write_text("First line\nSecond line\nThird line\n\n" +
                       "".join(f"## Heading{i}\n\nParagraph{i}\n\n" for i in range(2000)))
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 129, 0, 0))
        env = dict(os.environ, PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, PTV_THEME="tide")
        proc = subprocess.Popen([binary, "--blocks", doc], env=env,
                                stdin=slave, stdout=slave, stderr=slave)

        def press(keys, marker, label=None):
            data = bytearray()
            start = time.perf_counter_ns()
            if keys:
                os.write(master, keys)
            while marker not in data or not re.search(rb"\x1b\[(?:\?25l|\d+;\d+H)\Z", data):
                if not select.select([master], [], [], 2)[0]:
                    raise RuntimeError((keys, marker, data[-700:]))
                data += os.read(master, 65536)
            ms = (time.perf_counter_ns() - start) / 1e6
            if label:
                timings.setdefault(label, []).append(ms)
            if os.getenv("PTV_TRACE"):
                print(keys, ms, data[-260:])
            return ms

        try:
            press(b"", b"READ")
            press(b"i", b"BLOCK")
            if not legacy:
                press(b"gg", "".encode())
            for i in range(count + 1):
                time.sleep(delay)
                opened = press(b"i", b"INSERT" if legacy else b"NORMAL", "open" if i else "first open")
                if legacy:
                    opened += press(b"\x1b", b"NORMAL")
                if i:
                    timings.setdefault("to normal", []).append(opened)
                inserted = press(b"i", b"INSERT", "insert")
                if i:
                    timings.setdefault("normal+i", []).append(opened + inserted)
                press(b"\x1b", b"NORMAL")
                press(b"j", b"mS" if legacy else b"\x1b[3;3H", "normal j")
                press(b"k", b"mF" if legacy else b"\x1b[2;3H", "normal k")
                press(b"i", b"INSERT")
                press(b"X", b"X", "type X")
                press(b"j", b"\x1b[2;4H" if legacy else b"\x1b[2;5H", "type j")
                press(b"\x7f\x7f", b"mF" if legacy else b"\x1b[2;3H")
                press(b"jk", b"NORMAL", "jk")
                press(b"\x1b", b"BLOCK", "leave")
            assert doc.read_text().startswith("First line\nSecond line")
        finally:
            proc.terminate()
            proc.wait(timeout=3)
            os.close(master)
            os.close(slave)
    for name, samples in timings.items():
        times = sorted(samples)
        print(f"{name:12} n={len(times):2d}  median={statistics.median(times):.4f}ms"
              f"  p95={times[int(len(times)*.95)]:.4f}ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--legacy", action="store_true")
    parser.add_argument("-n", type=int, default=25)
    parser.add_argument("--delay", type=float, default=0.06)
    args = parser.parse_args()
    measure(args.binary, args.legacy, args.n, args.delay)
