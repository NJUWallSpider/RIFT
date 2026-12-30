#!/usr/bin/env python3
"""Exercise actual terminal prompts in a fresh profile without approving downloads."""
import argparse
import fcntl
import os
import pty
import re
import select
import struct
import subprocess
import tempfile
import termios
import time
from pathlib import Path


CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")


def decline(binary, lang, plain):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        config = home / "config.toml"
        other = "zh" if lang == "en" else "en"
        config.write_text(f'[ui]\nlanguage = "{other}"\ntheme = "dark"\n')
        env = {
            "HOME": tmp,
            "LANG": "C",
            "PATH": os.environ["PATH"],
            "RIFT_CONFIG_FILE": str(config),
            "RIFT_DATA_DIR": str(home / "data"),
            "TERM": "dumb" if plain else "xterm-256color",
        }
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 28, 100, 0, 0))
        before = termios.tcgetattr(slave)
        process = subprocess.Popen(
            [binary, "start", "--language", lang],
            env=env, cwd=home, stdin=slave, stdout=slave, stderr=slave,
        )
        buf = bytearray()
        try:
            deadline = time.monotonic() + 20
            prompt = ("确认下载" if lang == "zh" else "Approve download").encode()
            while time.monotonic() < deadline and prompt not in CSI.sub(b"", buf):
                if select.select([master], [], [], 0.25)[0]:
                    buf.extend(os.read(master, 65536))
                elif process.poll() is not None:
                    break
            assert prompt in CSI.sub(b"", buf), buf.decode(errors="replace")[-1000:]
            os.write(master, b"n\r" if plain else b"n")
            assert process.wait(timeout=5) == 1
            while select.select([master], [], [], 0.05)[0]:
                buf.extend(os.read(master, 65536))
            assert termios.tcgetattr(slave) == before, "terminal settings not restored"
            if not plain:
                assert b"\x1b[?1049l" in buf, "alternate screen still active"
            text = buf.decode(errors="replace")
            assert ("已取消下载" if lang == "zh" else "download cancelled") in text, text[-300:]
            assert not (home / "data").exists()
            print(f"{lang} {'plain' if plain else 'fullscreen'} · declined, terminal restored")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
            os.close(master)
            os.close(slave)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rift", type=Path)
    cli = parser.parse_args()
    for language in ("en", "zh"):
        for simple in (True, False):
            decline(cli.rift.resolve(), language, simple)
