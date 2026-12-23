#!/usr/bin/env python3
"""Agente ACP falso para pruebas: responde por stdio como lo haría un agente real."""
import json
import os
import sys
import time


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def update(session, upd):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": upd}})


def read():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    if log := os.environ.get("KUAKY_MOCK_LOG"):  # lo que recibe cada agente, para revisar el cambio de agente
        with open(log, "a") as f:
            f.write(json.dumps({"agent": sys.argv[1:], **json.loads(line)}) + "\n")
    return json.loads(line)


if os.environ.get("KUAKY_MOCK_FAIL") in sys.argv[1:]:
    sys.exit(1)  # simula un agente que no arranca
if os.environ.get("KUAKY_MOCK_SLOW") in sys.argv[1:]:
    time.sleep(30)  # simula uno que tarda en conectar

# Como los adaptadores reales, que lanzan al agente en otro proceso: este no hace caso
# a que lo cierren ("stubborn") o sí, y anota su número en el archivo.
if pid_file := os.environ.get("KUAKY_MOCK_CHILD"):
    import subprocess
    ignore = "signal.signal(signal.SIGTERM, signal.SIG_IGN);" if os.environ.get("KUAKY_MOCK_STUBBORN") else ""
    code = f"import os,signal,time;{ignore}open({pid_file!r},'w').write(str(os.getpid()));time.sleep(60)"
    subprocess.Popen([sys.executable, "-c", code], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    while not (os.path.exists(pid_file) and open(pid_file).read()):
        time.sleep(0.01)

# Con argumentos (los agentes de demostración) ofrece modelos y esfuerzo desde el principio.
CONFIG = [
    {"id": "model", "name": "Model", "category": "model", "currentValue": "large",
     "options": [{"value": "large", "name": "Large"}, {"value": "medium", "name": "Medium"}, {"value": "small", "name": "Small"}]},
    {"id": "effort", "name": "Effort", "category": "thought_level", "currentValue": "medium",
     "options": [{"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}, {"value": "high", "name": "High"}]},
] if sys.argv[1:] else []


def wait_for_steering(session):
    """Turno largo: sigue hasta que lo detienen o llega una corrección con [finish]."""
    while True:
        msg = read()
        if msg.get("method") == "session/cancel":
            return "cancelled"
        if msg.get("method") == "_session/steering":
            words = " ".join(b.get("text", "") for b in msg["params"]["prompt"])
            send({"jsonrpc": "2.0", "id": msg["id"], "result": {"outcome": "injected"}})
            update(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": f"\n\nGot it: {words}"}})
            if "[finish]" in words:
                return "end_turn"


while True:
    msg = read()
    method, mid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1, "agentInfo": {"name": "mock", "title": "Mock Agent"},
              "_meta": {"steering": {"supported": True}},
              "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": True}}}})
    elif method == "session/new":
        servers = msg["params"].get("mcpServers", [])
        sid = "s1"
        if servers and servers[0]["name"] == "echo":  # devuelve en el id lo que recibió, para la prueba
            allowed = msg["params"]["_meta"]["claudeCode"]["options"]["allowedTools"]
            sid = ":".join(["mcp", servers[0]["name"], servers[0]["command"], servers[0]["env"][0]["name"], allowed[0]])
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid, **({"configOptions": CONFIG} if CONFIG else {}),
              "modes": {"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]}}})
    elif method == "session/load":
        s = msg["params"]["sessionId"]
        if os.environ.get("KUAKY_MOCK_LOST") or s == "perdida":
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": "session not found"}})
            continue
        update(s, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "pregunta vieja"}})
        update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "respuesta vieja"}})
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": [{"id": "model", "name": "Model", "category": "model",
              "currentValue": "a", "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]}]}})
    elif method == "session/set_config_option":
        p = msg["params"]
        if CONFIG:
            for option in CONFIG:
                if option["id"] == p["configId"]:
                    option["currentValue"] = p["value"]
            send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": CONFIG}})
            continue
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": [{"id": p["configId"], "name": "Model", "category": "model",
              "currentValue": p["value"], "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]}]}})
    elif method == "_session/steering":  # sin turno en curso
        send({"jsonrpc": "2.0", "id": mid, "result": {"outcome": "promptRequired", "reason": "noRunningTurn"}})
    elif method == "session/prompt":
        s = msg["params"]["sessionId"]
        if any(b.get("text") == "die" for b in msg["params"].get("prompt", [])):
            sys.exit(1)  # simula que el proceso del agente se cae
        words = " ".join(b.get("text", "") for b in msg["params"].get("prompt", []))
        if "[quick]" in words or "[slow]" in words:  # respuesta corta, o un turno que no acaba (capturas y pruebas)
            update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Offline edits now survive a reload and sync when the connection returns.\n\n- **Queue first.** Every edit is written before it is sent.\n- **Replay in order.** The queue drains oldest first."}})
            update(s, {"sessionUpdate": "tool_call", "toolCallId": "q1", "title": "Edit queue.rs", "kind": "edit", "status": "completed",
                       "content": [{"type": "diff", "path": os.path.join(os.getcwd(), "src/queue.rs"), "oldText": "a\nb\n", "newText": "a\nc\nd\ne\n"}]})
            update(s, {"sessionUpdate": "usage_update", "used": 76000, "size": 200000})
            if "[worktree]" in words:  # se cambia a su propia copia y al final anota algo en la carpeta principal
                import subprocess
                copy = os.path.join(os.getcwd(), ".claude/worktrees/offline-queue")
                subprocess.run(["git", "worktree", "add", "-q", "-b", "fix/offline-queue-on-reconnect", copy], stderr=subprocess.DEVNULL)
                update(s, {"sessionUpdate": "tool_call", "toolCallId": "w1", "title": f"cd \"{copy}\" && git status", "kind": "execute", "status": "completed",
                           "rawInput": {"command": f"cd \"{copy}\" && git status"}})
                update(s, {"sessionUpdate": "tool_call", "toolCallId": "w2", "title": "Edit README.md", "kind": "edit", "status": "completed",
                           "content": [{"type": "diff", "path": os.path.join(os.getcwd(), "README.md"), "oldText": "hi\n", "newText": "hi\nnotes\n"}]})
            if "[plan]" in words:
                update(s, {"sessionUpdate": "plan", "entries": [
                    {"content": "Write edits to the local queue", "priority": "high", "status": "completed"},
                    {"content": "Sync the queue on reconnect", "priority": "high", "status": "in_progress"},
                    {"content": "Cover it with tests", "priority": "medium", "status": "pending"}]})
                update(s, {"sessionUpdate": "tool_call", "toolCallId": "sa1", "title": "Find sync code", "kind": "think", "status": "in_progress",
                           "rawInput": {"subagent_type": "Explore", "description": "Find sync code"}, "_meta": {"claudeCode": {"toolName": "Agent"}}})
            reason = wait_for_steering(s) if "[slow]" in words else "end_turn"
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": reason}})
            continue
        if "[limit]" in words:  # se acabó el límite del plan
            reset = int(time.time()) + int(os.environ.get("KUAKY_MOCK_RESET_IN", "3600"))
            update(s, {"sessionUpdate": "usage_update", "used": 76000, "size": 200000, "_meta": {"_claude/rateLimit": {
                "status": "rejected", "rateLimitType": "five_hour", "resetsAt": reset}}})
            update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "You've hit your limit · resets later"}})
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
            continue
        if "[ask]" in words:  # se queda esperando un permiso
            send({"jsonrpc": "2.0", "id": 90, "method": "session/request_permission", "params": {"sessionId": s,
                  "toolCall": {"toolCallId": "p1", "title": "pnpm db:migrate"},
                  "options": [{"optionId": "allow", "name": "Allow once", "kind": "allow_once"}, {"optionId": "reject", "name": "Decline", "kind": "reject_once"}]}})
            read()
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
            continue
        update(s, {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "pensando"}})
        update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hola "}})
        update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "mundo"}})
        update(s, {"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "review", "description": "Review changes"},
                                                                                     {"name": "compact", "description": "Summarize the conversation"}]})
        update(s, {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Editar a.txt", "kind": "edit", "status": "pending",
                   "locations": [{"path": "/tmp/a.txt", "line": 3}]})
        # Archivos a través del cliente: leer, escribir dentro y fuera de la carpeta permitida.
        import tempfile
        root = os.path.realpath(tempfile.gettempdir())
        # Un archivo por proceso: las pruebas corren en paralelo y no deben pisarse.
        target = os.path.join(root, f"kuaky-mock-acp-{os.getpid()}.txt")
        send({"jsonrpc": "2.0", "id": 97, "method": "fs/write_text_file", "params": {"sessionId": s, "path": target, "content": "uno\ndos\n"}})
        w = read()
        assert w.get("id") == 97 and "error" not in w, w
        send({"jsonrpc": "2.0", "id": 98, "method": "fs/read_text_file", "params": {"sessionId": s, "path": target, "line": 2, "limit": 1}})
        r = read()
        assert r["result"]["content"] == "dos\n", r
        send({"jsonrpc": "2.0", "id": 99, "method": "fs/write_text_file", "params": {"sessionId": s, "path": "/etc/kuaky-nope", "content": "x"}})
        fs_reply = read()
        assert fs_reply.get("id") == 99 and "error" in fs_reply, fs_reply
        # Lo que no ofrece kuaky (terminal) recibe error.
        send({"jsonrpc": "2.0", "id": 96, "method": "terminal/create", "params": {"sessionId": s, "command": "ls"}})
        t = read()
        assert t.get("id") == 96 and "error" in t, t
        send({"jsonrpc": "2.0", "id": 100, "method": "session/request_permission", "params": {
            "sessionId": s,
            "toolCall": {"toolCallId": "t1", "title": "Editar a.txt"},
            "options": [
                {"optionId": "allow", "name": "Permitir", "kind": "allow_once"},
                {"optionId": "reject", "name": "Rechazar", "kind": "reject_once"},
            ],
        }})
        answer = read()
        chosen = answer["result"]["outcome"].get("optionId")
        status = "completed" if chosen == "allow" else "failed"
        update(s, {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": status, "content": [
            {"type": "diff", "path": "/tmp/a.txt", "oldText": "a\n", "newText": "b\n"},
        ]})
        update(s, {"sessionUpdate": "plan", "entries": [{"content": "Paso 1", "priority": "high", "status": "completed"}]})
        for i, cmd in enumerate(["git status --short", "cargo test -p kuaky"]):
            update(s, {"sessionUpdate": "tool_call", "toolCallId": f"c{i}", "title": cmd, "kind": "execute", "status": "in_progress",
                       "_meta": {"terminal_info": {"terminal_id": f"c{i}"}}})
            for chunk in ["\x1b[32mrunning 3 tests\x1b[0m\n", "test a ... ok\ntest b ... ok\n", "test c ... FAILED\n"]:
                update(s, {"sessionUpdate": "tool_call_update", "toolCallId": f"c{i}",
                           "_meta": {"terminal_output_delta": {"terminal_id": f"c{i}", "data": chunk}}})
            update(s, {"sessionUpdate": "tool_call_update", "toolCallId": f"c{i}", "status": "completed" if i == 0 else "failed",
                       "_meta": {"terminal_exit": {"terminal_id": f"c{i}", "exit_code": 0 if i == 0 else 101}}})
        update(s, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "\n\nListo: el archivo quedó editado y los tests pasan."}})
        update(s, {"sessionUpdate": "tool_call", "toolCallId": "sa1", "title": "Find auth code", "kind": "think", "status": "in_progress",
                   "rawInput": {"subagent_type": "Explore", "description": "Find auth code"}, "_meta": {"claudeCode": {"toolName": "Agent"}}})
        update(s, {"sessionUpdate": "tool_call_update", "toolCallId": "sa1", "status": "completed"})
        update(s, {"sessionUpdate": "tool_call", "toolCallId": "sa2", "title": "Review PR 2278", "kind": "think", "status": "in_progress",
                   "rawInput": {"subagent_type": "general-purpose", "description": "Review PR 2278"}, "_meta": {"claudeCode": {"toolName": "Agent"}}})
        for i, (title, kind, status) in enumerate([("Read src/payments.rs", "read", "completed"), ("grep -rn \"refund\" src", "execute", "completed"),
                                                    ("Read src/refunds/mod.rs", "read", "in_progress")]):
            update(s, {"sessionUpdate": "tool_call", "toolCallId": f"sa2-{i}", "title": title, "kind": kind, "status": status,
                       "_meta": {"claudeCode": {"toolName": "Read" if kind == "read" else "Bash", "parentToolUseId": "sa2"}}})
        update(s, {"sessionUpdate": "usage_update", "used": 52000, "size": 200000, "cost": {"amount": 0.42, "currency": "USD"}})
        # Límites del plan como los manda claude-agent-acp tras cada respuesta.
        import time
        now = int(time.time())
        update(s, {"sessionUpdate": "usage_update", "used": 52000, "size": 200000, "_meta": {"_claude/rateLimit": {
            "status": "allowed", "rateLimitType": "five_hour", "utilization": 0.42, "unifiedWindows": {
                "five_hour": {"utilization": 0.42, "resetsAt": now + 2 * 3600 + 40 * 60},
                "seven_day": {"utilization": 0.18, "resetsAt": now + 4 * 86400},
                "seven_day_overage_included": {"utilization": 0.07, "resetsAt": now + 4 * 86400}}}}})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
