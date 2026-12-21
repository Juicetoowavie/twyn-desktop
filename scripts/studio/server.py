"""Local development dashboard. Run with python3 scripts/studio/server.py."""
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import mimetypes
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import threading
import time
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
UI = ROOT / "desktop/ui"
DATA = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "twyn-studio"
PORT = 47631
HOST = f"127.0.0.1:{PORT}"
STATES = ("Todo", "Doing", "Done")


def run(*args, cwd=ROOT, stdin=""):
    return subprocess.run(args, cwd=cwd, input=stdin, text=True, capture_output=True,
                          check=True, timeout=9).stdout.rstrip("\n")


def tasks(change=None):
    with closing(sqlite3.connect(DATA / "tasks.sqlite3")) as db, db:
        db.execute("""CREATE TABLE IF NOT EXISTS task(
            id INTEGER PRIMARY KEY, title TEXT, state TEXT, revision INTEGER, updated INTEGER)""")
        if change is not None:
            title, state = change["title"], change["state"]
            if not isinstance(title, str) or not 0 < len(title.strip()) <= 240 or state not in STATES:
                raise ValueError
            values = (title.strip(), state, time.time_ns() // 1_000_000)
            if "id" in change:
                result = db.execute("""UPDATE task SET title=?,state=?,updated=?,revision=revision+1
                    WHERE id=? AND revision=?""", (*values, change["id"], change["revision"]))
                if not result.rowcount:
                    raise FileExistsError
            else:
                db.execute("INSERT INTO task(title,state,updated,revision) VALUES(?,?,?,1)", values)
        db.row_factory = sqlite3.Row
        return list(map(dict, db.execute("SELECT * FROM task ORDER BY updated DESC,id DESC")))


def project(path):
    def git(*args):
        return run("git", "--no-optional-locks", *args, cwd=path)

    head = git("rev-parse", "HEAD")
    branch = git("branch", "--show-current") or "detached"
    changes = git("status", "--porcelain", "-uall").splitlines()
    commits = [line.split("\t", 2) for line in git("log", "-8", "--format=%h%x09%at%x09%s").splitlines()]
    return dict(head=head, branch=branch,
                changes=changes, commits=commits)


# GitHub is opt-in. Never associate a previous build with a different checkout.
remote = {}
lock = threading.Lock()


def fetch_remote(head):
    try:
        def api(path):
            return json.loads(run("gh", "api", "repos/realvitali/twyn-desktop/" + path))

        runs = api(f"actions/workflows/audit.yml/runs?head_sha={head}&per_page=1")["workflow_runs"]
        build = None
        if runs:
            latest = runs[0]
            jobs = api(f"actions/runs/{latest['id']}/jobs")["jobs"]
            build = dict(url=latest["html_url"], status=latest["conclusion"] or latest["status"],
                         jobs=[[j["name"], j["conclusion"] or j["status"]] for j in jobs])
        releases = api("releases?per_page=10")
        tag = next((r["tag_name"] for r in releases if not r["draft"]), None)
        remote.update(build=build, release=tag, checked=int(time.time()), error=False)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        remote["error"] = True
    finally:
        lock.release()


def github(head):
    if lock.acquire(False):
        if remote.get("head") != head:
            remote.clear()
            remote["head"] = head
        if time.monotonic() >= remote.get("next", 0):
            remote["next"] = time.monotonic() + 60
            threading.Thread(target=fetch_remote, args=(head,), daemon=True).start()
        else:
            lock.release()
    result = remote.copy()
    result.pop("next", None)
    return result if result.get("head") == head else {}


def snapshot(online):
    twyn = project(ROOT)
    projects = {"Twyn": twyn}
    other = ROOT.parent / "worldpapers"
    if (other / ".git").exists():
        try:
            projects["Worldpapers"] = project(other)
        except (OSError, subprocess.SubprocessError):
            projects["Worldpapers"] = None
    notes = (ROOT / "CHANGELOG.md").read_text(encoding="utf8").split("\n## ", 2)[1]
    version, text = notes.strip().split("\n", 1)
    files = [*UI.glob("*.js"), *UI.glob("*.css"), UI / "index.html", ROOT / "desktop/icons/icon.svg"]
    return dict(projects=projects, version=version, notes=text.strip(), tasks=tasks(),
                assets=max(f.stat().st_mtime_ns for f in files),
                github=github(twyn["head"]) if online else None)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, data, status=200, mime="application/json"):
        if not isinstance(data, bytes):
            data = json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.headers.get("Host") != HOST or (
                self.headers.get("Sec-Fetch-Site") == "cross-site" and self.path != "/"):
            return self.send({}, 403)
        path = urlsplit(self.path).path
        try:
            if path == "/state":
                return self.send(snapshot(self.headers.get("X-Studio-GitHub") == "on"))
            if path == "/film":
                exe = ROOT / "target/debug/examples/tour"
                if exe.stat().st_mtime < (ROOT / "src/tour.rs").stat().st_mtime:
                    return self.send({}, 409)
                return self.send(json.loads(run(exe, stdin=snapshot(False)["notes"])))
            if path in ("/", "/studio.css", "/studio.js"):
                file = HERE / (path[1:] or "index.html")
            elif path == "/icon.svg":
                file = ROOT / "desktop/icons/icon.svg"
            elif re.fullmatch(r"/ui/[\w./-]+\.(js|css|woff2|html)", path):
                file = (UI / path[4:]).resolve()
                if not file.is_relative_to(UI):
                    return self.send({}, 403)
            else:
                return self.send({}, 404)
            self.send(file.read_bytes(), mime=mimetypes.guess_type(file)[0] or "application/octet-stream")
        except (OSError, sqlite3.Error, ValueError, IndexError, subprocess.SubprocessError):
            self.send({}, 503)

    def do_POST(self):
        if (self.headers.get("Host") != HOST or self.headers.get("Origin") != "http://" + HOST
                or self.path != "/tasks" or self.headers.get("Content-Type") != "application/json"):
            return self.send({}, 403)
        try:
            length = int(self.headers.get("Content-Length", 0))
            if not 0 < length <= 4096:
                raise ValueError
            self.send(tasks(json.loads(self.rfile.read(length))))
        except FileExistsError:
            self.send({}, 409)
        except (ValueError, KeyError, TypeError, OverflowError, sqlite3.ProgrammingError):
            self.send({}, 400)
        except sqlite3.Error:
            self.send({}, 503)


if __name__ == "__main__":
    DATA.mkdir(mode=0o700, parents=True, exist_ok=True)
    print(f"Twyn Studio: http://{HOST}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
