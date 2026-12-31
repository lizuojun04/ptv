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


def benchmark(binary, count, outline, code=False):
    with tempfile.TemporaryDirectory() as folder:
        doc = Path(folder) / "many.md"
        if code:
            body = "".join(f"pub fn add_{i}(x: usize) -> usize {{ x + {i} }}\n" for i in range(400))
            doc.write_text(f"# Example\n\n~~~rust\n{body}~~~\n")
        else:
            doc.write_text("".join(f"Paragraph{i:05}\n\n## Section{i:05}\n\n" for i in range(12500)))
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 129, 0, 0))
        env = dict(os.environ, PTV_HOME=folder + "/.ptv", XDG_CONFIG_HOME=folder, PTV_THEME="tide")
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
            if code:
                samples = {"outline": [], "full": []}
                for _ in range(count + 2):
                    samples["outline"].append(press(b" o", b"OUTLINE"))
                    samples["full"].append(press(b" o", b"READ"))
                for key in samples:
                    values = sorted(samples[key][2:])
                    print(f"{binary} rust=400 key={key} n={count} "
                          f"median={statistics.median(values):.3f}ms p95={values[int(count*.95)]:.3f}ms",
                          flush=True)
                return
            if outline:
                press(b" o", b"OUTLINE")
                press(b"\x1bh", b"READ")
            cursor = "".encode()
            for name, move, marker, reset, after in [
                ("i", b"i", b"BLOCK", b"q", b"READ"),
                ("j", b"j", cursor, b"gg", cursor),
                ("Down", b"\x1b[B", cursor, b"gg", cursor),
                ("k", b"k", cursor, b"\x1b[B", cursor),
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
            # Once the cursor reaches the margin its glyph stays put. The
            # terminal's end-of-frame sequence still arrives after each key.
            press(b"v", b"VISUAL")
            for name, move in [("extend", b"j"), ("reverse", b"k")]:
                samples = [press(move, b"") for _ in range(count + 20)]
                samples = sorted(samples[20:])
                print(f"{binary} outline={outline} visual={name} n={count} "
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
    parser.add_argument("--reflow", action="store_true", help="Measure a 400-line Rust fence on outline toggles")
    args = parser.parse_args()
    if args.reflow:
        benchmark(args.binary, args.n, False, code=True)
        raise SystemExit
    for outline in (False, True):
        benchmark(args.binary, args.n, outline)
