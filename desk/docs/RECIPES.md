# FilmCraft recipes for agents

Task-level recipes for the headless CLI in this folder, for FilmCraft 0.21.1. Every command id and
param exists in this build (checked with `describe`); the parts marked *Verified* were also run.
The last section says what was not. See `docs/FILMCRAFT_COMMANDS.md` for the wider command list.

```sh
cd /home/johnny/Filmcraft-Editing
FC=./.tools/bin/filmcraft-cli
```

Two rules that prevent most mistakes:

1. **Ids come from the last run.** `file.import` returns `items`; `timeline.place` returns `clips`.
   Read the JSON output, then use those numbers in the next script. Ids are per project file and
   stay valid across saves, but never guess them.
2. **Save with `--save`.** Without it a `run` changes nothing on disk.

Make a project once, then keep editing the same file:

```sh
$FC exec file.newProject name="My Film" --save-as /home/johnny/Filmcraft-Editing/projects/my-film/my-film.fcproj
```

---

## Recipe 0 — new project with a sequence

```sh
cat > /tmp/setup.jsonl <<'EOF'
{"id":"file.newSequence","params":{"name":"Main","fps":30,"width":1920,"height":1080}}
{"id":"file.import","params":{"paths":["/abs/a.mov","/abs/b.mov","/abs/music.wav"]}}
EOF
$FC --project /abs/p.fcproj --save run /tmp/setup.jsonl
```

Expected:

```json
{"line":1,"id":"file.newSequence","ok":true,"result":{"sequence":7}}
{"line":2,"id":"file.import","ok":true,"result":{"errors":[],"items":[8,9,10]}}
```

`items` follows the order of `paths`. Write those ids down; the recipes below call them `A`, `B`,
`MUSIC`.

---

## Recipe 1 — rough cut from N clips, back to back

`timeline.place` with `items` lays clips out in order in one undo step, but you must give the start
time. Use one line per clip to control the order and read each returned clip id.

```jsonl
{"id":"timeline.place","params":{"item":8,"track":"V1","seconds":0}}
{"id":"timeline.place","params":{"item":9,"track":"V1","seconds":4.0}}
{"id":"timeline.place","params":{"item":10,"track":"V1","seconds":7.5}}
```

`seconds` for each clip is the running total of the clips before it. Get exact durations from the
import result or from `inspect project` (`duration` is ticks; divide by 254016000000).

```sh
# durations of every item, in seconds, ready to add up
$FC --project /abs/p.fcproj inspect project |
  python3 -c 'import sys,json; [print(i["item"], i["name"], round(i["duration"]/254016000000,3)) for i in json.load(sys.stdin)["root"]["children"]]'
```

Shell call:

```sh
$FC --project /abs/p.fcproj --save run /tmp/roughcut.jsonl
```

Expected per line: `{"ok":true,"result":{"clips":[11,12]}}` — picture clip plus its linked audio.

Verify: `$FC --project /abs/p.fcproj inspect sequence` shows the clips at the times you asked for and
`durationFrames` covers the last clip's end.

---

## Recipe 2 — trim a clip's head or tail

```jsonl
{"id":"timeline.trim","params":{"clip":11,"edge":"in","mode":"regular","deltaFrames":15}}
{"id":"timeline.trim","params":{"clip":11,"edge":"out","mode":"regular","deltaFrames":-15}}
```

- `edge:"in"`, positive `deltaFrames` cuts more off the head.
- `edge:"out"`, negative `deltaFrames` shortens the tail.
- `mode:"ripple"` closes the gap that a trim leaves; `"regular"` leaves it.
- Add `"linked":true` to trim the linked sound with the picture (default behaviour for a linked pair).

Shell:

```sh
$FC --project /abs/p.fcproj --save run /tmp/trim.jsonl
```

Ripple-delete a whole clip and close its gap:

```jsonl
{"id":"edit.rippleDelete","params":{"clips":[20]}}
```

---

## Recipe 3 — split at a time

```jsonl
{"id":"timeline.razor","params":{"time":1524096000000,"clip":11}}
```

`1524096000000` is 6 s; `clip` is the clip to split. Verified: the result is `{"cuts": n}`, the
number of clips cut, and a linked picture+sound pair counts as 2. Cut at one time across every track
with `sequence.addEdit` (verified: `{"cuts":2}` on a two-track timeline):

```jsonl
{"id":"playhead.set","params":{"seconds":2}}
{"id":"sequence.addEdit","params":{"time":508032000000}}
```

Name the `clip` when you use `timeline.razor`: with only `track`, which clip is cut depends on the
playhead, so the cut can land somewhere you did not mean.

Shell: `$FC --project /abs/p.fcproj --save run /tmp/split.jsonl`.
Verify with `inspect sequence`: the clip you named is now two clips that meet at the cut time, and
`durationFrames` is unchanged.

---

## Recipe 4 — cross dissolve between two clips

The two clips must touch on the same track. Apply the transition to the **incoming** clip's in edge.

```jsonl
{"id":"sequence.applyVideoTransition","params":{"clip":13,"effect":"cross_dissolve","frames":30,"edge":"in"}}
```

Expected: `{"ok":true,"result":{"transition":14}}`.

- `frames` is the transition length (30 = 1 s at 30 fps).
- `align` is `"center"` by default; `"start"` and `"end"` move it.
- Other ids: `film_dissolve`, `additive_dissolve`, `blur_dissolve`, `shape_dissolve`.
- Change it later: `{"id":"sequence.setTransition","params":{"transition":14,"frames":15}}`
  (verified: returns the transition's effect, duration and start).
- Remove it: `{"id":"sequence.removeTransition","params":{"transitions":[14]}}` (verified:
  `{"removed":1}`).
- Sound: `{"id":"sequence.applyAudioTransition","params":{"clip":12,"effect":"constant_power","frames":30,"edge":"out"}}`
  (verified: `{"transition":15}`).
- Let FilmCraft place the default transition: `{"id":"trim.applyDefaultTransition","params":{"clips":[13]}}`
  (verified: `{"transitions":[17]}`).

Shell:

```sh
$FC --project /abs/p.fcproj --save run /tmp/dissolve.jsonl
$FC --project /abs/p.fcproj render --seconds 4.0 --out /tmp/frame.png   # look at the blend
```

Note: `sequence.inspect` does not list transitions in this build. Trust the returned id.

---

## Recipe 5 — title overlay from a rendered file, above the picture

The overlay is a normal movie file: Remotion output, PNG still, ProRes 4444 with alpha, or a matte.
Import it, then place it on V2 at the time it must appear.

```jsonl
{"id":"file.import","params":{"paths":["/abs/graphics/title.mov"]}}
{"id":"timeline.place","params":{"item":23,"track":"V2","seconds":0.5,"video":true,"audio":false}}
```

- `track:"V2"` puts it above V1. If the sequence has no V2, `sequence.addTracks {"video":1}` first or
  use `"track":"new"`.
- `audio:false` stops the overlay's (usually empty) sound from landing on A1.
- Cut it to length: `{"id":"timeline.trim","params":{"clip":24,"edge":"out","mode":"regular","deltaFrames":-30}}`.
- Transparent overlay: export it with alpha (`file.exportMedia {"alpha":true,"format":"prores","proresProfile":"4444"}`) or as a PNG sequence.

Text without an external render:

```jsonl
{"id":"graphics.newText","params":{"text":"Hello World","size":60,"seconds":4,"time":508032000000}}
```

That returns `{"clip":22,"layer":0}` and lands on a new video track above the picture.

```sh
$FC --project /abs/p.fcproj --save run /tmp/title.jsonl
$FC --project /abs/p.fcproj render --seconds 1.0 --out /tmp/title-frame.png
```

---

## Recipe 6 — background music at -18 dB with a 2 s fade out

For a whole mix — dialogue match, music bed and ducking — use
`bin/fc-mix --project <slug> --measure`; `docs/AUDIO.md` has the levels, the fader commands and the
checks. `bin/fc-music` below adds one music bed only.

Shortcut: `bin/fc-music --project <slug> --url <direct audio link> --db -18 --fade 2` does every
step below at once. The steps themselves:

Place the music on A1, set the base gain, then fade with `volume` `level` keyframes in dB. The fade
keys stack on top of the gain. `time` is **timeline** time (the clip start plus the offset).

```jsonl
{"id":"timeline.place","params":{"item":10,"track":"A1","seconds":0,"video":false,"audio":true}}
{"id":"clip.audioGain","params":{"clips":[15],"mode":"set","db":-18}}
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":0,"time":508032000000,"keyframe":true}}
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":-60,"time":1016064000000,"keyframe":true}}
```

In this example the music clip is 4 s long and starts at 0. Hold 0 dB until 2 s, then ramp to -60 dB
at 4 s:

- `time` for key one: `(clip start + length - 2) * 254016000000`
- `time` for key two: `(clip start + length) * 254016000000`

Verified measurement of exactly this setup: the first 2 s measured -39.1 dB mean (that is -21.1 dB
of source plus the -18 dB gain) and the last 0.5 s measured -91.0 dB mean, -90.3 dB max.

Shell:

```sh
$FC --project /abs/p.fcproj --save run /tmp/music.jsonl
$FC --project /abs/p.fcproj export /tmp/mix.wav &&
ffmpeg -hide_banner -ss 3.5 -t 0.5 -i /tmp/mix.wav -af volumedetect -f null - 2>&1 | grep mean_volume
```

Ticks helper for any `time` you need:

```sh
python3 -c 'print(int(round(3.75 * 254016000000)))'
```

---

## Recipe 7 — color grade (exposure, contrast, saturation)

```jsonl
{"id":"effects.apply","params":{"clips":[11],"effect":"lumetri"}}
{"id":"effects.setParam","params":{"clip":11,"effect":"lumetri","param":"exposure","value":0.5}}
{"id":"effects.setParam","params":{"clip":11,"effect":"lumetri","param":"contrast","value":15}}
{"id":"effects.setParam","params":{"clip":11,"effect":"lumetri","param":"saturation","value":110}}
```

Expected:

```json
{"line":1,"ok":true,"result":{"applied":[{"clip":11,"effect":"lumetri","index":3}]}}
{"line":2,"ok":true,"result":{"keyframes":0,"param":"exposure","value":0.5}}
```

- `exposure` is stops (-5..5), `contrast` and `saturation` are percentages (100 = unchanged).
- Grade many clips at once with `effects.apply {"clips":[11,13,20],"effect":"lumetri"}`, then set
  params clip by clip (or give `clips` to `lumetri.applyPreset`).
- Quicker look: `{"id":"lumetri.applyPreset","params":{"name":"<preset>","clips":[11]}}`. List names
  with `$FC --demo exec lumetri.presets '{}'`.
- Other useful params on the same effect: `temperature`, `tint`, `highlights`, `shadows`, `whites`,
  `blacks`, `vibrance`, `sharpen`, `faded_film`.

Shell:

```sh
$FC --project /abs/p.fcproj --save run /tmp/grade.jsonl
$FC --project /abs/p.fcproj render --seconds 1.0 --out /tmp/graded.png   # compare with the source
```

To judge it, render one frame before the grade and one after, and compare the two PNGs. Do not
stack the same effect twice: `effects.apply` adds a new copy each time, so grade an already-graded
clip by setting params on the existing effect (its index came back in `applied`).

---

## Recipe 8 — markers at beats

`markers.add` takes ticks only, so compute the times. This example: 120 BPM, 0.5 s per beat, 16
beats.

```sh
python3 - <<'PY' > /tmp/beats.jsonl
import json
TICKS = 254_016_000_000
bpm = 120
beat = 60.0 / bpm
for i in range(16):
    print(json.dumps({"id": "markers.add", "params": {
        "target": "program",
        "time": int(round(i * beat * TICKS)),
        "name": f"Beat {i + 1}",
        "color": "mango"}}))
PY
$FC --project /abs/p.fcproj --save run /tmp/beats.jsonl
```

Expected per line: `{"ok":true,"result":{"marker":16}}`.

Sudden inspiration for a cut: move the playhead to the next marker with
`{"id":"markers.goNext","params":{"target":"program"}}`, then
`{"id":"sequence.addEdit","params":{}}`.

Export them for review: `{"id":"markers.exportCsv","params":{"path":"/abs/markers.csv"}}`.

---

## Recipe 9 — export for YouTube 1080p

In this folder, the final video belongs in `finished/` at the top level. With `bin/fc`, a
relative name already goes there:

```sh
bin/fc export my-film my-film-1080p.mp4 --preset "YouTube 1080p Full HD" --wait
# -> finished/my-film-1080p.mp4
```

With the raw CLI, give the full path:

```sh
$FC --project /abs/p.fcproj export /abs/finished/out.mp4 --preset "YouTube 1080p Full HD"
```

Verified: H.264 1920×1080 with AAC on an 8 s sequence, in one run of the command.

Same thing inside a script, when you need the JSON result:

```jsonl
{"id":"file.exportMedia","params":{"path":"/abs/out.mp4","preset":"YouTube 1080p Full HD","wait":true}}
```

Other verified presets: `YouTube 2160p 4K Ultra HD`, `YouTube Shorts 1080×1920`,
`Vimeo 1080p Full HD`, `TikTok 1080×1920`, `Instagram Reels 1080×1920`,
`Apple ProRes 422 HQ`, `Apple ProRes 4444`, `Apple ProRes 4444 with Alpha`, `PNG Sequence`.
This build lists 45 presets. List them with `$FC export --list-presets [query]`.

Check the file:

```sh
ffprobe -v error -show_entries format=duration:stream=codec_name,width,height -of default=nw=1 /abs/out.mp4
```

---

## Recipe 10 — 10-second preview

```sh
$FC --project /abs/p.fcproj export /abs/preview.mp4 --start 0 --end 10
```

Verified: `--start 1 --end 3` wrote a 2.005 s file, and `--scale 0.5` wrote a 320×180 file.

In a script, use a custom range (this is what the flags set):

```jsonl
{"id":"file.exportMedia","params":{"path":"/abs/preview.mp4","format":"h264","range":"custom","startSeconds":0,"endSeconds":10,"scale":0.5,"wait":true}}
```

`scale: 0.5` renders half size, which keeps previews fast. `range` also takes `"inOut"` and
`"workArea"`.

---

## Recipe 11 — burn captions from an SRT

Supported: `captions.import` reads SRT, WebVTT and SCC. Burning is an export setting.

```sh
cat > /tmp/caps.jsonl <<'EOF'
{"id":"captions.import","params":{"path":"/abs/caps.srt","name":"English"}}
{"id":"captions.setStyle","params":{"track":"C1","size":48,"color":"#ffffff","outline":4,"outlineColor":"#000000","anchor":"bottom","margin":0.08}}
{"id":"file.exportMedia","params":{"path":"/abs/out-burned.mp4","preset":"YouTube 1080p Full HD","burnCaptions":true,"wait":true}}
EOF
$FC --project /abs/p.fcproj --save run /tmp/caps.jsonl
```

Expected from the import:

```json
{"ok":true,"result":{"captions":2,"format":"SubRip (SRT)","language":"en","sequence":7,"track":15,"warnings":[]}}
```

Caption ids are not clip ids. Read them from `captions.list`: each track lists `captions[].id`.
`captions.setText {"caption":16,"text":"…"}` and
`captions.setTimes {"caption":16,"startSeconds":1.0,"endSeconds":2.5}` worked with an id from
that list. `captions.export` then wrote the edited cue to an SRT file.

Then re-export:

```jsonl
{"id":"file.exportMedia","params":{"path":"/abs/out-burned.mp4","format":"h264","burnCaptions":true,"wait":true}}
```

Verified: an 8 s, 30 fps sequence with an imported 2-cue SRT exported to a 240-frame H.264 file with
`burnCaptions:true`. In the same run, ProRes 4444 with `"alpha":true` and `"captionSidecar":"srt"`
wrote a `yuva444p12le` movie plus its `.srt` file.

Also useful:

- sidecar file next to the movie: add `"captionSidecar":"srt"` to the export params
- edit a cue: `{"id":"captions.setText","params":{"caption":18,"text":"New line"}}`; retime it with
  `captions.setTimes {"caption":18,"startSeconds":1.0,"endSeconds":2.5}`
- export captions alone: `{"id":"captions.export","params":{"path":"/abs/out.srt","format":"srt"}}`

---

## Verification checklist after any recipe

```sh
# 1. is the timeline what you meant?
$FC --project /abs/p.fcproj inspect sequence | head -60

# 2. does the picture look right at a key moment?
$FC --project /abs/p.fcproj render --seconds 2.0 --out /tmp/check.png

# 3. did the file get written, and is it the right length and size?
ffprobe -v error -show_entries format=duration:stream=codec_name,width,height -of default=nw=1 /abs/out.mp4

# 4. did any media go missing?
$FC --project /abs/p.fcproj exec media.status '{}'
```

---

## What was verified while writing this file

Run against FilmCraft 0.21.1: `file.newProject`, `file.newSequence`, `file.import`,
`file.importImageSequence`, `media.status`, `media.relink`, `timeline.place` (V1, V2, A1, `new`),
`timeline.trim` (regular, ripple, `linked`), `timeline.razor`, `sequence.addEdit`,
`sequence.applyVideoTransition`, `sequence.setTransition`, `sequence.removeTransition`,
`trim.applyDefaultTransition`, `sequence.applyAudioTransition`, `effects.apply`,
`effects.setParam` (static, keyframed, by id and by index), `lumetri.applyPreset`,
`clip.audioGain`, `markers.add`, `markers.goNext`, `markers.exportCsv`, `graphics.newText`,
`graphics.set`, `graphics.setText`, `captions.import`, `captions.list`, `captions.setStyle`,
`captions.setText`, `captions.setTimes`, `captions.export`, `sequence.addTracks`,
`file.newColorMatte`, `file.newAdjustmentLayer`, `file.newBarsAndTone`, `file.newBlackVideo`,
`file.exportMedia` (plain, `preset`, custom range, `scale`, `burnCaptions`, ProRes 4444 with
`alpha` + `captionSidecar`), `sequence.inspect`, `project.inspect`, and the CLI subcommands
`export --preset`, `export --start/--end`, `export --scale`, `export --no-audio`, `render`,
`commands`, `describe`, `export --list-presets`.

Ran but reported no number: `timeline.roll` (with handles it moved 5 frames and said so),
`timeline.slide`, `timeline.slip`, `edit.rippleDelete`. Check those with `sequence.inspect`.

Verified for `docs/AUDIO.md`, on a 6 s sequence with one dialogue clip and one music clip:
`essentialSound.setType`, `essentialSound.set`, `essentialSound.autoMatch`,
`essentialSound.generateDucking`, `clip.audioGain` (set), `mixer.setStrip` (mute, unmute),
`mixer.inspect`, and `bin/fc-mix` (`--dry-run`, `--measure`). The levels were measured on an
exported WAV.

**Not verified** — the ids exist, but no recipe here was run for them: `timeline.move`,
`timeline.rateStretch`, `sequence.lift`, `sequence.extract`, `clip.speedDuration`,
`clip.extractAudio`, `clip.scaleToFrameSize`, `clip.nest`, `mixer.setValue`, `mixer.touch`,
`mixer.release`, `mixer.recordStart`, `clipMixer.set`, `sequence.normalizeMixTrack`,
`lumetri.setInputLut`, `lumetri.setLook`, `lut.import`,
`color.spaces`, `export.queue.*`, `jobs.list`, `file.exportFrame`, `markers.edit`,
`markers.addRange`, `captions.newTrack`, `captions.add`. The look of a dissolve was not judged by
eye; `render --seconds` at the cut time shows it.
