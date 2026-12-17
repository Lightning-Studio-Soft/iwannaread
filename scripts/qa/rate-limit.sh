#!/usr/bin/env bash
# Release QA, the models gate under a rate limit (docs/phase2/release-qa.md
# "The other gates"): the first-run download meets HTTP 429 and the overlay
# says it is waiting; a rate limit that does not end says to start again later.
#
#   nix develop -c scripts/qa/rate-limit.sh <display> <out-dir> [iwannaread]
#
# Hugging Face is made unreachable (HTTPS_PROXY to a closed port), and the
# only mirror (`advanced.model_mirrors`) is scripts/qa/rate-limit-server.py
# serving the main checkout's model cache on 127.0.0.1. Nested sway, no
# network used.
#   1. wait: the mirror answers 429 with Retry-After: 15, then 429 without it,
#      then the files. The notice overlay must say it is waiting, and the
#      download must finish and verify.
#   2. give up: the mirror answers 429 with Retry-After: 3600 every time. The
#      download must stop at once (exit 75) and the overlay must say the
#      server is limiting downloads.
set -uo pipefail
comp=sway
disp=${1:?display}; out=${2:?out dir}
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
app=${3:-$root/.cache/packaging/nix-result/bin/iwannaread}
p=rate-limit
rm -f "$out/$p"-*
main=$(cd "$root" && git rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
cache=${IWR_DEV_MODELS:-$(dirname "${main:-$root/.git}")/.cache/models}
py=$(nix build --builders "" --inputs-from "$root" --no-link --print-out-paths nixpkgs#python3)/bin/python3
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_NO_HOTKEYS=1 IWR_NO_SETUP=1 IWR_NO_TRAY=1
export HTTPS_PROXY=http://127.0.0.1:1 https_proxy=http://127.0.0.1:1 NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
ctl() { "$app" ctl "$@"; }
wait_until() { local n=$1; shift; for _ in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
text_has() { ctl status 2>/dev/null | jq -e --arg t "$1" '.text | contains($t)' >/dev/null; }
srv=; app_pid=
stop_all() { [ -n "$app_pid" ] && kill "$app_pid" 2>/dev/null; ctl quit >/dev/null 2>&1; [ -n "$srv" ] && kill "$srv" 2>/dev/null; }
trap 'stop_all; e2e_cleanup' EXIT

# scenario <name> <server script>: a fresh config and models dir, the server, `run`.
scenario() {
  local name=$1 steps=$2
  export XDG_CONFIG_HOME=$state/$name/config XDG_DATA_HOME=$state/$name/data
  models=$state/$name/models
  rm -rf "$state/$name"; mkdir -p "$XDG_CONFIG_HOME/iwannaread" "$models"
  rm -f "$state/port"
  "$py" -I "$root/scripts/qa/rate-limit-server.py" "$cache" "$state/port" "$out/$p-$name-server.jsonl" "$steps" &
  srv=$!
  wait_until 100 test -s "$state/port"
  printf '[advanced]\nmodel_mirrors = ["http://127.0.0.1:%s"]\n' "$(cat "$state/port")" >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH IWR_MODELS_DIR="$models" \
    "$app" run --translator opus-mt --tm off >"$out/$p-$name-app.stdout" 2>"$out/$p-$name-app.stderr" &
  app_pid=$!
}
finish_scenario() {
  kill "$app_pid" 2>/dev/null; wait "$app_pid" 2>/dev/null; app_pid=
  ctl quit >/dev/null 2>&1; sleep 1
  kill "$srv" 2>/dev/null; wait "$srv" 2>/dev/null; srv=
}

# ---- 1. 429 with Retry-After, 429 without, then the files
t0=$(date +%s.%N)
scenario wait "429:15,429,ok"
check wait_notice_says_the_server_is_busy wait_until 600 text_has "asked us to wait"
sleep 1; move 1275 6
ctl status >"$out/$p-wait-status-waiting.json"
check wait_notice_counts_the_seconds jq -e '.text | test("Trying again in 1[0-9] s")' "$out/$p-wait-status-waiting.json"
shot "$p-01-waiting.png"
dl_done() { grep -q "model(s) installed" "$out/$p-wait-app.stderr" || ! kill -0 "$app_pid" 2>/dev/null; }
wait_until 3000 dl_done
check wait_download_finished grep -q "model(s) installed" "$out/$p-wait-app.stderr"
check wait_honoured_retry_after grep -q "waiting 15 s before trying again" "$out/$p-wait-app.stderr"
# The server saw the 429 with Retry-After, then the next request at least 15 s later.
check wait_gap_at_least_15_s jq -s -e '(.[1].t - .[0].t) >= 15' "$out/$p-wait-server.jsonl"
"$bin/iwr-models" verify ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en --dir "$models" >"$out/$p-wait-verify.txt" 2>&1
check wait_models_verify test $? -eq 0
awk -v a="$t0" -v b="$(date +%s.%N)" 'BEGIN { printf "download took %.1f s\n", b - a }' >>"$out/$p-wait-verify.txt"
finish_scenario

# ---- 2. a rate limit longer than the downloader waits
scenario giveup "429:3600"
check giveup_notice_says_try_later wait_until 900 text_has "limiting downloads right now"
sleep 1; move 1275 6
ctl status >"$out/$p-giveup-status.json"
shot "$p-02-gave-up.png"
wait_until 300 bash -c "! kill -0 $app_pid 2>/dev/null"
check giveup_download_exit_75 grep -q "exit status: 75" "$out/$p-giveup-app.stderr"
check giveup_server_asked_once jq -s -e 'length == 1' "$out/$p-giveup-server.jsonl"
finish_scenario

{ echo "{\"kind\":\"rate-limit\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false),\"loadavg\":\"$(cut -d' ' -f1-3 /proc/loadavg)\",\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
command -v oxipng >/dev/null && oxipng -o 3 --strip safe -q "$out/$p"-*.png 2>/dev/null
mv -f "$out/wl-input.log" "$out/$p-wl-input.log" 2>/dev/null
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
