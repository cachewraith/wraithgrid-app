#!/usr/bin/env python3
"""A stand-in for the claude CLI in a chat that uses computer use (#289) as a real one would: it
starts the MCP server its --mcp-config names. A prompt with "form" fills in computer-form.py's
window (asking for access first), "again" only reads it with what this chat was allowed before,
"long" drags in it until it is stopped; anything else, and all other messages, go to
demo-claude-chat.sh. No model, no network. One line per check in agent-<pane>.log, in
$FAKE_AGENT_DIR or the folder it runs in."""
import json
import os
import re
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
PANE = os.environ.get("WRAITHGRID_PANE", "none")
SECRET = "hunter2"
log = open(os.path.join(os.environ.get("FAKE_AGENT_DIR", "."), f"agent-{PANE}.log"), "a")
lock = threading.Lock()
said = 0


def note(line):
    log.write(line + "\n")
    log.flush()


def check(what, ok, detail=""):
    note(f"{'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f"\n     {detail[:900]!r}"))


def say(**message):
    with lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def answer(text):
    global said
    said += 1
    say(type="assistant", message={"id": f"c{said}", "content": [{"type": "text", "text": text}]}, parent_tool_use_id=None)
    say(type="result", subtype="success", is_error=False, duration_ms=1200, total_cost_usd=0, usage={}, result="", session_id="demo-session")


class Mcp:
    def __init__(self, config):
        exe = json.load(open(config))["mcpServers"]["wraithgrid"]["command"]
        self.p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.n = 0
        self.ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "fake"})

    def ask(self, method, **params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        r = json.loads(self.p.stdout.readline())
        return r.get("result", r)

    def tool(self, name, **args):
        r = self.ask("tools/call", name=f"computer_{name}", arguments=args)
        text = "\n".join(c.get("text", "") for c in r.get("content", []))
        note(f"     {name} {json.dumps(args)} -> {text.splitlines()[0] if text else r}")
        check(f"  {name}: no password in the answer", SECRET not in json.dumps(r))
        return text, bool(r.get("isError")), [c for c in r.get("content", []) if c["type"] == "image"]


def ref(text, pattern):
    line = next((l for l in text.splitlines() if re.search(pattern, l)), "")
    found = re.search(r"\[(e\d+)\]", line)
    return found.group(1) if found else "e999999"


def fill_in(m):
    text, _, _ = m.tool("apps")
    check("Wraithgrid itself is never allowed", re.search(r"wraithgrid.*never|never.*wraithgrid", text, re.I | re.S), text)
    text, err, _ = m.tool("allow", app="wraithgrid")
    check("asking for Wraithgrid is refused", err and "Wraithgrid itself" in text, text)
    text, err, _ = m.tool("allow", app="computer-form")
    check("the user allowed the form", not err, text)
    if err:
        return f"I may not use it: {text}"
    m.tool("apps")
    text, err, _ = m.tool("read", window="w1")
    check("the window is a list of elements", not err and "Save" in text, text)
    m.tool("type", ref=ref(text, 'text "Name"'), text="Ada", replace=True)
    m.tool("click", ref=ref(text, "Gift wrap"))
    m.tool("click", ref=ref(text, 'button "Save"'))
    text, _, _ = m.tool("read", window="w1")
    check("the form was sent", "Saved Ada, gift: True" in text, text)
    _, err, pictures = m.tool("screenshot", window="w1")
    check("it gets a picture", not err and len(pictures) == 1)
    return "The order for Ada is saved, with gift wrap."


def again(m):
    m.tool("apps")
    text, err, _ = m.tool("read", window="w1")
    note(f"READ {'refused' if err else 'allowed'}")
    return text.splitlines()[0]


def long(m):
    for i in range(40):
        text, err, _ = m.tool("drag", window="w1", **{"from": "60,260", "to": "160,290"})
        if err:
            note(f"STOPPED after {i} drags")
            return text
    note("NEVER STOPPED")
    return "Done dragging."


config = next((a.split("=", 1)[1] for a in sys.argv if a.startswith("--mcp-config=")), None)
check("the CLI was given the MCP server", config is not None, str(sys.argv))
mcp = None


def turn(work):
    global mcp
    try:
        mcp = mcp or Mcp(config)
        answer(work(mcp))
    except Exception as e:  # noqa: BLE001
        check("the turn ran", False, repr(e))
        answer(f"It broke: {e!r}")


demo = subprocess.Popen(
    [os.path.join(HERE, "demo-claude-chat.sh"), *sys.argv[1:]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
)


def pass_on():
    for line in demo.stdout:
        with lock:
            sys.stdout.write(line)
            sys.stdout.flush()


threading.Thread(target=pass_on, daemon=True).start()
for line in sys.stdin:
    work = None
    if '"type":"user"' in line.replace(" ", ""):
        work = next((f for w, f in [("form", fill_in), ("again", again), ("long", long)] if w in line), None)
    if work:
        threading.Thread(target=turn, args=(work,), daemon=True).start()
    else:
        demo.stdin.write(line)
        demo.stdin.flush()
if mcp:
    mcp.p.stdin.close()
demo.stdin.close()
demo.wait()
