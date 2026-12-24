#!/usr/bin/env python3
"""Agente ACP de mentira para las capturas: contesta como lo haría uno real, sin red ni cuenta.

Hermano de `crates/kuaky-acp/tests/mock_agent.py`, que sirve para las pruebas. Este solo
actúa las escenas del README; qué escena toca lo decide el mensaje que recibe.
"""
import json
import os
import subprocess
import sys
import time

import proyecto as p

AGENT = sys.argv[1]
MODELS = {
    "claude": [("opus", "Opus 5.6"), ("sonnet", "Sonnet 5.6"), ("haiku", "Haiku 5.5")],
    "codex": [("gpt-5.5", "GPT-5.5")],
}.get(AGENT, [("default", "Default")])
CONFIG = [
    {"id": "model", "name": "Model", "category": "model", "currentValue": MODELS[0][0], "options": [{"value": v, "name": n} for v, n in MODELS]},
    {"id": "effort", "name": "Effort", "category": "thought_level", "currentValue": "high",
     "options": [{"value": "medium", "name": "Medium"}, {"value": "high", "name": "High"}]},
]
session = "s1"
calls = 0


def send(msg):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
    sys.stdout.flush()


def read():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    return json.loads(line)


def update(what, **fields):
    send({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": what, **fields}}})


def say(text):
    update("agent_message_chunk", content={"type": "text", "text": text})


def think(text):
    update("agent_thought_chunk", content={"type": "text", "text": text})


def tool(title, kind, name, status="completed", **fields):
    global calls
    calls += 1
    update("tool_call", toolCallId=f"c{calls}", title=title, kind=kind, status=status, _meta={"claudeCode": {"toolName": name}}, **fields)


def look(path):
    tool(f"Read {path}", "read", "Read", locations=[{"path": os.path.join(os.getcwd(), path)}])


def run(command, status="completed"):
    tool(command, "execute", "Bash", status, rawInput={"command": command})


def edit(path, old, new):
    full = os.path.join(os.getcwd(), path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w") as f:
        f.write(new)
    tool(f"Edit {path}", "edit", "Edit", locations=[{"path": full}], content=[{"type": "diff", "path": full, "oldText": old, "newText": new}])


def plan(done, now=True):
    states = ["completed"] * done + (["in_progress"] if now else []) + ["pending"] * len(p.PLAN)
    update("plan", entries=[{"content": c, "priority": "medium", "status": s} for c, s in zip(p.PLAN, states)])


def ask(title):
    """Pide permiso y se queda esperando, como en la captura."""
    send({"id": 900, "method": "session/request_permission", "params": {
        "sessionId": session, "toolCall": {"toolCallId": f"c{calls}", "title": title},
        "options": [{"optionId": "once", "name": "Allow", "kind": "allow_once"}, {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                    {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}})
    while read().get("id") != 900:
        pass


def commit(message):
    who = {"GIT_AUTHOR_NAME": "Ana", "GIT_AUTHOR_EMAIL": "ana@example.com", "GIT_COMMITTER_NAME": "Ana", "GIT_COMMITTER_EMAIL": "ana@example.com"}
    for args in (["add", "-A"], ["commit", "-qm", message]):
        subprocess.run(["git", *args], env={**os.environ, **who}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def offline_queue():
    think("The queue only lives in memory, so a reload empties it.")
    plan(0)
    say("The queue only lives in memory, so a reload empties it. I'll write each edit to disk before sending it, and replay them in order.")
    for path in ["src/queue.rs", "src/sync/replay.rs", "src/api.rs"]:
        look(path)
    edit("src/queue.rs", p.QUEUE_OLD, p.QUEUE_NEW)
    edit("src/sync/replay.rs", p.REPLAY_OLD, p.REPLAY_NEW)
    plan(2)
    say("\n\nBoth parts are in:\n\n- **Nothing gets lost.** An edit is on disk before it is sent.\n"
        "- **The order holds.** The oldest goes first, and one that fails waits its turn.\n\nI'd like to run the tests before I go on.")
    usage(76000)
    run("cargo test offline", "pending")
    ask("cargo test offline")


def reconnect_tests():
    say("I'll cover the three ways a connection can come back.")
    look("src/sync/replay.rs")
    run("cargo test reconnect", "in_progress")
    usage(31000)
    while True:  # sigue trabajando hasta que se cierre la captura
        read()


CACHE = {
    "Opus 5.6": (
        "pub struct Search {\n    names: Vec<String>,\n    seen: HashMap<String, Vec<usize>>,\n}\n\nimpl Search {\n    pub fn find(&mut self, text: &str) -> Vec<&str> {\n"
        "        let key = text.trim().to_lowercase();\n        let hits = self.seen.entry(key.clone()).or_insert_with(|| {\n            (0..self.names.len()).filter(|&i| self.names[i].contains(&key)).collect()\n        });\n"
        "        hits.iter().map(|&i| self.names[i].as_str()).collect()\n    }\n\n    pub fn set_names(&mut self, names: Vec<String>) {\n        self.names = names;\n        self.seen.clear();\n    }\n}\n",
        "The search now remembers what it already found.\n\n- **Where:** one map inside `Search`, keyed by the cleaned text.\n- **When it resets:** changing a product clears it, so a price is never stale.\n"
        "- **Tests:** a repeated search doesn't scan again, and a renamed product shows up.\n\nI left out a size limit: a shop has a few thousand products at most."),
    "Sonnet 5.6": (
        "static CACHE: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());\n\npub fn search(names: &[String], text: &str) -> Vec<String> {\n    let mut cache = CACHE.lock().unwrap();\n"
        "    cache.entry(text.into()).or_insert_with(|| scan(names, text)).clone()\n}\n",
        "I added a shared cache in front of the search.\n\n- **Where:** a global map, so every screen uses the same one.\n- **Tests:** two, for a hit and a miss.\n\n"
        "**Watch out:** it doesn't notice when a product changes. If you want that, I can clear it on every save."),
    "Codex": (
        "const LIMIT: usize = 200;\n\npub struct SearchCache {\n    entries: VecDeque<(String, Vec<usize>)>,\n}\n\nimpl SearchCache {\n    pub fn get(&self, key: &str) -> Option<&[usize]> {\n"
        "        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_slice())\n    }\n\n    pub fn put(&mut self, key: String, hits: Vec<usize>) {\n        if self.entries.len() == LIMIT {\n            self.entries.pop_front();\n        }\n"
        "        self.entries.push_back((key, hits));\n    }\n\n    pub fn clear(&mut self) {\n        self.entries.clear();\n    }\n}\n",
        "Added `SearchCache`, which keeps the last 200 searches.\n\n- The oldest search leaves when it is full.\n- Saving a product clears it.\n- Four tests cover hits, misses, the limit and clearing.\n\nSearches that repeat no longer read the product list."),
}


def product_cache():
    name = "Codex" if AGENT == "codex" else dict(MODELS)[CONFIG[0]["currentValue"]]
    code, answer = CACHE[name]
    look("src/search.rs")
    edit("src/search.rs", p.BASE["src/search.rs"], code)
    test = "#[test]\nfn a_repeated_search_is_remembered() {\n    // …\n}\n" * {"Opus 5.6": 2, "Sonnet 5.6": 2, "Codex": 4}[name]
    edit("tests/search.rs", "", test)
    commit("Cache the product search")
    say(answer)
    usage(42000)


def pull_request():
    run("git push -u origin feat/offline-queue")
    run("gh pr create --fill")
    say("It's open: **#214, Queue edits while offline**.\n\n- Three files change, and one of them is the new test.\n"
        "- The build and the tests passed.\n- Leo already approved it.\n\nIt's ready to merge when you are.")
    usage(91000)


def short_answer():
    say("Done. Safari sends the amount as text, so the total was never a number. I convert it at the edge and added a test.")
    usage(18000)


def usage(used):
    now = int(time.time())
    limits = {"_claude/rateLimit": {"status": "allowed", "unifiedWindows": {
        "five_hour": {"utilization": 0.42, "resetsAt": now + 9600}, "seven_day": {"utilization": 0.18, "resetsAt": now + 4 * 86400}}}} if AGENT == "claude" else {}
    update("usage_update", used=used, size=200000, _meta=limits)


SCENES = [("disappear", offline_queue), ("comes back", reconnect_tests), ("cache", product_cache), ("pull request", pull_request)]

while True:
    msg = read()
    method, mid, params = msg.get("method"), msg.get("id"), msg.get("params", {})
    if method == "initialize":
        send({"id": mid, "result": {"protocolVersion": 1, "agentInfo": {"name": AGENT, "title": AGENT},
                                    "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": True}}}})
    elif method == "session/new":
        send({"id": mid, "result": {"sessionId": session, "configOptions": CONFIG,
                                    "modes": {"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]}}})
    elif method == "session/set_config_option":
        for option in CONFIG:
            if option["id"] == params["configId"]:
                option["currentValue"] = params["value"]
        send({"id": mid, "result": {"configOptions": CONFIG}})
    elif method == "session/prompt":
        words = " ".join(b.get("text", "") for b in params.get("prompt", []))
        next((scene for key, scene in SCENES if key in words), short_answer)()
        send({"id": mid, "result": {"stopReason": "end_turn"}})
    elif mid is not None:
        send({"id": mid, "result": {}})
