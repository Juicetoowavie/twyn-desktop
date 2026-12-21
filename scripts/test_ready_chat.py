"""Linux: exercise real Tauri keyboard focus on a private X server with synthetic chat data."""
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time


def exercise():
    def x(*args):
        return subprocess.check_output(["/usr/bin/xdotool", *args], timeout=12, text=True).strip()

    processes = []
    def start(*args, stdout=subprocess.DEVNULL):
        p = subprocess.Popen(args, stdout=stdout, text=True)
        processes.append(p)
        return p

    try:
        start("openbox", "--sm-disable")
        app = start("target/debug/examples/ready_chat", stdout=subprocess.PIPE)
        def expect(message):
            if not select.select([app.stdout], [], [], 8)[0]:
                raise TimeoutError(f"Missing UI event: {message}")
            event = app.stdout.readline().strip()
            assert event == message, (event, message)
            print(event, flush=True)
        w = x("search", "--sync", "--onlyvisible", "--pid", str(app.pid)).splitlines()[0]
        time.sleep(2)
        def type_in_chat(text, y="727"):
            x("mousemove", "--window", w, "560", y, "click", "1", "type", "--delay", "70", text)
            time.sleep(.5)

        # The bottom padding is inside the visible composer but outside the textarea.
        type_in_chat("first", "752")
        expect("First draft")
        start("xmessage", "-title", "OtherFixture", "-geometry", "150x80+5+5", "Other")
        other = x("search", "--sync", "--onlyvisible", "--name", "OtherFixture")
        x("windowactivate", "--sync", other)
        assert x("getactivewindow") == other
        type_in_chat(" second")
        assert x("getactivewindow") == w
        expect("Refocused")
        x("key", "Return")
        expect("Streaming")
        x("type", "follow")
        x("key", "shift+Return")
        x("type", "up")
        expect("Completed")
        time.sleep(.3)
        x("type", "!")
        expect("Follow-up preserved")
        x("key", "ctrl+n")
        time.sleep(.4)
        x("type", "after greeting")
        expect("New draft")
        x("key", "Return")
        expect("Ready chat keyboard test passed")
    finally:
        for p in reversed(processes):
            p.terminate()
            p.wait(timeout=5)


if __name__ == "__main__":
    if sys.argv[1:] == ["--private-display"] and os.environ.get("TWYN_TEST_DISPLAY") == os.environ["HOME"]:
        exercise()
    else:
        subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "twyn-desktop",
                        "--example", "ready_chat"], check=True)
        with tempfile.TemporaryDirectory() as home:
            env = dict(PATH="/usr/bin:/bin", HOME=home, TWYN_HOME=home, TWYN_TEST_DISPLAY=home,
                       XDG_RUNTIME_DIR=home, XDG_DATA_DIRS="/usr/share", GDK_BACKEND="x11",
                       DBUS_SESSION_BUS_ADDRESS="unix:path=" + home + "/no-bus",
                       LIBGL_ALWAYS_SOFTWARE="1", WEBKIT_DISABLE_DMABUF_RENDERER="1",
                       NO_AT_BRIDGE="1", GTK_USE_PORTAL="0", GSETTINGS_BACKEND="memory")
            subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1400x900x24",
                            sys.executable, str(Path(__file__).resolve()), "--private-display"],
                           env=env, check=True)
