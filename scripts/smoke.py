"""Exercise native binaries in an empty profile without installing a model."""
import os
from contextlib import closing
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

    def launch():
        desktop = bin_dir / ("twyn-desktop" + suffix)
        with subprocess.Popen([desktop], env=env) as app:
            try:
                app.wait(timeout=10)
                raise RuntimeError(f"Desktop exited early: {app.returncode}")
            except subprocess.TimeoutExpired:
                app.terminate()
    if os.environ.get("RUNNER_ARCH") != "ARM64" or os.environ.get("RUNNER_OS") != "Linux":
        launch()
        with closing(sqlite3.connect(Path(home, "chats.sqlite3").as_uri() + "?mode=ro", uri=True)) as db:
            assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert not db.execute("SELECT id FROM chat").fetchall()
        # Older profiles predate the HUD column. Keep the test offline during migration.
        profile = Path(home, "upgrade")
        profile.mkdir()
        env["TWYN_HOME"] = str(profile)
        assert cli("lockdown", "on") == "Lockdown: on"
        saved = profile / "chats.sqlite3"
        with closing(sqlite3.connect(saved)) as db:
            db.executescript("""
                CREATE TABLE chat(id INTEGER PRIMARY KEY, title TEXT, draft TEXT, model TEXT);
                CREATE TABLE turn(chat INTEGER, q TEXT, a TEXT);
                INSERT INTO chat VALUES(42,'Sample','Unsent','');
                INSERT INTO turn VALUES(42,'Hi','Hello');
            """)
        for _ in range(2):
            launch()
            with closing(sqlite3.connect(saved)) as db:
                assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
                assert db.execute("SELECT title,draft,hud FROM chat WHERE id=42").fetchone() == ("Sample","Unsent",0)
                assert db.execute("SELECT q,a FROM turn WHERE chat=42").fetchall() == [("Hi","Hello")]
            assert cli("lockdown", "status") == "Lockdown: on"
        print("Desktop first run, profile migration, restart and Lockdown passed")
