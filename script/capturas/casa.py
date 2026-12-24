#!/usr/bin/env python3
"""Arma un HOME inventado para una captura: `casa.py <carpeta>`.

Lleva el proyecto con su historial, agentes y `gh` de mentira en el PATH, y treinta días de
consumo. Nada sale de tu computadora: ni tus proyectos, ni tus sesiones, ni lo que gastas.
"""
import datetime as dt
import json
import os
import pathlib
import random
import subprocess
import sys
import uuid

import proyecto as p

HERE = pathlib.Path(__file__).resolve().parent
home = pathlib.Path(sys.argv[1]).resolve()
now = dt.datetime.now(dt.timezone.utc)
rng = random.Random(7)


def write(path, text, executable=False):
    path = home / path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    if executable:
        path.chmod(0o755)


def programs():
    # El shell de inicio pone esta carpeta primero: gana sobre lo que tengas instalado.
    write(".zshrc", 'export PATH="$HOME/bin:/usr/bin:/bin:/usr/sbin:/sbin"\n')
    script = lambda file, *args: f'#!/bin/sh\nexec /usr/bin/python3 "{HERE / file}" {" ".join(args)} "$@"\n'
    write("bin/gh", script("gh.py"), True)
    for name, agent in [("claude-agent-acp", "claude"), ("codex-acp", "codex"), ("gemini", "gemini"), ("opencode", "opencode")]:
        write(f"bin/{name}", script("agente.py", agent), True)
    for name in ["claude", "codex"]:
        write(f"bin/{name}", "#!/bin/sh\nexit 0\n", True)


def repo():
    root = home / "code/tienda"
    root.mkdir(parents=True)

    def git(*args, **env):
        subprocess.run(["git", *args], cwd=root, check=True, stdout=subprocess.DEVNULL, env={**os.environ, "HOME": str(home), **env})

    git("init", "-q", "-b", "main")
    current, seen = "main", {"main"}
    for i, (branch, author, message, files) in enumerate(p.COMMITS):
        if branch != current:
            git("switch", "-q", *([branch] if branch in seen else ["-c", branch, "main"]))
            current = branch
            seen.add(branch)
        for name, text in files.items():
            write(f"code/tienda/{name}", text)
        when = (now - dt.timedelta(hours=9 * (len(p.COMMITS) - i))).isoformat()
        email = f"{author.lower()}@example.com"
        git("add", "-A")
        git("commit", "-qm", message, GIT_AUTHOR_NAME=author, GIT_AUTHOR_EMAIL=email, GIT_AUTHOR_DATE=when,
            GIT_COMMITTER_NAME=author, GIT_COMMITTER_EMAIL=email, GIT_COMMITTER_DATE=when)
    git("switch", "-q", "main")


def turns():
    """Los turnos de treinta días: más entre semana y de día, y cada vez un poco más."""
    for back in range(59, -1, -1):
        day = now - dt.timedelta(days=back)
        weekend = day.astimezone().weekday() >= 5
        for _ in range(rng.randint(1, 3) if weekend else rng.randint(4, 7) + (60 - back) // 20):
            start = day.astimezone().replace(hour=min(23, max(7, int(rng.gauss(14, 3)))), minute=rng.randrange(60)).astimezone(dt.timezone.utc)
            if start < now:
                yield start, [start + dt.timedelta(minutes=3 * n) for n in range(rng.randint(6, 22))]


def usage():
    projects = ["tienda", "tienda", "tienda", "reservas-api", "reservas-api", "sitio"]
    for start, times in turns():
        cwd, uid = str(home / "code" / rng.choice(projects)), str(uuid.UUID(int=rng.getrandbits(128)))
        times = [t for t in times if t < now]
        if rng.random() < 0.68:
            model = rng.choices(["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"], [5, 3, 1])[0]
            lines = [{"type": "assistant", "timestamp": t.isoformat(), "sessionId": uid, "cwd": cwd, "requestId": f"r{n}",
                      "message": {"id": f"{uid}-{n}", "model": model, "usage": {
                          "input_tokens": rng.randint(200, 2400), "output_tokens": rng.randint(300, 2600),
                          "cache_creation_input_tokens": rng.randint(2000, 9000), "cache_read_input_tokens": 18000 + 5200 * n}}} for n, t in enumerate(times)]
            write(f".claude/projects/{uid[:8]}/{uid}.jsonl", "".join(json.dumps(x) + "\n" for x in lines))
        else:
            total = {"input_tokens": 0, "cached_input_tokens": 0, "output_tokens": 0, "total_tokens": 0}
            lines = [{"timestamp": start.isoformat(), "type": "session_meta", "payload": {"id": uid, "cwd": cwd}},
                     {"timestamp": start.isoformat(), "type": "turn_context", "payload": {"model": "gpt-5.5", "cwd": cwd}}]
            for n, t in enumerate(times):
                cached, fresh, out = 12000 + 4100 * n, rng.randint(900, 4200), rng.randint(250, 2100)
                last = {"input_tokens": cached + fresh, "cached_input_tokens": cached, "output_tokens": out, "total_tokens": cached + fresh + out}
                total = {k: total[k] + last[k] for k in total}
                lines.append({"timestamp": t.isoformat(), "type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": last, "total_token_usage": total}}})
            write(f".codex/sessions/{start:%Y/%m/%d}/rollout-{uid}.jsonl", "".join(json.dumps(x) + "\n" for x in lines))
    # Vacío y recién hecho: usa los precios que trae kuaky, sin bajar otros.
    write("Library/Caches/kuaky/litellm-prices.json", "{}")


programs()
repo()
usage()
for other in ["reservas-api", "sitio"]:
    (home / "code" / other).mkdir()
