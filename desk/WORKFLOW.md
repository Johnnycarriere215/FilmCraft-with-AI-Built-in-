# Changing the workflow

The desk cuts video with `bin/fc`. Other programs on this machine can feed it: Blender for 3D, a DAW
for music, a renderer, a caption tool. This page says how an agent adds one, so the studio stays
reliable while it grows.

## The contract

Every tool the workflow uses must keep these rules. A tool that breaks one does not go in.

1. **Output stays in the project.** Write frames, movies and audio into
   `projects/<slug>/graphics/`, `media/` or a subfolder you make there.
2. **FilmCraft takes the result, not the tool.** Import with `bin/fc import`, place with
   `timeline.place`. Never edit `project.fcproj` by hand.
3. **The final video is still `finished/`.** Only `bin/fc export` writes there.
4. **The desk keeps working.** Do not change `bin/fc`, `automation/` or `docs/` unless the user asks
   for that; add a tool beside them instead.
5. **Ask before you replace a working step.** A new tool that does what `bin/fc gfx render` already
   does needs a reason and a check.

## Add a tool

1. Read `tools.json`. If the tool is there with `"enabled": false`, it is not set up yet.
2. Find the tool's own way to run without a window: `blender --background`, `reaper -renderproject`,
   `ffmpeg -i`, a command line render. A window is not part of a workflow an agent runs.
3. Make one small test: render two seconds or one still, into the project folder.
4. Import the result and look at it: `bin/fc import`, `timeline.place`, then `bin/fc frame` and open
   the PNG. See it with your own eyes before you build on it.
5. Write the tool into `tools.json`: `command` with real flags, `when`, `outputs`, `notes`, and
   `"enabled": true`. Say in your report what you added and what you tested.

## Blender

Render, then import. Frames keep the longest quality, a movie keeps the shortest workflow.

```sh
blender -b scene.blend -o //../projects/<slug>/graphics/blender_#### -F PNG -a
bin/fc import <slug> projects/<slug>/graphics/blender_0000.png      # goes in as a sequence
```

- Set the frame size and rate to the project's before the render: 1920×1080 at 30 or 60 fps is
  usual here. Mismatched frames look soft and drift against the sound.
- 3D titles with alpha: render PNG with RGBA or a movie with alpha, then place it on `"new"` above
  the picture, `audio:false`.
- If the render has motion blur or a camera move, check three frames: start, middle, end.

## A DAW

Render stems, not a full mix, when the dialogue still has to sit on top.

```sh
# your DAW's own command; render each stem to WAV at 48 kHz
bin/fc import <slug> <stem>.wav
```

- Place dialogue on `A1`, music on `A2`, effects on `A3`: `bin/fc-mix` expects that order.
- Set the bed and the duck in the edit, not in the DAW: `bin/fc-mix --project <slug> --music-db -20 --duck 9 --measure`.
  `docs/AUDIO.md` has the targets and the traps.
- A stem that already carries its own ducking still needs the levels checked; measure, do not guess.

## When the machine does not have the tool

Say so plainly and use the built-in way: `bin/fc gfx render` for graphics, `ffmpeg` for sound work,
`bin/fc` for the cut. Leave the entry `"enabled": false` and say what to install.

## Recording the change

- `tools.json` for the machine.
- The project's `notes.md` when the tool shaped this video: what rendered it, with which flags.
- Your report to the user: the tool, the one test, and what could go wrong next time.
