#!/usr/bin/env bash
# Checks a sway-live.sh run: for every phase, Frame::geometry against the
# window's real rectangle (sway's get_tree, and the NCC position of the
# captured frame in a screenshot of its output), the scale against frame
# pixels per logical unit, the fullscreen flag against sway's; and the long
# session's rows against every phase, in order. Writes <out>/results.json.
#   bash docs/verification/phase2/geometry/check.sh <out-dir>
set -uo pipefail
out=${1:?out dir}
jq -s '
  def near(a; b): ((a - b) | fabs) < 0.51;
  def rect_eq(a; b): [range(0; 4)] | all(near(a[.]; b[.]));
  [ .[] | . as $p
    | ($p.geometry.content // null) as $c
    | {
        n, tag, long, output, output_scale, frame_size,
        sway_content, sway_fullscreen,
        ncc: (if $p.ncc then {x: $p.ncc.x, y: $p.ncc.y, score: $p.ncc.ncc, logical: $p.ncc_logical} else null end),
        geometry: {content: $c, logical: $p.geometry.logical, scale: $p.geometry.scale,
                   provider: $p.geometry.provider, output: $p.geometry.output,
                   fullscreen: $p.geometry.fullscreen, age_ms: $p.geometry.age_ms},
        checks: {
          content_matches_sway: ($c != null and rect_eq($c; $p.sway_content)),
          origin_matches_screenshot: (if ($p.ncc.ncc // 0) >= 0.9
            then ($c != null and near($c[0]; $p.ncc_logical[0]) and near($c[1]; $p.ncc_logical[1]))
            elif ($p.ncc_logical_match.score // 0) >= 0.9
            then ($c != null and near($c[0]; $p.ncc_logical_match.origin[0])
                  and near($c[1]; $p.ncc_logical_match.origin[1]))
            else null end),
          screenshot_match: (if ($p.ncc.ncc // 0) >= 0.9 then "plain"
            elif ($p.ncc_logical_match.score // 0) >= 0.9 then "logical" else "none" end),
          scale_is_frame_over_logical: ($c != null
            and near($p.geometry.scale[0] * 100; ($p.frame_size[0] / $p.sway_content[2]) * 100)
            and near($p.geometry.scale[1] * 100; ($p.frame_size[1] / $p.sway_content[3]) * 100)),
          output_matches: ($p.geometry.output == $p.output),
          fullscreen_matches: ($p.geometry.fullscreen == $p.sway_fullscreen),
          # sway-lib.sh phases: Frame::to_logical of a box lands where the
          # box is found in the screenshot (map-check.sh), and the XWayland
          # provider alone agrees with sway for an X11 window.
          to_logical_lands_on_the_box: (if ($p.map_match.score // 0) >= 0.9
            then (near($p.map_match.found[0]; $p.map_match.expected[0])
                  and near($p.map_match.found[1]; $p.map_match.expected[1]))
            elif $p.map_box_logical != null then false else null end),
          provider_output_rect_matches: (if $p.provider_output_rect == null then null else
            rect_eq($p.provider_output_rect; [$p.output_rect | (.x, .y, .width, .height)]) end),
          xwayland_alone_matches_sway: (if $p.xwayland_alone == null then null else
            ($p.xwayland_alone.geometry.global != null
             and rect_eq($p.xwayland_alone.geometry.global; $p.sway_content)
             and $p.xwayland_alone.geometry.fullscreen == $p.sway_fullscreen) end)
        },
        loadavg
      }
    | .pass = ([.checks[] | select(. != null)] | all)
  ]' "$out"/*.phase.json >"$out/phases-checked.json"

if [ ! -f "$out/long.jsonl" ]; then
  # No long session (sway-lib.sh runs): the phases alone.
  jq '{phases: map({n, tag, pass, checks, provider: .geometry.provider}),
    phases_passed: (map(select(.pass)) | length), phases_total: length}' "$out/phases-checked.json" >"$out/results.json"
  jq -c '.phases[] | [.n, .tag, .pass, .provider]' "$out/results.json"
  jq -c '{phases_passed, phases_total}' "$out/results.json"
  exit 0
fi

# The long session: for each phase in order, the first row (after the
# previous match) whose content equals sway's rectangle for that phase.
jq -s --slurpfile phases "$out/phases-checked.json" '
  def near(a; b): ((a - b) | fabs) < 0.51;
  def rect_eq($a; $b): $a != null and ([range(0; 4)] | all(near($a[.]; $b[.])));
  . as $rows
  | reduce ($phases[0][] | select(.long != false)) as $p ({at: 0, found: []};
      ([range(.at; $rows | length) | select(rect_eq($rows[.].geometry.content; $p.sway_content)
          and ($rows[.].geometry.fullscreen == $p.sway_fullscreen))] | first) as $i
      | if $i == null then .found += [{tag: $p.tag, row: null}]
        else .at = $i | .found += [{tag: $p.tag, row: $i, t_ms: $rows[$i].t_ms, seq: $rows[$i].seq,
               size: $rows[$i].size, geometry: $rows[$i].geometry}] end)
  | {rows: ($rows | length),
     rows_without_geometry: ([$rows[] | select(.geometry == null)] | length),
     max_age_ms: ([$rows[] | .geometry.age_ms // empty] | max),
     providers: ([$rows[] | .geometry.provider // "none"] | group_by(.) | map({(.[0]): length}) | add),
     phases_seen_in_order: .found}' "$out/long.jsonl" >"$out/long-checked.json"

jq -n --slurpfile p "$out/phases-checked.json" --slurpfile l "$out/long-checked.json" \
  --slurpfile s "$out/long-summary.json" '{
    phases: ($p[0] | map({n, tag, pass, checks, provider: .geometry.provider})),
    phases_passed: ($p[0] | map(select(.pass)) | length), phases_total: ($p[0] | length),
    long_session: ($l[0] | del(.phases_seen_in_order) + {
      phases_found: ($l[0].phases_seen_in_order | map(select(.row != null)) | length),
      missing: ($l[0].phases_seen_in_order | map(select(.row == null) | .tag)),
      geometry_queries: $s[0].geometry_queries, geometry_error: $s[0].geometry_error,
      frames: $s[0].frames})
  }' >"$out/results.json"
jq -c '.phases[] | [.n, .tag, .pass, .provider]' "$out/results.json"
jq -c '{phases_passed, phases_total, long_session}' "$out/results.json"
