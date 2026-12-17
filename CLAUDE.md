@AGENTS.md

## Notes for Claude Code

- `AGENTS.md` above and `agent-notes/` are the source of truth. Put what you learn in the area's note (AGENTS.md "Keeping these notes useful"); only Claude-Code-specific notes go here.
- Inspect every screenshot with the Read tool before describing what it shows.
- When running subagents in parallel, give each its own directory (`spikes/<name>`, `tools/<name>`) and its own Xvfb display number and runtime dir, so they never share a compositor, a socket or a `Cargo.lock`.
- Long builds: run them through `nix develop -c` with a generous timeout. The first build of the iced forks takes several minutes.
- In a worktree-isolated agent, the Bash guard refuses commands it cannot prove stay in the worktree: `env -u …`, `nix eval`, `$(…)` or variables in a command's arguments, `git` inside compound commands, heredocs. Put such steps in a script file and run `bash <script>` with absolute paths.
