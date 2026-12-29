"""Measure wall time until the newly selected row is emitted on a pseudo-tty."""
import argparse
import fcntl
import os
import pty
import select
import statistics
import struct
import subprocess
import tempfile
import termios
import time
from pathlib import Path


def benchmark(binary, count, outline):
    with tempfile.TemporaryDirectory() as folder:
        doc = Path(folder) / "many.md"
        doc.write_text("".join(f"Paragraph{i:05}\n\n## Section{i:05}\n\n" for i in range(12500)))
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 129, 0, 0))
        env = dict(os.environ, XDG_CONFIG_HOME=folder, PTV_THEME="tide")
        proc = subprocess.Popen([binary, "--blocks", doc], env=env,
                                stdin=slave, stdout=slave, stderr=slave)

        def press(keys, marker):
            data = bytearray()
            start = time.perf_counter_ns()
            if keys:
                os.write(master, keys)
            while marker not in data or not data.endswith(b"\x1b[?25l"):
                if not select.select([master], [], [], 2)[0]:
                    raise RuntimeError((keys, marker, data[-500:]))
                data += os.read(master, 65536)
            return (time.perf_counter_ns() - start) / 1e6

        try:
            press(b"", b"READ")
            if outline:
                press(b" o", b"OUTLINE")
                press(b"\x1bh", b"READ")
            for name, move, marker, reset, after in [
                ("i", b"i", b"BLOCK", b"q", b"READ"),
                ("j", b"j", b"Section00000", b"gg", b"Paragraph00000"),
                ("Down", b"\x1b[B", b"Section00000", b"gg", b"Paragraph00000"),
                ("k", b"k", b"Paragraph00000", b"\x1b[B", b"Section00000"),
            ]:
                if name == "j":
                    press(b"i", b"BLOCK")
                if name == "k":
                    press(reset, after)
                samples = []
                for i in range(count+2):
                    samples.append(press(move, marker))
                    press(reset, after)
                samples = sorted(samples[2:])
                print(f"{binary} outline={outline} key={name} n={count} "
                      f"median={statistics.median(samples):.3f}ms p95={samples[int(count*.95)]:.3f}ms",
                      flush=True)
        finally:
            os.write(master, b"Q")
            proc.wait(timeout=5)
            os.close(master)
            os.close(slave)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("-n", type=int, default=25)
    args = parser.parse_args()
    for outline in (False, True):
        benchmark(args.binary, args.n, outline)
