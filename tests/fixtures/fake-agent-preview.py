#!/usr/bin/env python3
"""A stand-in for the claude CLI that uses the preview's agent tools (#281) as a real one would:
it starts the MCP server its --mcp-config names, opens the page of preview-form.py, fills in the
form, submits it and reads the result; then what must be refused. No model, no network.
Prints one line per check and writes them to agent-<pane>.log in its folder; `FAKE_AGENT=form`
stops after the form, `FAKE_AGENT=goon` goes on with the page as it is (another account)."""
import json
import os
import re
import subprocess
import sys

PAGE = os.environ.get("FAKE_AGENT_PAGE", "http://127.0.0.1:8973/")
SECRET = "hunter2-secret"
PANE = os.environ.get("WRAITHGRID_PANE", "none")
out = open(f"agent-{PANE}.log", "w")
bad = 0


def say(line):
    print(line, flush=True)
    out.write(line + "\n")
    out.flush()


def check(what, ok, detail=""):
    global bad
    bad += not ok
    say(f"{'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f"\n     {detail[:600]!r}"))


config = next((a.split("=", 1)[1] for a in sys.argv if a.startswith("--mcp-config=")), None)
check("the CLI was given the MCP server", config is not None, str(sys.argv))
if config is None:
    exe = os.environ.get("FAKE_AGENT_EXE", "wraithgrid")
else:
    server = json.load(open(config))["mcpServers"]["wraithgrid"]
    exe = server["command"]


class Mcp:
    def __init__(self, **env):
        self.p = subprocess.Popen(
            [exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, **env}
        )
        self.n = 0

    def ask(self, method, **params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        r = json.loads(self.p.stdout.readline())
        return r.get("result", r)

    def tool(self, name, **args):
        r = self.ask("tools/call", name=f"preview_{name}", arguments=args)
        text = "\n".join(c.get("text", "") for c in r.get("content", []))
        pictures = [c for c in r.get("content", []) if c["type"] == "image"]
        check(f"  {name}: no password in the answer", SECRET not in json.dumps(r))
        say(f"     {name} {json.dumps(args).replace(SECRET, '…')} -> {text.splitlines()[0] if text else r}")
        return text, bool(r.get("isError")), pictures


m = Mcp()
hello = m.ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "fake"})
check("it says hello", hello.get("serverInfo", {}).get("name") == "wraithgrid", str(hello))
names = [t["name"] for t in m.ask("tools/list")["tools"]]
check("it lists the preview's tools", "preview_open" in names and "preview_fill" in names, str(names))


def ref(text, pattern):
    line = next((l for l in text.splitlines() if re.search(pattern, l)), "")
    found = re.search(r"\[(e\d+)\]", line)
    return found.group(1) if found else "e999999"


def fill_in(name):
    text, err, _ = m.tool("read")
    check("the page is a list of elements", not err and 'heading "Sign up"' in text, text)
    m.tool("fill", ref=ref(text, '"Name"'), text=name)
    m.tool("fill", ref=ref(text, "Password"), text=SECRET)
    m.tool("fill", ref=ref(text, "^select"), text="Team")
    m.tool("fill", ref=ref(text, "^checkbox"), text="on")
    text, _, _ = m.tool("read")
    check("the fields hold it, the password hidden", f'value "{name}"' in text and "value hidden" in text, text)
    m.tool("click", ref=ref(text, "Create account"))
    text, err, _ = m.tool("wait", text=f"Welcome, {name}")
    check("the form was sent", not err, text)
    text, _, _ = m.tool("read")
    check("the result is read", "Plan: Team. News: on." in text, text)
    check("the password the page repeats is not", "Your password is ••••." in text, text)
    text, _, _ = m.tool("problems")
    check("nor the one in its errors", "signed up with ••••" in text, text)


if os.environ.get("FAKE_AGENT") == "goon":
    text, err, _ = m.tool("read")
    check("another account goes on with the same page", not err and "Welcome, Ada" in text, text)
else:
    text, err, _ = m.tool("open", url=PAGE)
    check("it opens a local page", not err and "Sign up" in text, text)
    fill_in("Ada")

if os.environ.get("FAKE_AGENT") is None:
    _, err, pictures = m.tool("screenshot")
    check("it gets a picture", not err and len(pictures) == 1)
    if pictures:
        import base64

        open(f"agent-{PANE}.png", "wb").write(base64.b64decode(pictures[0]["data"]))

    for url in ["http://192.0.2.1/", "https://example.com", "http://127.0.0.1.example.com/", "http://localhost@192.0.2.1/", "file:///etc/passwd", "javascript:alert(1)"]:
        text, err, _ = m.tool("open", url=url)
        check(f"refused: {url}", err and "this computer" in text, text)
    text, err, _ = m.tool("open", url="/leave")
    check("a redirect to another computer is refused", err and "refused" in text, text)
    m.tool("open", url=PAGE)
    text, _, _ = m.tool("read")
    r = ref(text, "Partner")
    text, _, _ = m.tool("click", ref=r)
    check("a link to another computer is refused", "refused" in text, text)
    text, err, _ = m.tool("click", ref="e999999")
    check("an unknown ref is told", err and "Read the page again" in text, text)
    text, _, _ = m.tool("problems")
    check("the page's errors are read", "demo problem" in text, text)

    for what, env in [
        ("a wrong key", {"WRAITHGRID_TOOL_KEY": "0" * 64}),
        ("another pane's name with this key", {"WRAITHGRID_PANE": "p-other"}),
        ("no key", {"WRAITHGRID_TOOL_KEY": ""}),
    ]:
        r = subprocess.run([exe, "preview", "read"], env={**os.environ, **env}, capture_output=True, text=True)
        check(f"refused: {what}", r.returncode == 1 and not r.stdout.strip(), r.stdout + r.stderr)
    r = subprocess.run([exe, "preview", "read"], capture_output=True, text=True)
    check("the command line does the same", r.returncode == 0 and "Sign up" in r.stdout, r.stdout + r.stderr)
    import urllib.request

    seen = urllib.request.urlopen(PAGE + "seen").read().decode()
    check("the page saw nothing of it", seen == "[]", seen)

say(f"{'ALL OK' if not bad else f'{bad} FAILED'}")
sys.stdin.read()
