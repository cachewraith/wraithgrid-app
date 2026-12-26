#!/usr/bin/env python3
"""Regenerates the GPUI app's offline icon subsets in app-rs/crates/app/assets:

- provider-logos.json (#78): the provider marks; sources and brand review in
  docs/PROVIDER-LOGOS.md.
- project-icons.json (#80): `dev` (devicon logos Material Icon Theme lacks), `ms` (a short list
  of Material Symbols) and `mit` (Material Icon Theme without its `folder-*` icons).
- file-icons.json (#291): the Files tab's icons, Material Icon Theme's folders and its table of
  which file or folder name has which icon (the files' own drawings are project-icons' `mit`).
- app-rs/crates/app/src/icons_svg.rs (#291): the interface's stroke icons, from Lucide (ISC).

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
    "lucide": "1.2.169",
    "material-icon-theme": "1.2.72",
    "material-symbols": "1.2.95",
}

# The theme itself, for its table of names.
THEME = "5.41.0"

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

# Interface icons: the app's name -> Lucide's (all aliases resolved below).
UI = {
    "Activity": "activity", "Annotate": "square-mouse-pointer", "Archive": "archive",
    "ArrowDown": "arrow-down", "ArrowUp": "arrow-up", "Back": "chevron-left", "Bell": "bell",
    "Bookmark": "bookmark", "Branch": "git-branch", "Chat": "message-square", "Check": "check",
    "Chevron": "chevron-right", "ChevronDown": "chevron-down", "Clock": "clock", "Close": "x",
    "Commit": "git-commit-vertical", "Compose": "square-pen", "Copy": "copy",
    "Data": "database", "Diff": "file-diff", "Error": "circle-alert", "Export": "upload", "External": "square-arrow-out-up-right", "Eye": "eye", "EyeOff": "eye-off",
    "Feedback": "message-square-warning", "File": "file", "Folder": "folder",
    "FolderOpen": "folder-open",
    "Fork": "git-fork", "Gauge": "gauge", "Globe": "globe", "Grid4": "layout-grid",
    "Image": "image", "Import": "download", "Info": "info", "Keyboard": "keyboard",
    "List": "list", "Login": "log-in", "Mic": "mic", "Minimize": "minus", "Mods": "puzzle",
    "Monitor": "monitor", "Moon": "moon", "More": "ellipsis", "Paperclip": "paperclip",
    "Pencil": "pencil-line", "Pin": "pin", "Play": "play", "Plug": "plug", "Plus": "plus",
    "PrClosed": "git-pull-request-closed", "PrDraft": "git-pull-request-draft",
    "PrMerged": "git-merge", "PullRequest": "git-pull-request", "Preset1": "square",
    "Preset2": "columns-2", "Preset3": "columns-3", "Preset4": "grid-2x2",
    "Preset6": "grid-3x2", "Quote": "text-quote", "Race": "flag", "Rename": "pencil",
    "Reply": "reply", "Restart": "rotate-cw", "Rewind": "history", "Search": "search",
    "Server": "server", "Settings": "sliders-horizontal", "Settle": "archive",
    "Shield": "shield", "SideChat": "panel-right", "Sidebar": "panel-left",
    "Skip": "chevrons-right", "Snooze": "alarm-clock", "Sparkle": "sparkles",
    "Speaker": "volume-2", "Star": "star", "Sun": "sun", "Tasks": "list-checks",
    "Terminal": "square-terminal", "Tool": "wrench", "Trash": "trash-2", "Undo": "undo-2",
    "Unzoom": "minimize",
    "User": "user-round", "UserPlus": "user-round-plus", "Users": "users-round",
    "Warn": "triangle-alert", "Zoom": "maximize",
}

# Drawn here, in the 16x16 box: the window buttons (#217) and the solid Stop.
UI_OWN = {
    "MacClose": '<path d="M5 5l6 6M11 5l-6 6" />',
    # The logo (build/icon.svg's small drawing, one colour).
    "Beekumi": (
        '<g transform="scale(.0361991) translate(-35 -33)" fill="#000" stroke="none">'
        '<path d="M208 166L164 66M304 166L348 66" stroke="#000" stroke-width="38" stroke-linecap="butt"/>'
        '<path d="M135 33h58v58h-58zM319 33h58v58h-58z"/>'
        '<path fill-rule="evenodd" d="M256 106L415.3 198V382L256 474L96.7 382V198Z'
        'M178.4 212.4L255.2 284L178.4 355.6L145.6 320.4L184.8 284L145.6 247.6ZM262 307.6h98v48h-98Z"/></g>'
    ),
    "MacFullScreen": '<path d="M4.8 4.8h4.6L4.8 9.4zM11.2 11.2H6.6l4.6-4.6z" '
                     'fill="#000" stroke="none" />',
    "MacMinimize": '<path d="M4.2 8h7.6" />',
    "MacZoom": '<path d="M8 4.2v7.6M4.2 8h7.6" />',
    "Maximize": '<rect x="4" y="4" width="8" height="8" rx="1" />',
    "Stop": '<rect x="4.5" y="4.5" width="7" height="7" rx="1.5" fill="#000" />',
}


def ui_icons(lucide: dict) -> str:
    """icons_svg.rs: every body fits a 16x16 box, so one `stroke()` draws them all."""
    def body(name: str) -> str:
        if name in lucide["icons"]:
            return lucide["icons"][name]["body"]
        alias = lucide.get("aliases", {}).get(name)
        if alias is None or set(alias) - {"parent"}:
            sys.exit(f"lucide has no icon {name}")
        return body(alias["parent"])

    bodies = dict(UI_OWN)
    for ours, theirs in UI.items():
        # The set's own group carries the stroke; the app's <svg> has it already.
        inner = re.sub(r'^<g [^>]*>(.*)</g>$', r"\1", body(theirs))
        inner = re.sub(r' (fill="none"|stroke="currentColor"|stroke-width="2"|'
                       r'stroke-linecap="round"|stroke-linejoin="round")', "", inner)
        inner = inner.replace("currentColor", "#000")
        bodies[ours] = f'<g transform="scale(.66667)" stroke-width="2.25">{inner}</g>'
    arms = "".join(f'        "{n}" => r##"{b}"##,\n' for n, b in sorted(bodies.items()))
    names = "".join(f'    "{n}",\n' for n in sorted(bodies))
    return f"""//! Generated by `scripts/gen-icons.py`: don't edit by hand. The interface's stroke icons,
//! each an SVG body for a 16x16 viewBox. From Lucide {PACKAGES["lucide"]} (Iconify; ISC licence, see
//! docs/licenses/lucide.txt), drawn in 24x24 and scaled; the `Mac*`, `Maximize` and `Stop`
//! ones are the app's own.

/// The body of the icon called `name`.
#[rustfmt::skip]
pub fn icon_body(name: &str) -> Option<&'static str> {{
    Some(match name {{
{arms}        _ => return None,
    }})
}}

/// Every icon name, for tests.
#[cfg(test)]
pub const NAMES: &[&str] = &[
{names}];
"""


def package_json(url: str, path: str) -> dict:
    with urllib.request.urlopen(url, timeout=60) as r:
        data = r.read()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        member = tar.extractfile(f"package/{path}")
        if member is None:
            sys.exit(f"{url} has no {path}")
        return json.load(member)


def icon_set(name: str) -> dict:
    return package_json(
        f"https://registry.npmjs.org/@iconify-json/{name}/-/{name}-{PACKAGES[name]}.tgz",
        "icons.json")


def file_icons(mit: dict) -> dict:
    """Which name has which icon, and the folders' drawings."""
    theme = package_json(
        f"https://registry.npmjs.org/material-icon-theme/-/material-icon-theme-{THEME}.tgz",
        "dist/material-icons.json")

    def table(names: dict, drop: str = "") -> dict:
        out = {k.lower(): v.replace("_", "-") for k, v in names.items()}
        return {k: v.removeprefix(drop) for k, v in out.items() if v in mit["icons"]}

    # What the editor knows by language, not by ending.
    ends = table({
        "js": "javascript", "mjs": "javascript", "cjs": "javascript", "ts": "typescript",
        "json": "json", "yaml": "yaml", "yml": "yaml", "xml": "xml", "java": "java",
        "htm": "html", "ini": "settings", "conf": "settings", "properties": "settings",
        "gitignore": "git", "env": "tune"})
    ends |= table(theme["fileExtensions"])
    folders = table(theme["folderNames"], "folder-")
    # `.src`, `_src` and `__src__` are found as `src`.
    folders = {k: v for k, v in folders.items()
               if (bare := k.strip("._-@")) == k or folders.get(bare) != v}
    icons = {k: v for k, v in mit["icons"].items() if k.startswith("folder")}
    # The plain folder isn't in the set: the outline all of them share, in the theme's grey.
    for ours in ("", "-open"):
        shape = re.search(r' d="[^"]+"', mit["icons"][f"folder-base{ours}"]["body"]).group(0)
        icons[f"folder{ours}"] = {"body": f'<path fill="#90a4ae"{shape}/>'}
    return {
        "ends": ends, "folders": folders, "names": table(theme["fileNames"]),
        "mit": {"width": mit.get("width", 16), "height": mit.get("height", 16),
                "icons": icons},
    }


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

    rs = ROOT / "app-rs/crates/app/src/icons_svg.rs"
    rs.write_text(ui_icons(sets["lucide"]), encoding="utf-8")
    print(f"wrote {rs.relative_to(ROOT)}")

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
    write("file-icons.json", file_icons(mit))


if __name__ == "__main__":
    main()
