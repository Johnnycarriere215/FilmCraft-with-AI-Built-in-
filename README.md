<p align="center">
  <img src="assets/app-icon/filmcraft-logo-1024.png" width="144" height="144" alt="FilmCraft logo: a white F with an orange play triangle, on a black tile">
</p>

<h1 align="center">FilmCraft with AI built in</h1>

<p align="center">
  <b>A professional video editor in pure Rust, with AI agents that work inside it.</b><br>
  Editing, colour, audio mixing and effects on macOS, Windows and Linux.
</p>

<p align="center">
  <img alt="macOS, Windows, Linux" src="https://img.shields.io/badge/runs%20on-macOS%20%7C%20Windows%20%7C%20Linux-8b5cf6?style=flat-square">
  <img alt="Pure Rust" src="https://img.shields.io/badge/pure-Rust-6a3fd6?style=flat-square&logo=rust&logoColor=white">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-8b5cf6?style=flat-square">
</p>

---

## Install on macOS

One line, in Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
```

It needs nothing installed first: it finds curl, wget or python3, and uses the tools every Mac
ships with. It downloads the newest release, puts **FilmCraft.app** into `/Applications` (or
`~/Applications` when that folder is not writable), clears the macOS download mark and opens the
app. The same app runs on Apple silicon and on Intel Macs. If the newest release has no Mac disk
image yet, it tries the newest releases that have one. Run the same line again to update.

On Linux the same command runs the Linux installer below (x86_64, no admin rights needed).

If macOS still blocks a downloaded app, open **System Settings > Privacy & Security** and click
**Open Anyway**, or in Terminal run `xattr -cr /Applications/FilmCraft.app`.

To install a named version:

```sh
FILMCRAFT_VERSION=1.0.4 curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
```

You can also open the [releases page](https://github.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/releases),
download `FilmCraft.dmg`, open it and drag FilmCraft into Applications.

## Install on Linux

One line, in Terminal (x86_64):

```sh
curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install-linux.sh | sh
```

It needs only what a Linux desktop has (`curl` or `wget`, `tar`, `bash`). No sudo: FilmCraft goes
into `~/.local`, with its app menu entry and icon. Run the same line again to update. Set
`FILMCRAFT_PREFIX=/usr/local` with `sudo` to install for all users. The macOS command above also
works here. If the newest release has no Linux package yet, the installer tries the newest releases
that have one.

You can also download `filmcraft-0.21.1-linux-x86_64.AppImage` (make it executable and run it) or
`filmcraft-0.21.1-linux-x86_64.tar.gz` (unpack it and run `bin/filmcraft`) from the
[releases page](https://github.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/releases).

**Windows:** build from source (below). The macOS build is signed ad hoc, not notarized by Apple.

## What it does

- **Editing.** A timeline with ripple, rolling, slip, slide and rate-stretch tools, three-point
  editing, multicam, nested sequences, proxies, and the industry-standard keyboard preset as the
  default.
- **Colour.** Colour management (SDR and HDR), LUTs, looks, curves, colour wheels, HSL secondaries
  and vignettes.
- **Audio.** A mixer with panning, a large library of audio effects, EQ, dynamics, gates, several
  reverbs, denoise and speech enhancement; narration from a script; voice-over recording.
- **Text and graphics.** Titles, captions from speech, graphic templates, masks and keyframes.
- **Media.** Import of most camera and phone files, the Media Browser, music from the Internet
  Archive, bins, metadata and relinking.
- **Agents.** An Agent panel that runs coding agents next to the timeline, and a command line and
  MCP server that let an agent drive the editor.

## AI built in

**The Agent panel** (header ▸ Agent) starts Freebuff, Claude Code or your shell inside a session of
its own, so a long job keeps running when you close the window, and the next start finds it again.

- A session that stops answering its keys is marked **not responding** in its tab, and
  **Force Remove** ends it at once, with the program inside it.
- Keys never hold the window: a program that stopped reading its input cannot freeze the editor.

**Audio effects in one call**, for agents and for you:

```
audioFx.list                      every audio effect, its parameters and its presets
audioFx.eq        {clip, low, mid, high, preset}
audioFx.reverb    {clip, space, mix}
audioFx.gate      {clip, threshold}
audioFx.compress  {clip, threshold, ratio}
audioFx.add       {clip, effect, params}
```

Reverb spaces: `small-room`, `medium-room`, `large-hall`, `cathedral`, `plate`, `ambience`,
`vocal-booth`. EQ presets: `dialogue`, `podcast`, `music`, `warm`, `bright`, `flat`.

**Colour in three calls:**

```
color.controls                    the sliders an agent may set, with their ranges
color.adjust {clip, exposure, contrast, saturation, temperature, ...}
color.filter {clip, name, strength}
```

Filters: monochrome, teal and orange, warm film, cool blue, bleach bypass, faded matte, golden
hour, night.

Every one of these is an ordinary editor command. The GUI, the command line and an AI agent use the
same call, so anything an agent does, you can do, and anything you do, an agent can repeat.

- Command line: `filmcraft-cli --help`, and `filmcraft-cli mcp` for an MCP client.
- Control protocol: [docs/control-protocol.md](docs/control-protocol.md).
- Agent guide: [docs/agents.md](docs/agents.md).

## Build from source

You need Rust 1.95 or newer, and the usual system libraries for egui (on Linux: X11 or Wayland
development packages, ALSA, and a C compiler).

```sh
git clone https://github.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-.git
cd FilmCraft-with-AI-Built-in-
cargo build --release -p filmcraft
./target/release/filmcraft --demo      # the demo project, no files needed
```

Useful options:

```sh
./target/release/filmcraft --empty               # the editor with an empty project
./target/release/filmcraft --control 9886        # with the control server, for scripts and agents
./target/release/filmcraft a.mp4 b.wav           # import media, or open a .fcproj
cargo run --release -p filmcraft-cli -- commands  # every command the editor knows
cargo run --release -p filmcraft-cli -- mcp --demo  # MCP server on stdio, headless
```

Checks: `cargo xtask ci` runs formatting, clippy, the tests, the layering check, the asset check and
the web build.

## Where things are

| Path | What |
|---|---|
| `apps/filmcraft` | the desktop app |
| `apps/filmcraft-cli` | the command line and the MCP server |
| `apps/filmcraft-web` | the browser build |
| `crates/ui-egui` | the panels, dialogs, the dock area and the Agent panel |
| `crates/engine` | the commands: editing, colour, audio, export |
| `crates/project` | the project file and the effect catalogue |
| `docs/` | architecture, control protocol, agent guide, testing |

## Credits and licence

FilmCraft is built by the ArtCraft team and its contributors, and this repository keeps that work
with AI features added. Image, audio and video codecs, containers and interchange formats come from
[storytold/craft-libs](https://github.com/storytold/craft-libs). The interface is drawn with
[egui](https://github.com/emilk/egui).

Code is MIT OR Apache-2.0, at your choice. Every asset is attributed in
[ATTRIBUTION.md](ATTRIBUTION.md).
