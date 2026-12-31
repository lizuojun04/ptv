"""Time one key through ptv to the end of the frame on a real pseudo-terminal."""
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


def benchmark(binary, count, repeats, mixed):
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder) / "files"
        root.mkdir()
        for i in range(count):
            suffix = "preview" if i % 10 == 0 else "data"
            (root / f"frame_{i:06}_{suffix}.rs").touch()
        if mixed:
            (root / "Résumé-测试.md").touch()
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 129, 0, 0))
        env = dict(os.environ, HOME=folder, PTV_HOME=folder + "/.ptv",
                   XDG_CONFIG_HOME=folder, PTV_THEME="tide")
        proc = subprocess.Popen([binary, "--blocks", root], env=env,
                                stdin=slave, stdout=slave, stderr=slave)

        def press(key, marker=b""):
            start = time.perf_counter_ns()
            if key:
                os.write(master, key)
            buf = bytearray()
            while marker not in buf or not buf.endswith(b"\x1b[?25l"):
                if not select.select([master], [], [], 10)[0]:
                    raise RuntimeError((key, marker, buf[-350:]))
                buf.extend(os.read(master, 65536))
            return (time.perf_counter_ns() - start) / 1e6

        try:
            press(b"", b"FILES")
            press(b"/", b"accept")
            first = press(b"v")
            print(f"{count} files, mixed={mixed}, initial v={first:.3f}ms")
            samples = {}
            for _ in range(repeats + 2):
                for name, key in [("append i", b"i"), ("append e", b"e"), ("append w", b"w"),
                                  ("no match", b"x"), ("backspace", b"\x7f")]:
                    samples.setdefault(name, []).append(press(key))
                press(b"\r", b"next")
                for name, key in [("n", b"n"), ("N", b"N")]:
                    samples.setdefault(name, []).append(press(key))
                press(b"/")
                samples.setdefault("dense a", []).append(press(b"a"))
                press(b"\x15")
                samples.setdefault("warm v", []).append(press(b"v"))
            for name, values in samples.items():
                times = sorted(values[2:])
                print(f"{name:12} n={repeats} median={statistics.median(times):.3f}ms "
                      f"p95={times[(repeats * 95 - 1) // 100]:.3f}ms")
        finally:
            os.write(master, b"\x1b")
            time.sleep(0.08)
            os.write(master, b"Q")
            proc.wait(timeout=5)
            os.close(master)
            os.close(slave)
            subprocess.run([binary, "stop"], env=env, check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--files", type=int, default=100000)
    parser.add_argument("-n", type=int, default=40)
    parser.add_argument("--mixed", action="store_true")
    options = parser.parse_args()
    if options.n < 1 or options.files < 1:
        parser.error("repeats and files must be positive")
    benchmark(options.binary, options.files, options.n, options.mixed)
