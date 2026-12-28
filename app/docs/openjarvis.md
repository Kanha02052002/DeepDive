# DeepDive and OpenJarvis

**Not yet tried against a real OpenJarvis.** The settings below come from reading its source (commit `52e63fd`). DeepDive's side is
tested against stand-ins that send the same messages.

There are two directions. Use either or both. While one is in use the other is refused, so the two never call each other in a circle.

## 1. DeepDive talks to OpenJarvis (conversation and talk-back)

1. Start OpenJarvis: `jarvis serve`. It listens on `http://127.0.0.1:8000`.
2. In `%USERPROFILE%\.deepdive\config.toml`:

   ```toml
   [models]
   choose = "local"      # small and fast, picks buttons
   plan = "jarvis"       # conversation and whole tasks

   [models.providers.local]
   kind = "bundled"

   [models.providers.jarvis]
   kind = "open_jarvis"
   url = "http://127.0.0.1:8000"
   key = ""              # name of a saved key, only if OpenJarvis has one

   [voice]
   talk_back = true      # reads answers aloud
   ```

3. If you made a key with `jarvis auth create-key` or set `OPENJARVIS_API_KEY`, save it in DeepDive under a name and put that
   name in `key`. The key itself never goes in this file.

Good to know:

- **Another computer:** needs `https://` and `allow_cloud = true` under `[models]`, because what is on screen then leaves this one.
- **A cloud model inside OpenJarvis:** DeepDive shows OpenJarvis as local when its address is this computer. If you set OpenJarvis
  up with a cloud model or web search, text still goes there. DeepDive cannot see that.
- **Speed:** with its usual `orchestrator` agent, OpenJarvis sends the whole answer at once when it has finished thinking. DeepDive
  then speaks it sentence by sentence. `jarvis serve --agent simple` sends words as they come, but without its tools.
- **Stopping:** DeepDive stops listening at once. OpenJarvis may still finish the answer, and any tool it is using, by itself.

## 2. OpenJarvis uses DeepDive (as a tool)

DeepDive must be running. In OpenJarvis' `config.toml` (`%USERPROFILE%\.openjarvis\`, or the folder in `OPENJARVIS_HOME`):

```toml
[tools.mcp]
enabled = true
servers = "mcp-servers.json"
```

Next to it, `mcp-servers.json`:

```json
[
  {
    "name": "deepdive",
    "command": "C:\\Path\\To\\deepdive.exe",
    "args": ["mcp"],
    "include_tools": ["windows", "look", "preview", "history", "run_task"]
  }
]
```

Restart OpenJarvis afterwards.

- **Tool list:** if `[tools] enabled` or `[agent] tools` is set in OpenJarvis, add the five names there too, or it leaves them out.
  The agent must be one that uses tools, such as `orchestrator`.
- **Letting it act:** as written, `run_task` only previews. To let it act, use `"args": ["mcp", "--live"]` **and** set
  `mode = "live"` in DeepDive's own `config.toml`. Both are needed.
- **Approvals:** risky or unsure steps are asked in DeepDive's window. OpenJarvis cannot answer them. A task ends by itself after
  nine minutes, before OpenJarvis gives up at ten.
- **Privacy:** `windows` and `look` give window titles and control names to OpenJarvis, and to whatever model it uses. To allow less,
  shorten `include_tools`.
- **Untrusted text:** what comes back contains words from web pages and other programs. DeepDive says so in every answer, but it is
  up to OpenJarvis' model to keep to it. Be careful with `--live` if its agent also has a shell or file tools.

## If it does not work

| You see | Meaning |
|---|---|
| "OpenJarvis is not running" | Start `jarvis serve`, or check the address |
| "OpenJarvis wants a key" | Save its key in DeepDive and name it in `key` |
| "OpenJarvis is running, but its own model is not ready" | Start its engine, for example Ollama |
| "OpenJarvis asked for this work itself" | The two would have gone in a circle; use another model for `plan` |
| "DeepDive is not running" in OpenJarvis | Start DeepDive; OpenJarvis need not be restarted |
| No DeepDive tools in OpenJarvis | Check the path in `command` and the tool list above |
