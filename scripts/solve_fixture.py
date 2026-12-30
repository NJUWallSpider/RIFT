"""Isolate compiled test fixtures from a developer's setup or login."""
import os

MODEL = "NAME Test\nROWS\n N objective\n G row\nCOLUMNS\n x objective 1 row 1\nRHS\n r row 4\nENDATA\n"


def fixture(root, bins, worker, agent="await_stop"):
    model = root / "input with spaces.mps"
    model.write_text(MODEL)
    (root / "rift-worker-highs").symlink_to(bins / "rift-test-worker")
    env = {
        "HOME": str(root), "PATH": os.environ["PATH"], "LC_ALL": "C",
        "RIFT_DATA_DIR": str(root), "RIFT_CONFIG_FILE": str(root / "config.toml"),
        "RIFT_WORKER_DIR": str(root), "RIFT_TEST_FIXTURES": "1",
        "RIFT_CODEX_PATH": str(bins / "rift-test-codex"),
        "RIFT_TEST_CODEX_SCENARIO": agent, "RIFT_TEST_SCENARIO": worker,
        "RIFT_MATHLIB_POSTFETCH": "0",
    }
    if "RIFT_SOLCHECKER_PATH" in os.environ:
        env["RIFT_SOLCHECKER_PATH"] = os.environ["RIFT_SOLCHECKER_PATH"]
    return model, env
