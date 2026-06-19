# nom-gui

A native window for watching `nix build` — [nix-output-monitor](https://github.com/maralorn/nix-output-monitor) reimagined as a real GUI instead of a TUI.

`nom` is great, but as a terminal UI it has two pain points this tool fixes:

- the dependency **tree gets clipped** by the terminal height, and
- **parallel build output interleaves** into one scrolling mess.

`nom-gui` runs `nix build` with its machine-readable `--log-format internal-json`
stream (the same protocol `nom` consumes), and renders it in a resizable,
zoomable window:

- a **build tree** down the left that shows *every* node and scrolls/zooms freely
  (no terminal-height limit),
- a **fixed grid of log panes** — one per concurrent job (derived from
  `max-jobs`). Each running build is pinned to its own pane, so outputs never
  interleave. When a build finishes, **its pane empties** and the slot is reused
  by the next build. The window count never changes.
- a **nom-style status line**:
  `┗━ ∑ ⏵ 1 │ ✔ 0 │ ✖ 0 │ ⏸ 197 │ ⏱ 14m24s`
  (running │ done │ failed │ waiting │ elapsed).

Huge build output stays cheap: each pane keeps a bounded ring buffer and the log
view is **virtualised** (only on-screen rows are laid out), so a builder emitting
hundreds of thousands of lines doesn't bog down the UI.

## Usage

```sh
nix run github:gen740/nom-gui#nom-gui -- build .
# or, in this repo:
nix run .#nom-gui -- build .
```

The first argument is the nix subcommand (normally `build`); everything after it
is forwarded verbatim to `nix`. `nom-gui` appends
`--log-format internal-json -L` itself.

```sh
nom-gui build .#hello
nom-gui build .#myapp -j8           # -j / --max-jobs sets the pane count
nom-gui build ./flake#pkg --rebuild
```

### Controls

- **Ctrl/Cmd + scroll** — zoom the whole UI in/out.
- **Ctrl/Cmd + `+` / `-` / `0`** — zoom in / out / reset (egui built-in).
- Drag the divider between the tree and the panes to resize.

## Build from source

```sh
nix develop          # cargo, rustc, and the GL/Wayland/X11 deps
cargo build --release
./target/release/nom-gui build .
```

## How it works

```
nix build … --log-format internal-json -L
        │  (stderr: one `@nix {…}` JSON event per line)
        ▼
  reader thread  ──mpsc──▶  egui UI thread
   parse events             apply to Model, repaint
```

- `src/nix_log.rs` — parses the `@nix …` event stream (`start` / `stop` /
  `result` / `msg`). Build activities are `type 105`; build log lines are
  `result type 101`; the expected-build count comes from `result type 106`.
- `src/model.rs` — the live `Model`: builds keyed by activity id, fixed display
  slots, status counts, bounded per-build log buffers.
- `src/app.rs` — the egui layout: tree, pane grid, status line.
- `src/main.rs` — CLI parsing, `max-jobs` detection, and the nix subprocess.

## Platform support

Linux and macOS. The flake declares the GL / Wayland / X11 runtime libraries on
Linux and wraps the binary so they're found; macOS uses the system frameworks.

## Status / roadmap

v1 focuses on the layout and live data path. The tree currently shows a flat,
ordered list of build nodes (zoomable, never clipped). Planned: true parent/child
nesting and collapsing, download/copy activities in the tree, and click-to-pin a
tree node into a pane.
