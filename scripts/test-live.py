#!/usr/bin/env python3
"""Drive the compiled live dashboard and local fixtures through a real PTY."""
import argparse
import fcntl
import json
import os
import pty
import re
import select
import signal
import struct
import subprocess
import termios
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from solve_fixture import fixture

CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")


def exercise(bins, lang, action):
    finish = action == "finish"
    zh = lang == "zh"
    with TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        model, env = fixture(root, bins, "export_gate" if finish else "incumbent_hold")
        env["TERM"] = "xterm-256color"
        master, slave = pty.openpty()
        h, w = (12, 40) if zh else (24, 80)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, 0, 0))
        original = termios.tcgetattr(slave)
        child = subprocess.Popen(
            [bins / "rift", "solve", model, "--time-limit", "35", "--no-verify",
             "--language", lang, "--no-observer"],
            cwd=root, env=env, stdin=slave, stdout=slave, stderr=slave,
        )
        buf = bytearray()

        def read():
            if select.select([master], [], [], 0.08)[0]:
                buf.extend(os.read(master, 65536))
                return True
            return False

        def wait(condition, label):
            deadline = time.monotonic() + 15
            while not condition():
                done = time.monotonic() >= deadline or (not read() and child.poll() is not None)
                if done and not condition():
                    raise AssertionError(f"{label} · {CSI.sub(b'', buf).decode(errors='replace')[-1100:]}")

        def see(text, after=0):
            wait(lambda: text.encode() in CSI.sub(b"", buf[after:]), text)

        try:
            see("正在读取模型" if zh else "Reading the model")
            see("证明已关闭" if zh else "Proofs off")
            run, = (root / "runs").iterdir()
            if finish:
                wait(lambda: (run / "baseline/ready").exists(), "worker ready")
            else:
                see("已检查" if zh else "checked")
            if action != "term":
                prompt = "停止本次求解？" if zh else "Stop this solve?"
                os.write(master, b"q")
                see(prompt)
                see("已检查的解将保留" if zh else "Checked solutions will be kept")
                if action == "confirm":
                    offset = len(buf)
                    os.write(master, b"\x1b")
                    see("Q 取消" if zh else "Q Cancel", offset)
                    assert not (run / "result.json").exists()
                    offset = len(buf)
                    os.write(master, b"Q")
                    see(prompt, offset)
                    os.write(master, b"\r")
                elif finish:
                    (run / "baseline/continue").touch()
                    wait(lambda: (run / "result.json").is_file(), "primary result")
                    # Redraw a complete frame. A terminal delta may omit unchanged letters.
                    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", h + 1, w + 1, 0, 0))
                    child.send_signal(signal.SIGWINCH)
                    see("已保存" if zh else "Saved")
                    os.write(master, b"q")
                else:
                    os.write(master, b"\x03")
            else:
                child.terminate()
            wait(lambda: child.poll() is not None, "process exit")
            while read():
                pass
            assert child.returncode == (0 if finish else 130), child.returncode
            # A canonical read also clears Darwin's transient PENDIN flag.
            os.write(master, b"echo OK\r")
            assert select.select([slave], [], [], 1)[0]
            assert os.read(slave, 80) == b"echo OK\n"
            assert termios.tcgetattr(slave) == original
            assert b"\x1b[?1049l" in buf
            summary = buf.split(b"\x1b[?1049l")[-1].decode(errors="replace")
            assert f"rift runs show {run.name}" in summary, summary
            result = json.loads((run / "result.json").read_bytes())
            assert result["status"] == ("optimal" if finish else "cancelled")
            assert result["primal_bound"] == 4 and result["primal_trust"] == "miplib_verified"
            assert (run / result["solution_artifact"]).is_file()
            events = [json.loads(line) for line in (run / "events.jsonl").read_bytes().splitlines()]
            assert sum(e["type"] == "cancellation_requested" for e in events) == (0 if finish else 1)
            print(f"{lang} {w}x{h} {action} · {result['status']}, solution and terminal restored")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            os.close(slave)
            os.close(master)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    args = parser.parse_args()
    for language in ("en", "zh"):
        for case in ("confirm", "finish", "interrupt", "term"):
            exercise(args.bin_dir.resolve(), language, case)
