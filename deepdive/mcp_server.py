"""Lets other AI agents use DeepDive over MCP (JSON-RPC on stdin and stdout).

Nobody is at this end to answer questions, so anything that would ask is refused.
What `look` returns goes to the calling agent, which may be a cloud service.
"""

from __future__ import annotations

import json
import sys

from .agent import Agent
from .choose import ModelError, describe
from .screen import Screen, ScreenError

_WINDOW = {"type": "string", "description": "Part of the window's title"}
_REQUEST = {"type": "string", "description": "Plain steps, for example: click Save then press tab"}


def _tool(name: str, description: str, **properties) -> dict:
    schema = {"type": "object", "properties": properties, "required": list(properties)}
    return {"name": name, "description": description, "inputSchema": schema}


TOOLS = [
    _tool("windows", "List open windows."),
    _tool("look", "List the controls in a window as text.", window=_WINDOW),
    _tool("preview", "Show what a request would do. Changes nothing.", window=_WINDOW, request=_REQUEST),
    _tool("do", "Carry out a request. Risky or unsure steps are refused.", window=_WINDOW, request=_REQUEST),
]


class Server:
    def __init__(self, screen: Screen, model, live: bool) -> None:
        self.screen, self.model, self.live = screen, model, live
        self.tools = [t for t in TOOLS if live or t["name"] != "do"]

    def _call(self, name: str, args: dict) -> str:
        if name not in {t["name"] for t in self.tools}:
            raise ValueError(f"no tool called {name}")
        if name == "windows":
            return "\n".join(f'{w["title"]} ({w["app"]})' for w in self.screen.windows())
        said: list[str] = []

        def no_one_to_ask(question: str) -> bool:
            said.append(f"  needs the person's approval: {question.strip()}")
            return False

        agent = Agent(self.screen, self.model, live=name == "do", say=said.append, ask=no_one_to_ask)
        if not str(args.get("window", "")).strip():
            raise ValueError("name a window")
        agent.pick_window(str(args["window"]))
        if agent.window is None:
            raise ValueError("no window with that title")
        if name == "look":
            snap = self.screen.snapshot(agent.window["hwnd"])
            return "\n".join([snap.title, *(describe(e) for e in snap.elements)])
        ok = agent.run(str(args.get("request", "")))
        return "\n".join([*said, "finished" if ok else "stopped before the end"])

    def answer(self, msg: dict) -> dict | None:
        method, params = msg.get("method"), msg.get("params") or {}
        if "id" not in msg:
            return None  # a notification
        if method == "initialize":
            result = {
                "protocolVersion": params.get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "deepdive", "version": "0.1.0"},
            }
        elif method == "ping":
            result = {}
        elif method == "tools/list":
            result = {"tools": self.tools}
        elif method == "tools/call":
            try:
                text, bad = self._call(params.get("name", ""), params.get("arguments") or {}), False
            except (ValueError, ScreenError, ModelError) as e:
                text, bad = str(e), True
            result = {"content": [{"type": "text", "text": text}], "isError": bad}
        else:
            return {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"unknown method {method}"}}
        return {"jsonrpc": "2.0", "id": msg["id"], "result": result}


def serve(screen: Screen, model, live: bool) -> None:
    server = Server(screen, model, live)
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            reply = server.answer(json.loads(line))
        except ValueError:
            reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "not JSON"}}
        if reply is not None:
            print(json.dumps(reply), flush=True)
