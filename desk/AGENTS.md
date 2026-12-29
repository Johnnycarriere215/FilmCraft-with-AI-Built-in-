# FilmCraft Desk — instructions for AI agents

This folder is a headless video studio. You cut video with **FilmCraft** (no window opens) and
make overlays with the **Blood graphics app** (`gfx/blood/`). Everything stays in this folder.

## Where everything goes — read this first

| What | Exact path | Who makes it |
|---|---|---|
| Source media (copies) | `projects/<slug>/media/` | `fc_import` copies it here |
| The edit itself | `projects/<slug>/project.fcproj` | `fc_new_project`, then `fc_commands` only |
| Graphics renders | `projects/<slug>/graphics/` | `fc_gfx_render` |
| Stills you check | `projects/<slug>/previews/` | `fc_frame` |
| **The final video** | **`finished/<name>.mp4`** | **`fc_export`** |

Rules that follow from this table:

1. **Build inside `projects/<slug>/`.** Do not make new top-level folders, and do not put
   project files anywhere else.
2. **The final video goes in `finished/`.** `fc_export` writes there by default. A relative
   `out` name is a name inside `finished/`. Never leave a finished video inside `projects/`.
3. **One project per video.** The slug is the folder name: lowercase, dashes, short.
4. **Never edit `project.fcproj` or `jobs.json` by hand.** Change a project only through
   `fc_commands`.
5. **Never delete or move the user's source files.** `fc_import` copies them into the project.
   The original stays where it was.

## The pipeline, step by step

Do these in order. Each line is one tool call (or `bin/fc` on the command line).

```
1. fc_new_project   {name: "My video", fps: 60, width: 1920, height: 1080}
                    -> projects/my-video/ with media/, graphics/, previews/, project.fcproj

2. fc_import        {project: "my-video", paths: ["/abs/a.mp4", "/abs/music.wav"]}
                    -> copies into projects/my-video/media/, returns item ids

3. fc_commands      {project: "my-video", steps: [{id: "timeline.place", params: {...}}, ...]}
                    -> cuts, trims, transitions, effects, audio; saves the project

4. fc_gfx_render    {project: "my-video", composition: "TitleCard", props: {...}, seconds: 3}
                    -> projects/my-video/graphics/TitleCard-<stamp>.mov

5. fc_import        {project: "my-video", paths: ["<that .mov path>"]}
   fc_commands      {project: "my-video", steps: [{id: "timeline.place",
                       params: {item: <id>, track: "new", seconds: 0.5, audio: false}}]}

6. fc_frame         {project: "my-video", seconds: 2.0}
                    -> projects/my-video/previews/frame-0002.00s.png; open it and look

7. fc_export        {project: "my-video", out: "my-video-1080p.mp4", preset: "YouTube 1080p Full HD"}
                    -> finished/my-video-1080p.mp4; then fc_jobs {project, wait: 60}

8. Tell the user the finished path and the stills you checked.
9. Name your session, then keep the name true. The title is 2 to 5 words on what the video is for,
   never the tool and never "agent work": `bin/fc-status --project <slug> --state working
   --title "Wedding — rough cut" --message "cutting the first pass"`. Change the title when the job
   changes. When you finish: `bin/fc-status --project <slug> --state done --title "Wedding — rough
   cut" --message "finished/<name>.mp4"`. The title is the session's tab in the Agent panel, so two
   sessions of one agent on one project read apart; a run without `--title` keeps the name written
   before.
```

Name the final file `<slug>-<what>.mp4`, for example `future-funk-ii-best-run-1080p.mp4`.
Two videos with the same name overwrite each other, so keep the name specific.

## More than the desk

`tools.json` lists the programs this machine uses beside `bin/fc`: Blender for 3D, a DAW for music,
and the checks. `WORKFLOW.md` says how to add one, what it must keep, and how to test it. Read both
before you use a program that is not `bin/fc`, and change them only when the user asks.

## Two ways in

1. **MCP tools** (preferred). The server is registered in `.mcp.json` as `filmcraft`.
   Tools: `fc_new_project`, `fc_list_projects`, `fc_import`, `fc_commands`, `fc_inspect`,
   `fc_frame`, `fc_export`, `fc_jobs`, `fc_gfx_list`, `fc_gfx_render`, `fc_help`.
   If your client does not load `.mcp.json`, restart it, or use the CLI below.
2. **CLI**: `bin/fc ...` from this folder. It prints JSON. Same 11 actions.
3. **Agent panel in the app**: the header's **Agent** button opens a terminal panel and starts the
   Freebuff CLI in the open project's folder (in this folder when the project is outside it). A
   project folder with no `AGENTS.md` or `CLAUDE.md` gets both when an agent starts there, and both
   say to work in that folder and put the final video in `finished/`. The same rules below apply to
   what it does.
   Each agent runs in a background process, so it keeps working when the FilmCraft window closes.
   The next start lists every session again under its tab. `+ Freebuff`, `+ Claude` and `+ Shell`
   start more sessions; `Stop` ends one; `Remove` ends it and deletes its log. Every tab names the
   project folder and marks your report: ● working, ✓ done, ✖ failed. `▾` folds the panel to its
   tab; a click on the tab opens it again with every session as it was. A session starts in the
   open project's folder, so `opencode`, `codex` or another agent runs there at once. The folders are
   `<data folder>/agent-sessions/`, each with `meta`, `out.log` and `status`. A finished session
   older than a day is deleted when the app starts; a session that runs now is never deleted.
   `+ Shell` runs your own shell (fish, bash) and shows its prompt like a terminal does.

Check the toolchain once: `bin/fc doctor`.

## Open the edit in FilmCraft

When I ask you to open the project in the app, save it and run one call:

```json
{"id":"file.open","params":{"path":"/abs/path/projects/my-video/project.fcproj"}}
```

Send it through FilmCraft's `filmcraft` MCP server (`command_run`) or the CLI on the window's
control port. The window shows the project at once, with no dialog. `file.open` keeps unsaved
changes as a snapshot unless the call passes `"force":true`.

`bin/fc` works headless, so it does not open the window. With no link to the window, open the
file with the desktop (`xdg-open project.fcproj`, or `open` / `start`): FilmCraft's entry takes a
project path.

## Audio

Mix the sound with `bin/fc-mix`: it tags the dialogue, matches its loudness, sets the music bed
level and ducks the music under the dialogue. It prints what it changed.

```sh
bin/fc-mix --project my-video                        # dialogue A1, music A2, bed -20 dB, duck 9 dB
bin/fc-mix --project my-video --music-db -22 --duck 12 --measure
bin/fc-mix --project my-video --dry-run              # show the steps, change nothing
```

Read `docs/AUDIO.md` before you touch levels: it has the track model, the fader and ducking
commands, the level targets that work, and the ffmpeg checks that prove the mix. Never say a mix is
right without a measurement.

`bin/fc-music` adds a music bed in one step: it takes the track, imports it, places it on A1, sets
its level and fades it out.

For promo videos, `bin/fc-sound` adds synced sound effects to a music track, ducks the music around
hits and writes a mastered WAV (-14 LUFS, -1 dBTP, 48 kHz 24-bit). Write the cues in
`gfx/cues/<name>.json`; use the WAV with `filmcraft-gfx render ... --audio=`. See `gfx/README.md`.

```sh
bin/fc-music --project my-video --url https://audio.ngfiles.com/1061000/1061656_cYsmix---Freya.mp3 --db -18 --fade 2
bin/fc-music --project my-video --file /abs/music.mp3 --db -20 --fade 3 --start 1.5
```

A Newgrounds track page (`newgrounds.com/audio/listen/<id>`) blocks scripts, so take the audio
address instead: open the page, right-click the player, Copy audio address (it starts with
`https://audio.ngfiles.com/` and ends in `.mp3`), and pass that. The Download button saves the
file for `--file`. Say which track is used in the final summary.

## Sound: the default mix

One command mixes a whole project. It tags the dialogue, matches it to −16 LUFS, sets the music
bed and ducks the bed under the dialogue:

```sh
bin/fc-mix --project <slug> --measure      # --music-db -20, --dialogue-target -16, --duck 9
```

Levels that work (measured; `docs/AUDIO.md` has the tests):

| What | Target |
|---|---|
| Dialogue | −16 LUFS, peaks under −3 dBFS |
| Music under dialogue | about −29 dB: bed at −20 dB plus a 9 dB duck |
| Master for the web | −14 LUFS, true peak ≤ −1 dBTP |
| Broadcast | −23 LUFS (EBU R128) |

Rules that stop the usual mistakes:

- `ducking.fadeS` is **seconds** (`0.2`, not `200`).
- Clip gain and the volume lane stack: a −20 dB bed with a −9 dB duck plays at −29 dB.
- Only typed clips duck: tag the dialogue `dialogue` and the bed `music` first.
- A clip's sound is linked to its picture; place the picture and the sound follows.
- Never say the mix is right without `--measure`: a loud clip clips and sounds broken.
- The music ends on a fade (2 s is safe) and never covers a spoken word.

## The app you are editing for

The FilmCraft window shows the same project the desk edits: Project (bins and items), Source and
Program monitors, Effect Controls, the Timeline and the Audio Meter.

- A project is one `.fcproj` file and its media. `fc_commands` saves it after every run; never
  edit it by hand. `edit.undo` takes back the last step.
- An item lives in a bin. A clip is an item placed on a track: `V1`, `V2` … are picture tracks and a
  higher number sits above a lower one, so an overlay goes on `"new"` (a fresh track above the top).
  `A1`, `A2` … are sound tracks: dialogue on `A1`, the music bed on `A2`.
- The open project shows in the app at once with `file.open` (see below). `fc_frame` gives you a
  still; the app gives the user the same frame in the Program monitor.
- `docs/agents.md` in the FilmCraft checkout tells you how to drive the window itself: control
  channel, screenshots, clicks, and the full command list.

## A finished video has

- a first shot in the first second that shows what the video is about;
- no dead air: short gaps only where they are meant;
- cuts on movement or on the beat, not on every boundary the import gave you;
- a title in the first 3 seconds, and an end card with the point or the next step;
- the sound mixed as above, music faded out, nothing clipping;
- captions when there is speech (`docs/RECIPES.md`, Recipe 11);
- a clean head and tail: no black frames, no stray frames at either end;
- the asked-for export preset, with `ffprobe` confirming the length, size and codecs;
- a still you looked at with your own eyes, and the finished path told to the user.

## Editing rules

- **Commands are atomic.** `fc_commands` runs your steps in order and saves. If one step fails,
  nothing is saved and you get the failing step and its error. Fix it and run again.
- **Ids come from the last call.** `fc_import` returns `items`; `timeline.place` returns
  `clips`. Read the JSON, then use those numbers. Ids change after every import and edit.
- **Look at your work.** After a visible change, call `fc_frame` and open the PNG. Then export.
- **Different projects run in parallel.** The same project is serialized by a lock, so never
  wait between two calls to the same project.

## Placing clips (the one thing to get right)

`timeline.place` takes `item` (the id `fc_import` returned), `track` (`"V1"`, `"A1"`,
`"new"` for a fresh video track above the top one) and the start time as a **top-level key**:

```json
{"item": 8, "track": "V1", "seconds": 0}
{"item": 9, "track": "V1", "seconds": 4, "duration": 2.5}
{"item": 8, "track": "V1", "seconds": 0, "sourceIn": {"seconds": 1}, "duration": {"seconds": 3}}
```

Do not nest it as `{"time": {"seconds": 0}}`; that is not a parameter. Times are seconds, or
ticks (254016000000 per second). Tracks are `V1..Vn` and `A1..An`.

## Engine commands

748 commands exist. Search them with `fc_help {query: "fade"}` and describe one with
`fc_help {command: "effects.apply"}`. Read these before a complex edit:

- `docs/FILMCRAFT_COMMANDS.md` — commands by task, with real params and what was tested.
- `docs/RECIPES.md` — complete JSONL recipes: rough cut, trim, split, dissolve, title overlay,
  music with fade, color grade, markers, YouTube export.

Useful ids: `timeline.place`, `timeline.razor`, `timeline.trim`, `sequence.addEdit`,
`sequence.applyVideoTransition`, `sequence.applyAudioTransition`, `effects.apply`,
`effects.setParam`, `clip.audioGain`, `markers.add`, `sequence.inspect`, `project.inspect`.

## Graphics (Blood)

`fc_gfx_list` shows the templates and their props. All render with a transparent background.

| Composition | Use it for | Main props |
|---|---|---|
| `TitleCard` | opening or chapter title | `headline`, `subline`, `accentColor` |
| `LowerThird` | name and role | `name`, `role`, `panel` |
| `EndCard` | closing card | `headline`, `small` |
| `Callout` | point at something | `label`, `x`, `y` (percent) |
| `Caption` | one subtitle line | `text`, `highlightWord`, `y` |
| `Countdown` | 3-2-1 | `from`, `label` |
| `ArcadeTag` | small corner label, game HUD look | `text`, `subtext`, `x`, `y`, `size` |
| `BloodHero` | Blood language promo, site style | none (uses `durationInFrames`, `fps`) |
| `BloodFast` | Blood speed numbers board | none |
| `BloodInstall` | Blood terminal install card | none |
| `DeskStudio` | FilmCraft Desk promo, 12 s | none; props can add `supersample`, `finish`, `grain`, `vignette` |
| `DeskGfx` | FilmCraft GFX promo, 8 s | same |
| `DeskVertical` | FilmCraft Desk vertical short, 8 s, 1080x1920 | same |
| `DeskFilm` | FilmCraft Desk promo, cutting-room look, 12 s | none; add `supersample` for 2x |
| `DeskFilmVertical` | FilmCraft Desk vertical short, cutting-room look, 8 s, 1080x1920 | same |

`ArcadeTag` is the plain one: monospace, uppercase, hard shadow, no panel and no bounce. Use it
when a big centered card would look too generic. Keep it out of the game's own HUD corners:
`y: 72` sits in the clear band above the bottom edge.

`fc_gfx_render` writes ProRes 4444 with alpha into `projects/<slug>/graphics/`, at the project's
frame size and rate unless you pass `width`, `height`, `fps`. Pass `alpha: false` for an opaque
H.264 MP4. Then `fc_import` the path and place it on `"new"` (a track above the picture).

The graphics app is in `gfx/blood/` (Blood, with the `motion` package for springs). To add a
graphic, add a `.blood` composition in `gfx/blood/comps.blood`, add it to the dispatch in
`gfx/blood/main.blood`, rebuild with `blood build -o filmcraft-gfx`, and add it to
`gfx/compositions.json` so `fc_gfx_list` sees it.

## Export

`fc_export` runs in the background and writes to `finished/`. Poll `fc_jobs` for the result path
and byte size. Presets include `YouTube 1080p Full HD`, `TikTok 1080x1920`,
`High Quality 1080p HD`. Use `start` and `end` (seconds) for a preview clip. `ffprobe` is
installed if you need to confirm duration and codecs.

## When something fails

- `unknown project` → `fc_new_project` first, or `fc_list_projects` for the exact slug.
- A command failed → read the error, `fc_inspect {what: "sequence"}` to see the real ids and
  clip numbers, then retry.
- Placeholder frames in the export → the media file moved or was deleted. Re-import it.

## Promo polish pass

For promo and social videos, use the "cutting room" house style (full detail in `gfx/README.md`):

- Write the composition in `gfx/blood/comps.blood` and register it in `main.blood`,
  `gfx/compositions.json`, `gfx/README.md` and this file.
- Light ground `#E7E6E1`, surface `#FBFAF7`, ink `#181817`, secondary `#5F5C56`, one cobalt accent
  `#1F3FCB`. Flat panels and hairlines only: no grain, vignette, glow, gradients or pills.
- Fonts: `FAM_PAL` (P052) for statements, `FAM_HELV` (Nimbus Sans) for UI, `FAM_COUR`
  (Nimbus Mono PS) for commands. Do not use Syne, Instrument Serif, Gloock, Anton or IBM Plex Mono.
- Sentence-case copy, no all-caps eyebrows, no single highlighted word. Show the real product and
  real commands from this repo.
- Sound: write a cue sheet in `gfx/cues/`, render it with `bin/fc-sound` (-14 LUFS, -1 dBTP), and
  sync each cue to the motion. Pass the mastered WAV with `--audio=`.
- Render with `"supersample":2` only (no `"finish"`). Check stills at key frames, `ffprobe` the
  final file, and view one decoded frame.
