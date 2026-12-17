#!/usr/bin/env bash
# Two simultaneous translations with 1 and with 2 llama-server slots (Gemma 4 12B,
# port 18482), on this workstation; run from the repo root. The request bodies are
# the app's prompt plus one line (docs/phase2/capture-card.md "Real hardware").
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
gguf=.cache/models/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf
t=${REQUESTS:-scripts/remote/llama-requests}
ask() { curl -s -o /dev/null -w "  req$1 %{time_total}s\n" -H "Content-Type: application/json" --data "@$t/req$1.json" http://127.0.0.1:18482/v1/chat/completions; }
both() { local p=(); for r in "$@"; do ask "$r" & p+=($!); done; wait "${p[@]}"; }
for np in 1 2; do
  nix shell "github:NixOS/nixpkgs/$rev#llama-cpp-vulkan" -c llama-server -m "$gguf" --alias gemma4-12b \
    --host 127.0.0.1 --port 18482 -ngl 999 -c $((4096 * np)) -np $np -fa auto --jinja --swa-full --ctx-checkpoints 0 \
    > .cache/tmp/slots-$np.log 2>&1 &
  srv=$!
  for _ in $(seq 180); do curl -sf http://127.0.0.1:18482/health >/dev/null && break; sleep 1; done
  both 1 2 >/dev/null; both 1 2 >/dev/null   # warm every slot's prompt cache
  echo "== slots $np  load $(cut -d' ' -f1 /proc/loadavg)"
  for _ in 1 2 3; do both 3 4; done
  kill $srv; wait $srv 2>/dev/null
done
