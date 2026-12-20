#!/usr/bin/env python3
"""Maintain models.json, Twyn's catalog of models, from verified Hugging Face facts.

Nothing is typed by hand that can be looked up: size, checksum, exact commit, parameter
count, context length and license all come from Hugging Face, and every file must pass the
safety checks below before it is written to the catalog.

  scripts/catalog.py find QUERY            search trusted publishers for GGUF repos
  scripts/catalog.py files REPO            list a repo's GGUF files and sizes
  scripts/catalog.py add REPO FILE --id ID --label LABEL --tier TIER [--active B] [...]
  scripts/catalog.py verify                re-check every catalog entry
  scripts/catalog.py fetch ID              download a catalog model into Twyn's models folder
  scripts/catalog.py score ID SCORE        record Twyn's measured tool score (0..1)

Safety checks (all must pass):
  - the publisher is one of TRUSTED (model makers and established quantizers)
  - GGUF only: a data format, unlike pickle (.bin/.pt) which can run code when loaded
  - Hugging Face's malware scan reports no issue with the repo's files
  - the chat template inside the file contains nothing that reaches outside the template
  - the download is pinned to an exact commit and SHA-256, so it can't be swapped later
"""
import argparse, json, sys, urllib.parse, urllib.request
from datetime import date
from pathlib import Path

CATALOG = Path(__file__).resolve().parent.parent / "models.json"
API = "https://huggingface.co/api"
TRUSTED = {
    # model makers
    "Qwen", "google", "openai", "microsoft", "mistralai", "ibm-granite", "LiquidAI", "nvidia",
    "meta-llama", "deepseek-ai", "zai-org",
    # quantizers with long public track records
    "ggml-org", "unsloth", "bartowski", "lmstudio-community",
}
# The original weights must come from the model's maker, not a community remix.
MAKERS = {"Qwen", "google", "openai", "microsoft", "mistralai", "ibm-granite", "LiquidAI",
          "nvidia", "meta-llama", "deepseek-ai", "zai-org"}
TIERS = ["tiny", "small", "mid", "high", "ultimate"]
# What a model can be listed as especially good at; must match `Use::LISTED` in src/models.rs.
# Each comes from the maker's model card (the entry's "card"), by these rules:
#   coding     the card names coding as a core strength, or reports LiveCodeBench v6 or
#              SWE-bench Verified at 50 or more
#   math       the card names math as a primary use, or reports AIME, HMMT or MATH-Vision
#              at 70 or more
#   writing    the card names creative writing or creative text as a strength or intended use
#   languages  the card claims 100 or more languages
# "chat" fits every model and "documents" follows the context length, so neither is listed.
USES = ["coding", "math", "writing", "languages"]
# Things a chat template has no business containing: Python internals, imports, network.
TEMPLATE_RED_FLAGS = [
    "__class__", "__globals__", "__builtins__", "__subclasses__", "__import__", "__init__",
    "import os", "os.system", "subprocess", "popen", "eval(", "exec(", "http://", "https://",
    "curl ", "wget ",
]


def get(path, **params):
    url = f"{API}/{path}"
    if params:
        url += "?" + urllib.parse.urlencode(params, doseq=True)
    req = urllib.request.Request(url, headers={"User-Agent": "twyn-catalog"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def info(repo):
    return get(f"models/{repo}", **{
        "securityStatus": "true",
        "expand[]": ["gguf", "sha", "cardData", "downloads", "lastModified", "gated"],
    })


def tree(repo, sha):
    out = []
    for f in get(f"models/{repo}/tree/{sha}", recursive="true"):
        if f.get("type") == "file":
            out.append(f)
    return out


def cmd_find(a):
    for author in sorted(TRUSTED):
        try:
            hits = get("models", author=author, search=a.query, filter="gguf", sort="downloads", limit=5)
        except Exception:
            continue
        for h in hits:
            print(f"{h['id']:<60} downloads {h.get('downloads', 0):>9}")


def cmd_files(a):
    d = info(a.repo)
    for f in tree(a.repo, d["sha"]):
        if f["path"].endswith(".gguf"):
            print(f"{f['path']:<70} {f['size'] / 1e9:7.2f} GB")


def maker_card(repo, d):
    """The maker's own model card: the official base model a GGUF was made from, else the repo."""
    base = (d.get("cardData") or {}).get("base_model") or []
    base = [base] if isinstance(base, str) else base
    official = [b for b in base if b.split("/")[0] in MAKERS]
    return f"https://huggingface.co/{(official or [repo])[0]}"


def safety(repo, d, files):
    """Return a list of problems; empty means safe to add."""
    problems = []
    if repo.split("/")[0] not in TRUSTED:
        problems.append(f"publisher {repo.split('/')[0]} is not on the trusted list")
    base = (d.get("cardData") or {}).get("base_model") or []
    base = [base] if isinstance(base, str) else base
    if repo.split("/")[0] not in MAKERS:
        if not base:
            problems.append("no base model listed, so its origin can't be checked")
        for b in base:
            if b.split("/")[0] not in MAKERS:
                problems.append(f"built from {b}, not an official release")
    if d.get("gated"):
        problems.append("repo is gated (needs an account to download)")
    issues = (d.get("securityRepoStatus") or {}).get("filesWithIssues") or []
    if issues:
        problems.append(f"Hugging Face scan flagged: {issues}")
    for f in files:
        if not f["path"].endswith(".gguf"):
            problems.append(f"{f['path']} is not GGUF")
    template = ((d.get("gguf") or {}).get("chat_template") or "").lower()
    for flag in TEMPLATE_RED_FLAGS:
        if flag in template:
            problems.append(f"chat template contains {flag!r}")
    return problems


def cmd_add(a):
    d = info(a.repo)
    files_all = {f["path"]: f for f in tree(a.repo, d["sha"])}
    # A big model may be split: name-00001-of-00003.gguf and its siblings.
    if "-00001-of-" in a.file:
        stem, total = a.file.split("-00001-of-")
        n = int(total.split(".")[0])
        names = [f"{stem}-{i:05d}-of-{n:05d}.gguf" for i in range(1, n + 1)]
    else:
        names = [a.file]
    missing = [n for n in names if n not in files_all]
    if missing:
        sys.exit(f"not in {a.repo}: {missing}")
    files = [files_all[n] for n in names]
    problems = safety(a.repo, d, files)
    if problems:
        sys.exit("REFUSED:\n  " + "\n  ".join(problems))
    g = d.get("gguf") or {}
    parts = [{
        "url": f"https://huggingface.co/{a.repo}/resolve/{d['sha']}/{f['path']}",
        "sha256": f["lfs"]["oid"],
        "bytes": f["size"],
    } for f in files]
    entry = {
        "id": a.id,
        "label": a.label,
        "tier": a.tier,
        "url": parts[0]["url"],
        "sha256": parts[0]["sha256"],
        "bytes": sum(p["bytes"] for p in parts),
        "params": round((g.get("total") or 0) / 1e9, 2),
        "active": a.active,
        "context": g.get("context_length"),
        "arch": g.get("architecture"),
        "license": (d.get("cardData") or {}).get("license"),
        "repo": a.repo,
        "card": maker_card(a.repo, d),
        "verified": str(date.today()),
    }
    if len(parts) > 1:
        entry["parts"] = parts
    if a.draft:
        # A helper that drafts ahead: same safety rules, from this repo or another of the same model.
        drepo = a.draft_repo or a.repo
        dd = d if drepo == a.repo else info(drepo)
        dfiles = {f["path"]: f for f in tree(drepo, dd["sha"])}
        f = dfiles.get(a.draft) or sys.exit(f"draft {a.draft} not in {drepo}")
        problems = safety(drepo, dd, [f])
        if problems:
            sys.exit("DRAFT REFUSED:\n  " + "\n  ".join(problems))
        entry["draft"] = {
            "url": f"https://huggingface.co/{drepo}/resolve/{dd['sha']}/{f['path']}",
            "sha256": f["lfs"]["oid"],
            "bytes": f["size"],
            "kind": a.draft_type,
        }
    for k in ["title", "blurb", "card", "strengths", "shape", "color", "smarts", "sources"]:
        v = getattr(a, k)
        if v is not None:
            entry[k] = v
    entry = {k: v for k, v in entry.items() if v is not None}
    models = json.loads(CATALOG.read_text())
    old = next((m for m in models if m["id"] == a.id), None)
    if old:
        # Keep what Twyn measured and the hand-written presentation unless replaced.
        for k in ["tool_score", "title", "blurb", "card", "strengths", "shape", "color", "smarts",
                  "sources", "draft"]:
            if k in old and k not in entry:
                entry[k] = old[k]
        models[models.index(old)] = entry
    else:
        models.append(entry)
    write(models)
    print(f"added {a.id}: {entry['bytes'] / 1e9:.2f} GB, {entry['params']}B params, "
          f"{entry.get('context')} ctx, {entry.get('license')}, {len(parts)} file(s)")


def cmd_verify(a):
    bad = 0
    for m in json.loads(CATALOG.read_text()):
        repo = m.get("repo") or m["url"].split("huggingface.co/")[1].split("/resolve/")[0]
        try:
            d = info(repo)
            commit = m["url"].split("/resolve/")[1].split("/")[0]
            names = {f["path"]: f for f in tree(repo, commit)}
            parts = m.get("parts") or [{"url": m["url"], "sha256": m["sha256"], "bytes": m["bytes"]}]
            files = []
            for p in parts:
                f = names.get(p["url"].split(f"/resolve/{commit}/")[1])
                if not f or f["lfs"]["oid"] != p["sha256"] or f["size"] != p["bytes"]:
                    raise ValueError(f"checksum or size changed for {p['url']}")
                files.append(f)
            problems = safety(repo, d, files)
            print(f"{'ok ' if not problems else 'BAD'} {m['id']:<20} {repo}")
            for p in problems:
                print(f"      {p}")
            bad += bool(problems)
        except Exception as e:
            bad += 1
            print(f"BAD {m['id']:<20} {e}")
    sys.exit(1 if bad else 0)


def models_dir():
    import os
    home = os.environ.get("TWYN_HOME") or os.path.join(
        os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"), "twyn")
    return Path(home) / "models"


def cmd_fetch(a):
    """Download every part of a model, resuming, and keep it only if the checksum matches."""
    import hashlib
    m = next(m for m in json.loads(CATALOG.read_text()) if m["id"] == a.id)
    parts = m.get("parts") or [{"url": m["url"], "sha256": m["sha256"], "bytes": m["bytes"]}]
    if m.get("draft"):
        parts = parts + [m["draft"]]
    d = models_dir(); d.mkdir(parents=True, exist_ok=True)
    for p in parts:
        dest = d / p["url"].rsplit("/", 1)[1]
        if dest.exists():
            continue
        part = dest.with_suffix(".part")
        have = part.stat().st_size if part.exists() else 0
        req = urllib.request.Request(p["url"], headers={"User-Agent": "twyn-catalog", "Range": f"bytes={have}-"})
        with urllib.request.urlopen(req, timeout=60) as r, open(part, "ab" if have else "wb") as f:
            if have and r.status != 206:
                f.truncate(0); have = 0
            while chunk := r.read(1 << 22):
                f.write(chunk)
        h = hashlib.sha256()
        with open(part, "rb") as f:
            while chunk := f.read(1 << 24):
                h.update(chunk)
        if h.hexdigest() != p["sha256"]:
            part.unlink()
            sys.exit(f"checksum mismatch for {dest.name}; deleted")
        part.rename(dest)
        print(f"fetched {dest.name}")


def cmd_score(a):
    models = json.loads(CATALOG.read_text())
    m = next(m for m in models if m["id"] == a.id)
    m["tool_score"] = round(a.score, 2)
    write(models)
    print(f"{a.id}: tool_score {m['tool_score']}")


def uses(s):
    out = [u.strip() for u in s.split(",") if u.strip()]
    bad = [u for u in out if u not in USES]
    if bad:
        raise argparse.ArgumentTypeError(f"unknown {bad}; choose from {USES}")
    return out


def write(models):
    order = {t: i for i, t in enumerate(TIERS)}
    models.sort(key=lambda m: (order.get(m.get("tier"), 0), m["bytes"]))
    CATALOG.write_text("[\n" + ",\n".join("  " + json.dumps(m, ensure_ascii=False) for m in models) + "\n]\n")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(required=True)
    f = sub.add_parser("find"); f.add_argument("query"); f.set_defaults(fn=cmd_find)
    f = sub.add_parser("files"); f.add_argument("repo"); f.set_defaults(fn=cmd_files)
    f = sub.add_parser("verify"); f.set_defaults(fn=cmd_verify)
    f = sub.add_parser("fetch"); f.add_argument("id"); f.set_defaults(fn=cmd_fetch)
    f = sub.add_parser("score"); f.add_argument("id"); f.add_argument("score", type=float); f.set_defaults(fn=cmd_score)
    f = sub.add_parser("add")
    f.add_argument("repo"); f.add_argument("file")
    f.add_argument("--id", required=True); f.add_argument("--label", required=True)
    f.add_argument("--tier", required=True, choices=TIERS)
    f.add_argument("--active", type=float, help="active parameters in billions (mixture-of-experts)")
    for k in ["title", "blurb", "shape", "color", "sources"]:
        f.add_argument(f"--{k}")
    f.add_argument("--card", help="the maker's model card, the source of --strengths "
                   "(default: the official base model's page)")
    f.add_argument("--smarts", type=float)
    f.add_argument("--strengths", type=uses,
                   help=f"comma-separated, from: {','.join(USES)} (see the rules at USES)")
    f.add_argument("--draft", help="draft helper file (speculative decoding: same answers, faster)")
    f.add_argument("--draft-repo", help="repo of the draft file, if not the model's own")
    f.add_argument("--draft-type", default="draft-mtp", choices=["draft-mtp", "draft-dflash", "draft-eagle3"])
    f.set_defaults(fn=cmd_add)
    a = p.parse_args()
    a.fn(a)


if __name__ == "__main__":
    main()
