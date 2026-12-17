#!/usr/bin/env bash
# Run on the target PC (over ssh): a local translation model for iwannaread's
# "Local model" engine, with no root. llama.cpp's official Vulkan build
# (b11429, the version measured in docs/phase2/translators.md, checked against
# GitHub's SHA-256) and a GGUF model run as a systemd user service, listening
# on 127.0.0.1:18473 only (the app's default local URL).
#
#   bash local-model.sh install LLAMA_TARBALL GGUF [ALIAS]   # both copied over first
#   bash local-model.sh slots N        # translate N lines at once (install: 2)
#   bash local-model.sh status | bench | stop | uninstall
#
# Everything lives in ~/.local/share/iwannaread-llama and
# ~/.config/systemd/user/iwannaread-llama.service; uninstall removes both.
set -euo pipefail
dir=$HOME/.local/share/iwannaread-llama
unit=$HOME/.config/systemd/user/iwannaread-llama.service
release=llama-b13007
release_sha=4370a434692765106f6be3f57992286e4193bd868c282ee99e82a6b2c7275379
port=18473

health() { curl -sf "http://127.0.0.1:$port/health" >/dev/null; }

# The service for MODEL (a .gguf) under ALIAS, translating SLOTS lines at once.
# - Each slot has a 4096-token context: its prompts are about 1,000 tokens
#   plus ten dialogue turns.
# - Two slots: a screen's second new line no longer waits for the first (on
#   the real-card PC with one slot: 384 ms, then 574 ms). The 12 GB card also holds OCR
#   and the overlay.
# - --swa-full and no context checkpoints keep llama.cpp's prompt cache across
#   requests (the comparison's "tuned" server: first text 1.5 s -> 0.3 s on
#   Gemma 4).
write_unit() {
  local model=$1 alias=$2 slots=$3
  cat >"$unit" <<EOF
[Unit]
Description=llama.cpp server for iwannaread's local translations
After=graphical-session.target

[Service]
ExecStart=$dir/$release/llama-server -m $model --alias $alias --host 127.0.0.1 --port $port -ngl 999 -c $((4096 * slots)) -np $slots -fa auto --jinja --swa-full --ctx-checkpoints 0
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
EOF
}

wait_healthy() {
  for _ in $(seq 120); do health && break; sleep 1; done
  if health; then echo "llama-server is up on 127.0.0.1:$port"; else
    echo "llama-server did not come up"; journalctl --user -u iwannaread-llama.service -n 30 --no-pager; exit 1
  fi
}

case ${1:-} in
install)
  tarball=${2:?LLAMA_TARBALL}; gguf=${3:?GGUF}; alias=${4:-gemma4-12b}
  echo "$release_sha  $tarball" | sha256sum -c --quiet
  mkdir -p "$dir/models" "$(dirname "$unit")"
  tar -xzf "$tarball" -C "$dir"
  mv -f "$gguf" "$dir/models/"
  write_unit "$dir/models/$(basename "$gguf")" "$alias" "${SLOTS:-2}"
  systemctl --user daemon-reload
  systemctl --user enable --now iwannaread-llama.service
  wait_healthy
  ;;
slots)
  slots=${2:?N}
  model=$(sed -n 's/.* -m \([^ ]*\) .*/\1/p' "$unit")
  alias=$(sed -n 's/.* --alias \([^ ]*\) .*/\1/p' "$unit")
  write_unit "$model" "$alias" "$slots"
  systemctl --user daemon-reload
  systemctl --user restart iwannaread-llama.service
  wait_healthy
  ;;
status)
  systemctl --user --no-pager status iwannaread-llama.service | head -5
  health && echo healthy || echo "not answering"
  command -v nvidia-smi >/dev/null && nvidia-smi --query-gpu=memory.used,memory.total --format=csv,noheader
  ;;
bench)
  # One copy of the model fits in video memory: the service pauses meanwhile.
  model=$(find "$dir/models" -name "*.gguf" | head -1)
  systemctl --user stop iwannaread-llama.service
  "$dir/$release/llama-bench" -m "$model" -ngl 999 -fa 1 -p 512,64 -n 32 -r 3 2>&1 | grep -v "^load_backend\|^ggml_vulkan: \|^$" || true
  systemctl --user start iwannaread-llama.service
  ;;
stop)
  systemctl --user disable --now iwannaread-llama.service
  ;;
uninstall)
  systemctl --user disable --now iwannaread-llama.service 2>/dev/null || true
  rm -f "$unit"; systemctl --user daemon-reload
  rm -rf "$dir"
  echo "removed $dir and the service"
  ;;
*) echo "usage: local-model.sh install LLAMA_TARBALL GGUF [ALIAS] | slots N | status | bench | stop | uninstall" >&2; exit 2 ;;
esac
