#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
MARKER_BEGIN="# >>> codexx install >>>"
MARKER_END="# <<< codexx install <<<"

COMMAND_SCRIPTS=(
  "codexx"
  "cxstatus"
  "cxapi"
  "cxgpt"
  "cxhistory"
  "cxhistoryexport"
  "cstatus"
  "capi"
  "cgpt"
  "chistory"
  "chistoryexport"
  "install.sh"
)

print_help() {
  cat <<'EOF'
Usage:
  install.sh [--shell SHELL] [--rc-file PATH] [--dry-run] [--no-rc] [--help]

Options:
  --shell SHELL   Target shell: bash, zsh, fish, or auto. Default: auto
  --rc-file PATH  Override the shell rc file that will be updated
  --dry-run       Preview changes without writing files
  --no-rc         Do not modify any shell rc file; only ensure scripts are executable
  --help          Show this help message

Behavior:
  1. Marks the local command wrappers as executable
  2. Adds this directory to PATH in the target shell rc file
  3. Prints the command to use the wrappers in the current terminal immediately

Examples:
  ./install.sh
  ./install.sh --dry-run
  ./install.sh --shell bash
  ./install.sh --shell zsh --rc-file ~/.zshrc
  ./install.sh --no-rc
EOF
}

fail() {
  printf 'error: %s\n' "$1" >&2
  exit 1
}

warn() {
  printf 'warning: %s\n' "$1" >&2
}

normalize_shell_name() {
  case "$1" in
    auto|"")
      printf 'auto\n'
      ;;
    bash|zsh|fish)
      printf '%s\n' "$1"
      ;;
    *)
      fail "Unsupported shell: $1"
      ;;
  esac
}

detect_shell_name() {
  local shell_name
  shell_name="$(basename -- "${SHELL:-}")"
  case "$shell_name" in
    bash|zsh|fish)
      printf '%s\n' "$shell_name"
      ;;
    *)
      printf 'bash\n'
      ;;
  esac
}

default_rc_file() {
  case "$1" in
    bash)
      printf '%s\n' "$HOME/.bashrc"
      ;;
    zsh)
      printf '%s\n' "$HOME/.zshrc"
      ;;
    fish)
      printf '%s\n' "$HOME/.config/fish/config.fish"
      ;;
    *)
      fail "Unsupported shell for rc file lookup: $1"
      ;;
  esac
}

escape_double_quotes() {
  local value
  value="$1"
  value="${value//\\/\\\\}"
  value="${value//\"/\\\"}"
  printf '%s' "$value"
}

render_rc_block() {
  local shell_name path_value escaped_path
  shell_name="$1"
  path_value="$2"
  escaped_path="$(escape_double_quotes "$path_value")"

  case "$shell_name" in
    bash|zsh)
      cat <<EOF
$MARKER_BEGIN
export PATH="$escaped_path:\$PATH"
$MARKER_END
EOF
      ;;
    fish)
      cat <<EOF
$MARKER_BEGIN
if not contains "$escaped_path" \$PATH
    set -gx PATH "$escaped_path" \$PATH
end
$MARKER_END
EOF
      ;;
    *)
      fail "Unsupported shell for rc block rendering: $shell_name"
      ;;
  esac
}

ensure_executables() {
  local script_path
  for script_path in "${COMMAND_SCRIPTS[@]}"; do
    if [[ -f "$SCRIPT_DIR/$script_path" ]]; then
      chmod +x "$SCRIPT_DIR/$script_path"
    fi
  done
}

build_rust_history_sync() {
  local manifest_path
  manifest_path="$SCRIPT_DIR/history-sync-rs/Cargo.toml"
  if [[ ! -f "$manifest_path" ]]; then
    return
  fi
  if ! command -v cargo >/dev/null 2>&1; then
    warn "Cargo is unavailable; chistory will use the sequential Python history migration."
    return
  fi
  printf 'building: Rust parallel history sync helper\n'
  if ! cargo build --release --manifest-path "$manifest_path"; then
    warn "Rust helper build failed; chistory will use the sequential Python history migration."
  fi
}

remove_existing_block() {
  local source_file
  source_file="$1"
  awk -v begin="$MARKER_BEGIN" -v end="$MARKER_END" '
    $0 == begin { skipping = 1; next }
    $0 == end   { skipping = 0; next }
    !skipping   { print }
  ' "$source_file"
}

write_rc_file() {
  local shell_name rc_file temp_file stripped_file
  shell_name="$1"
  rc_file="$2"

  mkdir -p "$(dirname -- "$rc_file")"
  touch "$rc_file"

  temp_file="$(mktemp)"
  stripped_file="$(mktemp)"
  trap 'rm -f "$temp_file" "$stripped_file"' RETURN

  remove_existing_block "$rc_file" > "$stripped_file"
  {
    cat "$stripped_file"
    if [[ -s "$stripped_file" ]]; then
      printf '\n'
    fi
    render_rc_block "$shell_name" "$SCRIPT_DIR"
    printf '\n'
  } > "$temp_file"

  mv "$temp_file" "$rc_file"
  rm -f "$stripped_file"
  trap - RETURN
}

print_summary() {
  local shell_name rc_file
  shell_name="$1"
  rc_file="$2"

  printf 'install_dir: %s\n' "$SCRIPT_DIR"
  printf 'shell: %s\n' "$shell_name"
  if [[ -n "$rc_file" ]]; then
    printf 'rc_file: %s\n' "$rc_file"
  fi
  printf 'commands: %s\n' "codexx cxstatus cxapi cxgpt cxhistory cxhistoryexport cstatus capi cgpt chistory chistoryexport"
  printf 'use_now: export PATH="%s:$PATH"\n' "$SCRIPT_DIR"
}

main() {
  local shell_name rc_file dry_run no_rc
  shell_name="auto"
  rc_file=""
  dry_run=0
  no_rc=0

  while [[ $# -gt 0 ]]; do
    case "$1" in
      --shell)
        [[ $# -ge 2 ]] || fail "Missing value for --shell"
        shell_name="$(normalize_shell_name "$2")"
        shift 2
        ;;
      --rc-file)
        [[ $# -ge 2 ]] || fail "Missing value for --rc-file"
        rc_file="$2"
        shift 2
        ;;
      --dry-run)
        dry_run=1
        shift
        ;;
      --no-rc)
        no_rc=1
        shift
        ;;
      --help|-h)
        print_help
        exit 0
        ;;
      *)
        fail "Unknown argument: $1"
        ;;
    esac
  done

  if [[ "$shell_name" == "auto" ]]; then
    shell_name="$(detect_shell_name)"
  fi

  if [[ -z "$rc_file" && "$no_rc" -eq 0 ]]; then
    rc_file="$(default_rc_file "$shell_name")"
  fi

  ensure_executables

  if [[ "$dry_run" -eq 1 ]]; then
    print_summary "$shell_name" "$rc_file"
    if [[ "$no_rc" -eq 0 ]]; then
      printf '%s\n' '--- rc block preview ---'
      render_rc_block "$shell_name" "$SCRIPT_DIR"
    else
      printf 'rc_file_update: skipped (--no-rc)\n'
    fi
    exit 0
  fi

  build_rust_history_sync

  if [[ "$no_rc" -eq 0 ]]; then
    write_rc_file "$shell_name" "$rc_file"
  fi

  print_summary "$shell_name" "$rc_file"
  if [[ "$no_rc" -eq 0 ]]; then
    printf 'status: installed\n'
    printf 'next_step: run `source "%s"` or open a new shell\n' "$rc_file"
  else
    printf 'status: executables_ready\n'
    printf 'next_step: run `export PATH="%s:$PATH"` in your shell\n' "$SCRIPT_DIR"
  fi

  if ! command -v codex >/dev/null 2>&1; then
    warn "`codex` is not currently in PATH. The wrappers will work after Codex itself is installed or added to PATH."
  fi
}

main "$@"
