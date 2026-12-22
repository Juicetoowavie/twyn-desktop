"""Export the in-app update film as an MP4 using installed developer tools."""
import argparse
import base64
import json
import mimetypes
from pathlib import Path
import shutil
import subprocess
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "desktop/ui"


def route_local(route):
    url = urlsplit(route.request.url)
    path = (UI / url.path.lstrip("/")).resolve()
    if url.hostname != "film.invalid" or not path.is_relative_to(UI):
        return route.abort()
    if url.path == "/":
        return route.fulfill(content_type="text/html; charset=utf-8", body="""
            <meta charset="utf-8">
            <link rel="stylesheet" href="style.css">
            <canvas id="screen"></canvas>
            <script src="shapes.js"></script><script src="spin.js"></script>
            <script src="glass.js"></script><script type="module" src="character.js"></script>
            <script src="film.js"></script>""")
    if not path.is_file():
        return route.abort()
    route.fulfill(path=path, content_type=mimetypes.guess_type(path)[0] or "application/octet-stream")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--notes", type=Path, help="Plain text or Markdown bullets; defaults to the latest changelog")
    parser.add_argument("--version", help="Display label for a preview")
    parser.add_argument("--fps", type=int, choices=(24, 30, 60), default=60)
    parser.add_argument("--browser", default="chromium")
    parser.add_argument("--sound", action="store_true", help="Mix in Twyn's ambient sound")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("Choose a new output file")
    notes = args.notes.read_text(encoding="utf8") if args.notes else ""
    if args.notes and not notes.strip():
        parser.error("No description supplied")
    scenes = json.loads(subprocess.run(
        ["cargo", "run", "--locked", "--offline", "--quiet", "--example", "tour"],
        cwd=ROOT, input=notes, text=True, capture_output=True, check=True).stdout)
    if not scenes:
        parser.error("No scenes in the supplied description")
    version = args.version or ("Preview" if args.notes else next(
        line.split()[1] for line in (ROOT / "CHANGELOG.md").read_text().splitlines() if line.startswith("## ")))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=shutil.which(args.browser),
            args=["--enable-unsafe-swiftshader", "--disable-background-networking"])
        page = browser.new_page(service_workers="block")
        page.route("**/*", route_local)
        page.goto("https://film.invalid/")
        info = page.evaluate("""async ([scenes,version])=>{
          await Promise.all([400,600,700].map(w=>document.fonts.load(`${w} 30px "Inter Tight"`)));
          window.movie=updateFilm(document.querySelector("canvas"),scenes,version,{scale:1.5});
          return [movie.duration,movie.glass];
        }""", [scenes,version])
        print(f"{len(scenes)} scenes, {info[0]/1000:.1f}s, glass: {info[1]}",flush=True)
        audio = ["-an"]
        if args.sound:
            length=info[0]/1000
            audio=["-stream_loop","-1","-i",str(UI/"sounds/ambience.mp3"),"-t",str(length),
                   "-af",f"volume=0.30,afade=t=in:d=2,afade=t=out:st={length-3}:d=3",
                   "-c:a","aac","-b:a","192k"]
        cmd = ["ffmpeg","-nostdin","-loglevel","error","-n","-f","image2pipe","-framerate",
               str(args.fps),"-vcodec","mjpeg","-i","pipe:0",*audio,"-c:v","libx264",
               "-crf","16","-pix_fmt","yuv420p","-movflags","+faststart",str(args.output)]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
            for n in range((info[0]*args.fps+999)//1000):
                frame = page.evaluate("""ms=>{
                  movie.draw(ms);
                  return document.querySelector("canvas").toDataURL("image/jpeg",.97).split(",")[1];
                }""", n*1000/args.fps)
                encoder.stdin.write(base64.b64decode(frame))
        if encoder.returncode:
            raise SystemExit("FFmpeg export failed")
        page.evaluate("movie.stop()")
        browser.close()


if __name__ == "__main__":
    main()
