# ✻ phosphor

A good-looking terminal front-end for Claude Code, built with
[ratatui](https://ratatui.rs) and [tachyonfx](https://github.com/junkdog/tachyonfx).

It drives your installed `claude` CLI in headless stream-json mode. It uses your
existing login, tools, permissions, `CLAUDE.md`, MCP servers and settings. Chats
are ordinary Claude Code sessions, so `claude --resume` sees them too.

<p align="center">
  <img src="docs/screenshots/hero.png" alt="phosphor showing a chat with an edit diff, a test run and a markdown table" width="100%">
</p>

## Install

```sh
cargo install --path .
phosphor            # new chat in the current folder
phosphor -c         # continue the latest chat here
phosphor -r <id>    # resume a specific session
phosphor -m claude-opus-5-5 --mode acceptEdits
```

## Features

- Streaming markdown with syntax-highlighted code panels, tables, task lists and quotes
- Tool cards with live spinners, diffs for edits, collapsible output (click or `ctrl+o`) and sub-agent progress
- In-app permission dialogs (allow once / always allow in this project / deny). "Always allow" saves the
  rule Claude Code suggests (e.g. `Bash(cargo build:*)`) to `.claude/settings.local.json`, like Claude Code does
- `/allow cargo build` adds an always-allow rule yourself; `/allow` lists them
- Auto mode (`◈`, via `shift+tab` or `--mode auto`): Claude Code's classifier approves safe actions and only
  asks about risky ones. Your last mode (ask / accept edits / auto) is remembered between runs
- Chat-history sidebar grouped by day (`ctrl+b`), command palette (`ctrl+k`), slash commands with autocomplete
- Model picker (`alt+m`), permission modes (`shift+tab`) and 7 themes (`ctrl+t`, saved between runs)
- Effects: coalescing logo, twinkling starfield, sweep-in messages, flowing gradient border while Claude works,
  shimmering status line, chats that break apart on `/new`, theme-switch wipe, sliding toasts, smooth scrolling
- Message queueing while Claude works, prompt history, `/copy` (OSC 52 clipboard), `/export` to markdown

Drag with the mouse to select chat text; it's copied to the clipboard (OSC 52) when you let go,
and `ctrl+c` copies the selection again. Hold **shift** while dragging to use your terminal's own selection.

Type **@** to mention a file or folder: a fuzzy picker lists the project's files (from `git ls-files`, so
`.gitignore` is respected). Use ↑↓ and tab/enter to pick; picking a folder lets you keep drilling down.

Press **ctrl+v** to paste a screenshot or other image from the clipboard (via `wl-paste` on Wayland or
`xclip` on X11). It's added as an `[Image #n]` tag; delete the tag to drop the image. Pasting or dropping
the path of an image file attaches it too.

When a question or permission prompt opens while the terminal isn't focused, phosphor sends a desktop
notification (freedesktop D-Bus via `gdbus`, falling back to the terminal's OSC 777 notification).

When Claude finishes a plan (`ExitPlanMode`), a plan review dialog shows it as formatted markdown with three
choices: approve and auto-accept edits, approve and ask before each edit, or keep planning (with optional feedback).
The permission mode switches immediately, without restarting the session.

When Claude uses `AskUserQuestion`, phosphor shows a question dialog (single/multi-select, plus a
free-text "Other" answer) and sends your answers back to Claude.

## Tour

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/welcome.png" alt="Welcome screen with the gradient PHOSPHOR logo"></td>
    <td width="50%"><img src="docs/screenshots/palette.png" alt="Command palette filtered to modes and models"></td>
  </tr>
  <tr>
    <td align="center"><sub>Welcome screen, with recent chats and shortcuts</sub></td>
    <td align="center"><sub>Command palette (<code>ctrl+k</code>)</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/permission.png" alt="Permission dialog for a cargo bench command"></td>
    <td width="50%"><img src="docs/screenshots/plan.png" alt="Plan review dialog in the Signal theme"></td>
  </tr>
  <tr>
    <td align="center"><sub>Permission prompt with project-wide "always allow"</sub></td>
    <td align="center"><sub>Plan review when Claude leaves plan mode</sub></td>
  </tr>
</table>

## Themes

Cycle with `ctrl+t`, pick with `/theme`, or let **Auto** follow your system's light/dark setting.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/theme-ember.png" alt="Ember theme"></td>
    <td width="50%"><img src="docs/screenshots/theme-midnight.png" alt="Midnight theme"></td>
  </tr>
  <tr>
    <td align="center"><b>Ember</b></td>
    <td align="center"><b>Midnight</b></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/theme-synthwave.png" alt="Synthwave theme"></td>
    <td><img src="docs/screenshots/theme-forest.png" alt="Forest theme"></td>
  </tr>
  <tr>
    <td align="center"><b>Synthwave</b></td>
    <td align="center"><b>Forest</b></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/theme-paper.png" alt="Paper theme"></td>
    <td><img src="docs/screenshots/theme-daylight.png" alt="Daylight theme"></td>
  </tr>
  <tr>
    <td align="center"><b>Paper</b></td>
    <td align="center"><b>Daylight</b></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><img src="docs/screenshots/theme-signal.png" alt="Signal theme" width="50%"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Signal</b>: hard-edged graphic chrome with decode and glitch effects</td>
  </tr>
</table>

## Projects

Press **alt+p** (or `/project`, or "Open project…" in the palette) to switch projects. The picker lists every
folder you've used Claude Code in, found from `~/.claude/projects`, newest first, with chat counts. Type to
search, or type a path like `~/Repos/new-thing` to open any folder. Switching restarts `claude` in that folder
and loads its chats.

```sh
phosphor -p                  # start in the project picker, from anywhere
phosphor ~/Repos/uvee-ui     # open a project folder directly
```

## Environment

| Variable | Purpose |
|---|---|
| `PHOSPHOR_CLAUDE_BIN` | path to the `claude` binary |
| `PHOSPHOR_NO_PROMPT_TOOL` | disable in-app permission prompts (fall back to permission modes) |
