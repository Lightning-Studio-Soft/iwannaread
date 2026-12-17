# For each change of scene in a frames log (IWR_FRAMES_LOG; a scene is a
# file name without its "-N.jpg" variant), how long the old translations
# stayed on screen, from the pipeline log: `first_ms` until the first of the
# shown blocks went (`blocks_gone`, or new blocks), `all_ms` until every one
# of them had. Input: --slurpfile f FRAMES --slurpfile p PIPELINE.
[$f[] | select(.event == "frames_scene") | . + {scene: (.file | sub("-[0-9]+\\.(jpg|png)$"; ""))}]
| [foreach .[] as $e ({prev: null, out: null};
    .out = (if .prev != null and .prev != $e.scene then $e else null end) | .prev = $e.scene;
    .out)] | map(select(. != null)) as $changes
| [$p[] | select(.event == "blocks_gone" or .event == "blocks_sent")] as $acts
| def ms($a; $c): if $a then (($a.t_ns - $c.mono_ns) / 1e6 | round) else null end;
  [$changes[] | . as $c
   # The blocks on screen when the picture changed.
   | ([$acts[] | select(.event == "blocks_sent" and .t_ns <= $c.mono_ns)] | last) as $shown
   | [$acts[] | select(.t_ns > $c.mono_ns)] as $after
   | ($after | first) as $first
   # The first moment none of them is left: new blocks, or the last of them
   # reported gone.
   | ([foreach $after[] as $a ({gone: [], done: null};
        if .done then . else
          (if $a.event == "blocks_sent" then .done = $a
           elif $a.generation == $shown.generation then
             .gone = ((.gone + $a.indices) | unique)
             | (if (.gone | length) >= $shown.blocks then .done = $a else . end)
           else . end)
        end; .done)] | map(select(. != null)) | first) as $all
   | {scene: $c.scene, by: ($first.event // null), first_ms: ms($first; $c),
      all_by: ($all.event // null), all_ms: ms($all; $c)}]
