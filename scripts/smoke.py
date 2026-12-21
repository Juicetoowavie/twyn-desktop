"""Exercise native binaries in an empty profile without installing a model."""
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

suffix = ".exe" if os.name == "nt" else ""
bin_dir = Path("target/debug").resolve()
with tempfile.TemporaryDirectory() as home:
    env = dict(os.environ, TWYN_HOME=home, TWYN_NO_INSTALL="1")

    def cli(*args):
        return subprocess.check_output(
            [bin_dir / ("twyn" + suffix), *args], env=env, timeout=20, text=True
        ).strip()

    version = cli("--version")
    print(version)
    assert version.startswith("twyn ")
    assert "lockdown" in cli("--help")
    assert "--model" in cli("ask", "--help")
    missing = subprocess.run(
        [bin_dir / ("twyn" + suffix), "ask", "--model"], env=env,
        timeout=20, text=True, capture_output=True
    )
    assert missing.returncode != 0 and "requires a model ID" in missing.stderr
    for mode in ("on", "off"):
        assert cli("lockdown", mode) == cli("lockdown", "status") == f"Lockdown: {mode}"

    desktop = bin_dir / ("twyn-desktop" + suffix)
    if os.environ.get("RUNNER_ARCH") != "ARM64" or os.environ.get("RUNNER_OS") != "Linux":
        with subprocess.Popen([desktop], env=env) as app:
            try:
                app.wait(timeout=10)
                raise RuntimeError(f"Desktop exited early: {app.returncode}")
            except subprocess.TimeoutExpired:
                app.terminate()
        db = sqlite3.connect(Path(home, "chats.sqlite3").as_uri() + "?mode=ro", uri=True)
        try:
            assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert not db.execute("SELECT id FROM chat").fetchall()
        finally:
            db.close()
