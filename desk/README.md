# The FilmCraft desk

A studio an agent can run: cut video with FilmCraft headless, mix the sound, render graphics and
drop the finished file in one folder. It is the tool set this repository's agents use, kept here so
a studio can be set up anywhere from the repo and so the editing knowledge ships with FilmCraft.

## Install the FilmCraft app

On macOS, one line in Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install.sh | sh
```

It needs only the tools every Mac has. It puts FilmCraft in `/Applications` and opens it. Run the
same line again to update. If macOS blocks the app, open System Settings > Privacy & Security and
click Open Anyway.

On Linux (x86_64), one line in Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/main/install-linux.sh | sh
```

It needs no sudo and puts FilmCraft in `~/.local`, with its app menu entry. Run the same line again
to update.

You can also download the AppImage or the tar.gz from the
[releases page](https://github.com/Johnnycarriere215/FilmCraft-with-AI-Built-in-/releases).

## What is here

| Path | What it is |
|---|---|
| `AGENTS.md` | The rules an agent reads first: where files go, the pipeline, the sound, what a finished video has. |
| `WORKFLOW.md` | How to change the workflow on this machine: Blender, a DAW, another renderer, without breaking the desk. |
| `tools.json` | The tools this machine has, and what each one is for. An agent edits this when you ask for a new tool. |
| `docs/FILMCRAFT_COMMANDS.md` | The engine commands by task, with real parameters. |
| `docs/RECIPES.md` | End-to-end recipes: rough cut, trim, dissolve, title overlay, music, grade, captions, export. |
| `docs/AUDIO.md` | The sound model, the levels that work and the checks that prove a mix. |
| `bin/fc` | The command line: new project, import, commands, stills, export, jobs, graphics. |
| `bin/fc-mix` | One command that tags the dialogue, matches it, sets the music bed and ducks it. |
| `bin/fc-music` | Adds one music bed: import, place, level, fade. |
| `bin/fc-status` | Names the session (`--title`) and writes the project's state on its tab in the Agent panel. |
| `bin/fc-sound` | Sound pass for promos: synced synthesized cues over music, music ducking and a -14 LUFS master. |
| `automation/` | The Python behind those commands. |

## Set up a studio

1. Copy this folder's contents into an empty studio folder, for example `~/Filmcraft-Editing`.
2. Make the commands runnable: `chmod +x bin/fc bin/fc-mix bin/fc-music bin/fc-status bin/fc-sound`.
3. Check the machine: `bin/fc doctor`. It needs `filmcraft-cli` (a FilmCraft build or a release)
   and `ffmpeg`/`ffprobe`.
4. Make the folders the rules name: `projects/`, `finished/`, `gfx/` (graphics are rendered by the
   Blood app in `gfx/blood/`), `docs/`, `bin/`, `automation/`.
5. Try it: `bin/fc new --name "Test"`, `bin/fc ls`.

The desktop app reads the same project: open `projects/<slug>/project.fcproj` in FilmCraft whenever
you want to look at or edit the cut by hand. Say `file.open` to an agent and it shows the project in
the running window.

## Keeping it in sync

The live studio is the source of truth while you work in it. Copy a file back here when it changes,
so the next studio starts from the same rules:

```sh
cp ~/Filmcraft-Editing/AGENTS.md ~/Filmcraft-Editing/docs/*.md filmcraft/desk/  # adjust paths
cp ~/Filmcraft-Editing/automation/*.py filmcraft/desk/automation/
```

Nothing in this folder changes how FilmCraft itself works: it drives FilmCraft through
`filmcraft-cli` and its MCP server.
