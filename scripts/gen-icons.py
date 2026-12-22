#!/usr/bin/env python3
"""Regenerates the GPUI app's offline icon subsets in app-rs/crates/app/assets:

- provider-logos.json (#78): the provider marks; sources and brand review in
  docs/PROVIDER-LOGOS.md.
- project-icons.json (#80): `dev` (devicon logos Material Icon Theme lacks), `ms` (a short list
  of Material Symbols) and `mit` (Material Icon Theme without its `folder-*` icons).

The Iconify sets are pinned npm packages, downloaded from the npm registry into a temporary
folder; the Codex and Qwen marks are vendored in scripts/ (provider-logo-*.svg). Edit the lists below,
then run `python3 scripts/gen-icons.py` from anywhere. Output: compact JSON, keys sorted, no
final newline (the files as the app has bundled them since 2.17).
"""

import io
import json
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "app-rs/crates/app/assets"

PACKAGES = {
    "devicon": "1.2.71",
    "material-icon-theme": "1.2.72",
    "material-symbols": "1.2.95",
}

# Logos Material Icon Theme has no file icon for.
DEVICON = ["spring", "electron", "archlinux", "flutter", "apple", "windows8", "ubuntu",
           "debian", "fedora", "dotnetcore", "nextjs"]

# General icons (Material Symbols, rounded).
SYMBOLS = ["folder", "desktop-windows", "computer", "dns", "storage", "cloud", "terminal", "code",
           "api", "web", "sports-esports", "school", "book", "description", "shopping-cart",
           "home", "work", "science", "rocket-launch", "bug-report", "music-note", "palette",
           "star", "favorite", "bolt", "lock", "chat", "smart-toy", "monitoring"]

# Provider marks: CLI -> (package, icon).
PROVIDERS = {
    "claude": ("devicon", "claude"),
    "agy": ("devicon", "antigravity"),
    "cursor": ("devicon", "cursor"),
    "gemini": ("material-icon-theme", "gemini-ai"),
    "opencode": ("material-icon-theme", "opencode"),
}


def icon_set(name: str) -> dict:
    url = f"https://registry.npmjs.org/@iconify-json/{name}/-/{name}-{PACKAGES[name]}.tgz"
    with urllib.request.urlopen(url, timeout=60) as r:
        data = r.read()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        member = tar.extractfile("package/icons.json")
        if member is None:
            sys.exit(f"{url} has no icons.json")
        return json.load(member)


def pick(s: dict, names: list) -> dict:
    missing = [n for n in names if n not in s["icons"]]
    if missing:
        sys.exit(f"{s.get('prefix')} has no icon {missing}")
    return {"width": s.get("width", 16), "height": s.get("height", 16),
            "icons": {n: s["icons"][n] for n in names}}


def write(name: str, value: dict) -> None:
    path = ASSETS / name
    path.write_text(json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False),
                    encoding="utf-8")
    print(f"wrote {path.relative_to(ROOT)} ({path.stat().st_size} bytes)")


def main() -> None:
    sets = {name: icon_set(name) for name in PACKAGES}

    providers = {}
    for cli, (pkg, name) in PROVIDERS.items():
        s = sets[pkg]
        if name not in s["icons"]:
            sys.exit(f"Missing provider logo: {name}")
        providers[cli] = {"width": s.get("width", 16), "height": s.get("height", 16),
                          **s["icons"][name]}
    providers["cursor"]["body"] = providers["cursor"]["body"].replace("#555", "currentColor")
    # Monochrome marks from Simple Icons (CC0): ChatGPT's knot identifies Codex accounts.
    for cli, file in [("codex", "chatgpt"), ("qwen", "qwen")]:
        svg = (ROOT / f"scripts/provider-logo-{file}.svg").read_text(encoding="utf-8")
        path = re.search(r"<path[^>]*/>", svg).group(0)
        providers[cli] = {"width": 24, "height": 24,
                          "body": path.replace("<path ", '<path fill="currentColor" ', 1)}
    write("provider-logos.json", providers)

    mit = sets["material-icon-theme"]
    write("project-icons.json", {
        "dev": pick(sets["devicon"], DEVICON),
        "ms": pick(sets["material-symbols"], SYMBOLS),
        "mit": {"width": mit.get("width", 16), "height": mit.get("height", 16),
                "icons": {k: v for k, v in mit["icons"].items() if not k.startswith("folder")}},
    })


if __name__ == "__main__":
    main()
