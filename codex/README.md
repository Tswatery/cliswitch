# codexx

`codexx` is a small wrapper around `codex` for switching between API mode and ChatGPT login mode without splitting your local history.

## Goals

- Keep one shared `CODEX_HOME`
- Keep `history.jsonl`, `sessions/`, `memories/`, and sqlite state files in the same place
- Restore API mode quickly even after ChatGPT login overwrites `auth.json`
- Keep portable API/GPT config templates inside this project so moving to another machine still works
- Do not manage browser cookies or ChatGPT session caches

## Commands

```bash
codexx status
codexx save-api-key
codexx api
codexx gpt
codexx history
codexx export-history
```

Shortcuts:

```bash
cxstatus
cxapi
cxgpt
cxhistory
cxhistoryexport
```

Legacy shortcuts remain available for compatibility:

```bash
cstatus
capi
cgpt
chistory
chistoryexport
```

Pass through native Codex arguments after `--`:

```bash
codexx api -- --help
codexx gpt -- resume --last
codexx history -- --last
codexx export-history --output /tmp/codex-history.jsonl
```

## Paths

- Shared Codex data: `CODEX_HOME` or `~/.codex`
- API snapshot: `CODEX_SWITCH_HOME/codex/auth/api.json` or `~/.codex-switch/codex/auth/api.json`
- Active config: `CODEX_HOME/config.toml` or `~/.codex/config.toml`
- Portable API config template: `codex/config/config.toml.api`
- Portable GPT config template: `codex/config/config.toml.gpt` (official OpenAI login template)

## Install

Use the installer:

```bash
bash "/path/to/cliswitch/codex/install.sh"
```

If you run `codexx` on Python 3.10 or earlier, install `tomli` first:

```bash
python3 -m pip install tomli
```

Preview what it will change:

```bash
bash "/path/to/cliswitch/codex/install.sh" --dry-run
```

Show help:

```bash
bash "/path/to/cliswitch/codex/install.sh" --help
```

## Behavior

- `codexx api` restores API auth into `auth.json`, restores `config.toml` from the project template `codex/config/config.toml.api`, then launches `codex` with `forced_login_method="api"`.
- `codexx gpt` keeps the same `CODEX_HOME`, backs up API auth if needed, restores an official OpenAI login `config.toml` from `codex/config/config.toml.gpt`, then launches `codex` with `forced_login_method="chatgpt"`.
- `codexx history` leaves auth and `config.toml` untouched, then launches `codex resume --all` so you can browse global history without switching login mode.
- `codexx export-history` leaves auth and `config.toml` untouched, then exports every thread plus its full rollout events into one JSONL file under `~/.codex/exports/` by default.
- `codexx api -- resume ...` and `codexx gpt -- resume ...` inject `--all` by default so the picker shows global history instead of filtering by the current working directory.
- `codexx api`, `codexx gpt`, and `codexx history` automatically run the same provider sync step before launching Codex, so switching providers does not hide old `source='vscode'` threads in Cursor.
- If project templates are missing, `codexx` bootstraps them once from legacy local files or the current active config. The GPT template is normalized into an official `model_provider = "openai"` config for portability.
- After templates exist, they act as the portable source of truth for later switches across machines.
- Portable templates strip machine-specific `[projects."..."]` sections. When restoring, `codexx` merges back the current machine's local project trust entries from the active config.
- Chat history remains shared because the tool never switches `CODEX_HOME`.
- Auth switching affects newly started Codex processes. A Codex session that is already running keeps its current auth until it is restarted.
