# claudex

`claudex` manages a named `claude-adapter` profile and switches Claude Code to it without splitting `~/.claude` history.

## Commands

```bash
claudex init-owned --profile owned --base-url https://example.com/v1 --api-key sk-... --opus-model claude-opus-4-6 --tool-format native
claudex use-owned
claudex status
claudex stop
```

Shortcuts:

```bash
ccown
ccstatus
ccdirect
```

Legacy shortcuts remain available for compatibility:

```bash
cc-own
cc-status
cclaude-own
cclaude-status
```

## Behavior

- Profile data is stored under `~/.claude-switch/claudecode/profiles/`.
- Active adapter config is written to `~/.claude-adapter/config.json`.
- A managed `claude-adapter` process is started in the background.
- Claude Code settings are updated in `~/.claude/settings.json`.
- `~/.claude/history.jsonl` and `~/.claude/sessions/` remain shared.
- `owned` profile defaults to `native` tool calling mode. Use `xml` only when your upstream model does not support native function calling.

## Expected workflow

1. Save your own provider profile once with `claudex init-owned`.
2. Switch back to it anytime with `ccown`.
3. Disable the managed proxy anytime with `ccdirect`.
4. Run normal Claude commands, for example:

```bash
claude --model claude-opus-4-6
```
