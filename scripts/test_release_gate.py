"""Offline regression tests. Run from the repository root with Python 3.11+ and PyYAML."""
from contextlib import chdir, closing
import http.client
import json
import os
import sqlite3
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import yaml

import check_packages as gate
import smoke


class ReleaseGate(unittest.TestCase):
    def test_offline_desktop_must_open_one_blank_chat(self):
        with closing(sqlite3.connect(":memory:")) as db:
            db.executescript("""
                CREATE TABLE chat(title, draft, hud);
                CREATE TABLE turn(q,a);
                CREATE TABLE tool_activity(id);
            """)
            with self.assertRaises(AssertionError):
                smoke.check_fresh(db)
            db.execute("INSERT INTO chat VALUES ('New chat', '', 0)")
            smoke.check_fresh(db)
            db.execute("INSERT INTO tool_activity VALUES (1)")
            with self.assertRaises(AssertionError):
                smoke.check_fresh(db)

    def test_workflows(self):
        def workflow(name):
            text = Path(f".github/workflows/{name}.yml").read_text("utf-8")
            return yaml.load(text, Loader=yaml.BaseLoader)
        release = workflow("release")
        self.assertEqual(list(release["on"]), ["workflow_dispatch"])
        jobs = release["jobs"]
        self.assertEqual(jobs["platforms"]["uses"], "./.github/workflows/audit.yml")
        self.assertEqual(jobs["platforms"]["needs"], "check")
        self.assertEqual(set(jobs["draft"]["needs"]), {"check", "platforms"})
        self.assertNotIn("if", jobs["draft"])
        self.assertIn("--draft", str(jobs["draft"]))
        audit = workflow("audit")
        self.assertIn("workflow_call", audit["on"])
        self.assertNotIn("secrets.", str(audit))
        native = audit["jobs"]["native"]
        rows = native["strategy"]["matrix"]["include"]
        self.assertEqual({r["platform"] for r in rows}, set(gate.PLATFORMS))
        self.assertNotIn("continue-on-error", str(native))
        self.assertIn("check_packages.py stage", str(native))
        upload, = [s for s in native["steps"] if "upload-artifact" in s.get("uses", "")]
        self.assertEqual(upload["if"], "github.event_name == 'workflow_dispatch' && startsWith(github.ref, 'refs/tags/v')")

    def setUp(self):
        self.notes = Path("CHANGELOG.md").read_bytes()
        self.enterContext(patch.dict(os.environ, {
            "GITHUB_REF": "refs/tags/v" + gate.VERSION, "GITHUB_SHA": "a" * 40,
            "GITHUB_RUN_ATTEMPT": "1", "GITHUB_OUTPUT": "outputs",
            "GITHUB_REPOSITORY": "fixture/test",
        }))

    def fixtures(self):
        self.enterContext(chdir(self.enterContext(tempfile.TemporaryDirectory())))
        Path("CHANGELOG.md").write_bytes(self.notes)
        for platform in gate.PLATFORMS:
            folder = Path("inputs") / f"checked-{'a' * 40}-1-{platform}"
            folder.mkdir(parents=True)
            for name in gate.names(platform):
                (folder / name).write_bytes(name.encode())
            (folder / "evidence.json").write_text(json.dumps({
                "platform": platform, "revision": "a" * 40, "version": gate.VERSION,
                "sha256": {n: gate.digest(folder / n) for n in gate.names(platform)}
            }))
        return folder

    def test_exact_set_and_aliases(self):
        self.fixtures()
        gate.collect()
        self.assertEqual(len(list(Path("dist").iterdir())), 9)
        for f in Path("dist").glob("Twyn_*"):
            Path(str(f) + ".sig").write_text("fixture")
        gate.manifest()
        manifest = json.loads(Path("dist/latest.json").read_text())
        self.assertEqual(set(manifest["platforms"]), set(gate.UPDATES))
        self.assertEqual(len(list(Path("dist").glob("Twyn-*"))), 8)
        for item in manifest["platforms"].values():
            self.assertTrue((Path("dist") / item["url"].split("/")[-1]).is_file())

    def test_wrong_revision(self):
        file = self.fixtures() / "evidence.json"
        file.write_text(file.read_text().replace("a" * 40, "b" * 40))
        with self.assertRaises(ValueError):
            gate.collect()

    def test_missing_platform(self):
        (self.fixtures() / "evidence.json").unlink()
        with self.assertRaises(FileNotFoundError):
            gate.collect()

    def test_changed_bytes(self):
        next(self.fixtures().glob("*.dmg")).write_bytes(b"changed")
        with self.assertRaises(ValueError):
            gate.collect()

    def test_branch_rejected(self):
        self.fixtures()
        os.environ["GITHUB_REF"] = "refs/heads/v" + gate.VERSION
        with self.assertRaises(ValueError):
            gate.tag()

    def test_stream_fixture(self):
        env = {}

        def client(_, flag, model, prompt):
            with closing(http.client.HTTPConnection(env["OLLAMA_HOST"], timeout=3)) as conn:
                conn.request("GET", "/v1/models")
                found = json.load(conn.getresponse())["data"][0]["id"]
                self.assertEqual(model, "ollama:" + found)
                conn.request("POST", "/v1/chat/completions", json.dumps({
                    "model": found, "stream": True,
                    "messages": [{"role": "user", "content": prompt}],
                }))
                lines = conn.getresponse().read().decode().splitlines()
                self.assertIn("data: [DONE]", lines)
                return "twyn  " + "".join(json.loads(s[6:])["choices"][0]["delta"]["content"]
                                          for s in lines if s.startswith("data: {"))

        smoke.synthetic_reply(client, env)
        with self.assertRaises(AssertionError):
            smoke.synthetic_reply(lambda *args: "twyn  canned", env)


if __name__ == "__main__":
    unittest.main()
