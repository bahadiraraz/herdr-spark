<h1 align="center">herdr-spark ⚡</h1>

<p align="center"><b>Watch your agents talk.</b> Whenever one agent messages another in <a href="https://herdr.dev">Herdr</a>,<br>
a spark runs through the gaps between the panes and bursts into the receiver.</p>

<p align="center">
  <a href="https://github.com/bahadiraraz/herdr-spark/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/bahadiraraz/herdr-spark/ci.yml?branch=main&label=CI&style=flat&logo=githubactions&logoColor=white"></a>
  <a href="https://github.com/bahadiraraz/herdr-spark/releases"><img alt="Release" src="https://img.shields.io/github/v/release/bahadiraraz/herdr-spark?style=flat&color=0797ff"></a>
  <a href="https://herdr.dev/plugins/"><img alt="Herdr plugin" src="https://img.shields.io/badge/herdr-0.9%2B-0797ff?style=flat"></a>
  <img alt="Rust" src="https://img.shields.io/badge/rust-1.87%2B-orange?style=flat&logo=rust">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux-lightgrey?style=flat">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-0797ff?style=flat"></a>
</p>

<p align="center">
  <img src="docs/demo.gif" alt="Seven Claude Code agents in Herdr message each other; every message runs between the panes as a spark" width="900">
</p>

<p align="center"><sub>Seven real Claude Code agents ship a dark-mode toggle together, messaging each other with plain
<code>herdr agent prompt</code>. Waiting is sped up; every spark plays at real speed.
<a href="docs/demo.mp4">Full-quality video</a>.</sub></p>

## Features

- **Runs through the gaps.** The spark follows the gaps between pane borders, turns at the corners, and leaves the sender from its name tag.
- **Reaches hidden panes too.** A receiver on another tab gets the spark at its tab in the tab bar. One in another workspace gets it at its own row in the sidebar's agent list, or at the workspace's row. The name lights up and cools back down.
- **Works with grouped agent lists.** With [herdr-groups](https://github.com/bahadiraraz/herdr-groups) the spark runs from group to group along the sidebar, row to row.
- **Arrival burst.** A light wave runs around the receiver's border and sparks land on the empty part of its pane. Text on screen is never covered.
- **Works with your agents as they are.** Turn on auto mode once and every plain `herdr agent prompt`, `pane send-text` or `pane run` draws a spark.
- **Leaves nothing behind.** Herdr repaints from its own model afterwards. No flicker, no input to any pane, focus never moves.
- **Settings popup and playground.** Tune speed, length, color, motion and effects live, and preview every change.

## Install

Requires Herdr 0.9 or newer and a Rust toolchain; the plugin builds itself with `cargo` during install.

```sh
herdr plugin install bahadiraraz/herdr-spark
```

Then turn on auto mode, so every message between agents sparks:

```sh
herdr plugin action invoke herdr-spark.enable
```

That's it: your agents keep using `herdr agent prompt` exactly as before.

<details>
<summary>What does auto mode do?</summary>

Herdr has no event for "one agent messaged another", so herdr-spark puts a tiny
`herdr` shell script in a directory that comes before the real `herdr` on your
`PATH`. The script passes every command through unchanged. For message commands
it also starts a spark in the background. If herdr-spark is ever missing, the
script falls straight through to the real `herdr`, so it can't break the
`herdr` command.

- `herdr plugin action invoke herdr-spark.disable` removes it.
- Set `SPARK_OFF=1` to skip it for a single command.
- To choose the directory yourself, run `herdr-spark install-shim <dir>`.

</details>

## Use

| Command | What it does |
|---|---|
| `herdr-spark zap <from> <to>` | draw a spark |
| `herdr-spark send <from> <to> "message"` | draw a spark, then deliver the message |
| `herdr-spark settings` | the settings screen |
| `herdr-spark config [set <key> <value>]` | print or change settings from the shell |
| `herdr-spark playground --setup` | build demo tabs to try everything |

`<from>` and `<to>` are agent names, pane ids (`w1:p3`), `.` for the calling pane,
or `ws:<name>` for a workspace's sidebar row.
Auto mode also puts the `herdr-spark` command on your `PATH`.

## Settings

<p align="center"><img src="docs/settings.png" alt="The herdr-spark settings popup over a tab of agents" width="900"></p>

Open the settings popup from Herdr's actions, or bind a key in `~/.config/herdr/config.toml`:

```toml
[[keys.command]]
key = "prefix+s"
type = "plugin_action"
command = "herdr-spark.settings"
description = "spark settings"
```

Every change is saved right away. Press `p` to preview the spark on the tab
behind the popup. Settings live in Herdr's plugin config directory
(`herdr plugin config-dir herdr-spark`) as a commented `config.toml`. Every key
is optional:

| Key | Default | |
|---|---|---|
| `duration` | `1.0` | duration multiplier (0.5 = twice as fast) |
| `length` | `10` | snake length in cells |
| `head` | `2.0` | length of the white-hot head |
| `lines` | `1` | light one border line of the gap, or `2` for both |
| `burst` | `1.0` | arrival burst multiplier, `0` = off |
| `color` | `cyan` | `cyan` `purple` `gold` `green` `red` `white` |
| `easing` | `ease-in` | `ease-in` `linear` `ease-out` |
| `flicker` | `0.35` | brightness crackle along the snake |
| `icon` | `none` | head icon: `none` `⚡` `●` `◆` `★` `arrow` |
| `exit` / `enter` | `label` | where the spark leaves / enters: `label` `middle` `corner` `nearest` |
| `wave` / `sparks` / `dive` | `true` | arrival effects |
| `border_color` / `focus_color` | Dracula | your theme's pane border colours |
| `separator_color` | Dracula | the line between the sidebar and the panes |
| `background_check` | | agents that run outside Herdr: a command run as `<command> <name>`, exit 0 means it is one |
| `background_workspace` | | the workspace whose sidebar row stands for those agents (name or prefix) |

## Playground

<p align="center"><img src="docs/playground.png" alt="The herdr-spark playground: a control panel next to a grid of panes, with a spark bursting into one" width="900"></p>

```sh
herdr plugin action invoke herdr-spark.playground
```

This builds five demo tabs with different layouts: a grid, side by side, 2×2,
mixed and narrow columns. Each tab has a control panel on the left. Click a pane
to pick the sender, then another to pick the receiver and fire the spark. You
can also fire at random, in a chain, or from every pane at once, and change
any setting live.

## How it works

Herdr's plugin surface can't draw between panes: overlay panes cover the whole tab
and popups open centred. So herdr-spark draws on the terminal of each local Herdr
client:

1. **Route.** `herdr pane layout` gives the pane rectangles. Each split pane has
   its own border, so the visible gap is the boundary between two border cells.
   The spark follows these gaps along the shortest route, with a penalty for
   turns.
2. **Draw.** Each frame writes only the cells that changed. Frames are wrapped in
   save/restore cursor and a synchronized update, and are written to the end even
   if the write is partial. The spark is the border line itself, made heavy
   (`━ ┃ ┏`) and recoloured.
3. **Burst.** Just before the burst, the receiver's visible content is read with
   `herdr pane read --format ansi`. Sparks only land on empty cells, and each
   cell gets its original content back.
4. **Hidden ends.** For a pane on another tab or workspace, the spark runs to
   the tab bar or along the sidebar's separator line instead, and the tab or the
   sidebar row lights up. Their positions follow Herdr's own layout of the tab
   bar and the sidebar.
5. **Clean up.** The client gets `SIGWINCH`, and Herdr repaints everything from
   its own model inside a synchronized update.

## Limitations

- **Local clients only.** SSH and `--remote` clients don't see the spark; the
  message is still delivered.
- **Hidden panes.** A pane on another tab is shown by its tab in the tab bar. A
  pane in another workspace is shown by its agent's row when the agent list is
  sorted by herdr-groups, otherwise by the workspace's row. A tab that has
  scrolled out of the tab bar, or a row below the visible part of the sidebar,
  gets no spark.
- **Layout.** herdr-spark assumes the sidebar is on the left and the tab bar is on
  top. Clients whose size doesn't match the pane area are skipped.
- **Theme.** Border colours default to Dracula; set `border_color` and
  `focus_color` for other themes.

## Building from source

```sh
git clone https://github.com/bahadiraraz/herdr-spark && cd herdr-spark
cargo build --release
herdr plugin link .        # link does not run build commands, so build first
```

## Author

Made by **Bahadır Araz** ([@bahadiraraz](https://github.com/bahadiraraz)).

## License

[MIT](LICENSE)
