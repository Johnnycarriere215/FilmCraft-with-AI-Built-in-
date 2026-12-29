# FilmCraft command reference for agents

FilmCraft 0.21.1 (Linux x86_64 build at `.tools/bin/filmcraft-cli`). This build has **748 engine
commands**. This file lists the commands that matter for automated editing, with the real `params`
string from `filmcraft-cli describe <id>` and an example line that ran in this build.

Nothing here is a UI instruction. Everything runs headless, with no window.

**Status of this file:** every command id and every `params` string here was read from
`describe` in this build. Lines marked *Verified* were also run against a real project. §14
lists what was run and what was not, so you know what to trust without testing it yourself.

```sh
FC=./.tools/bin/filmcraft-cli
$FC commands                 # every command id, label, shortcut, params summary
$FC commands marker          # filter by id or label
$FC commands --json          # machine-readable list of all 748
$FC describe <id>            # one command: full params, menu, shortcut, enabled state
$FC --version                # 0.21.1
```

If a command is not in this file, it still exists. Look it up with `describe`.

---

## 1. Run model

A run opens a project file, runs commands in order, and saves.

```sh
# one command
$FC --project /abs/p.fcproj exec timeline.razor seconds=3.5 --save

# many commands, one process (preferred)
$FC --project /abs/p.fcproj --save run script.jsonl

# script from stdin
printf '%s\n' '{"id":"playhead.set","params":{"seconds":0}}' | $FC --project /abs/p.fcproj --save run -
```

Script format: one JSON object per line, `{"id": "...", "params": {...}}`. Blank lines and lines
starting with `#` are skipped. `run` prints one JSON line per command:
`{"line":1,"id":"...","ok":true,"result":{...}}`.

- `--save` writes the project back to `--project` at the end. Without it, changes are lost.
- `--save-as path` writes elsewhere.
- `run` stops at the first failed line and skips the save. `--keep-going` continues and still saves.
- Exit status: `0` ok, `1` a command failed or an export drew offline media, `2` usage error.
- Parallel runs on the **same** project take turns (OS lock `.<name>.lock`). Different project files
  run at the same time.
- `exec` prints the result as pretty JSON; add `--compact` for one line.

Read results between runs with `inspect`:

```sh
$FC --project p.fcproj inspect project     # bins, items, ids, durations, active sequence
$FC --project p.fcproj inspect sequence    # tracks, clips, transitions, markers, playhead
$FC --project p.fcproj inspect             # both
```

---

## 2. Time and tracks

Time is **integer ticks: 254 016 000 000 per second**.

| seconds | ticks |
|---|---|
| 1 | 254016000000 |
| 2 | 508032000000 |
| 5 | 1270080000000 |
| 10 | 2540160000000 |
| 60 | 15240960000000 |

A frame is `ticks_per_second / fps`; at 30 fps one frame is `8467200000` ticks.

Commands accept a time in one of these forms, depending on the command:

- `"time": 508032000000` — ticks (in most commands this is the only form `time` takes)
- `"seconds": 2.0` — a **separate top-level key**, not a value inside `time`
- `"frame": 60`
- `"timecode": "00:00:02:00"`

Tested pitfall: `timeline.place {"time": {"seconds": 4}}` does **not** move the clip (it landed at
the playhead). Write `{"seconds": 4}` or `{"time": 1016064000000}`.

Tracks are named `"V1"`, `"V2"`, `"A1"`, `"A2"`, … Every command that takes `track` also takes a
track id (a number from `inspect`) or `"new"` (add a track and use it). Omitting `track` uses the
command's default track, so name it whenever the result matters. A `track` value that the sequence
does not have is an error, never a different track.

**Selection.** Many commands act on the current selection and are disabled ("no clips selected")
until something is selected. Give the targets instead — `"clips": [ids]` for timeline clips,
`"items": [ids]` for project items — and the command runs without a selection. Prefer explicit ids
in scripts.

---

## 3. Project and sequence setup

### `file.newProject`
`{"name": str}`
```jsonl
{"id":"file.newProject","params":{"name":"My Film"}}
```
The CLI creates the file with `--save-as`:
`$FC exec file.newProject name="My Film" --save-as /abs/my.fcproj`

### `file.newSequence`
`{"name": str, "width": u32=1920, "height": u32=1080, "fps": f64=23.976, "sampleRate": u32=48000, "video": n=3, "audio": n=3, "mix": "Stereo|Mono|5.1|Adaptive"?, "trackType": "Standard|Mono|5.1|Adaptive"?, "fromItem": itemId?, "fromItems": [itemId]?, "bin": binId?}`
```jsonl
{"id":"file.newSequence","params":{"name":"Main","fps":30,"width":1920,"height":1080}}
```
Returns `{"sequence": 7}`. The new sequence becomes the active one.

### `file.newBin`
`{"name": str, "parent": binId?}`
```jsonl
{"id":"file.newBin","params":{"name":"B-roll"}}
```

### `file.open` / `file.save` / `file.saveAs`
`file.open {"path": str}` · `file.save {"path": str?}` · `file.saveAs {"path": str}`
```jsonl
{"id":"file.open","params":{"path":"/abs/p.fcproj"}}
{"id":"file.save","params":{"path":"/abs/p.fcproj"}}
```
Inside a `--save` run you do not need these.

### `sequence.settings`
`{"width": u32?, "height": u32?, "fps": f64?, "name": str?, "sampleRate": u32?, "mix": "Stereo|Mono|5.1|Adaptive"?, "dropFrame": bool?, "videoDisplay": "timecode|feet35|feet16|frames"?, "maxRenderQuality": bool?, "workingSpace": "rec709"|"rec2100-pq"|"rec2100-hlg"?, "wideGamut": bool?, "autoToneMap": bool?, "scaleMotion": bool=false}`
```jsonl
{"id":"sequence.settings","params":{"fps":24,"width":1080,"height":1920}}
```

### `sequence.addTracks`
`{"video": n=1, "audio": n=0, "submix": n=0, "videoAfter": "first"|"V2"|n?, "audioAfter": "first"|"A2"|n?, "submixAfter": "first"|"S1"|n?, "audioType": "standard|5.1|adaptive|mono"?, "submixType": "stereo|5.1|adaptive|mono"?}`
```jsonl
{"id":"sequence.addTracks","params":{"video":2,"audio":1}}
```

### Generators
| id | params | example |
|---|---|---|
| `file.newColorMatte` | `{"color":"#rrggbb"?, "seconds":f64=5, "bin":binId?}` | `{"id":"file.newColorMatte","params":{"color":"#101820","seconds":3}}` |
| `file.newTransparentVideo` | `{"bin":binId?}` | `{"id":"file.newTransparentVideo","params":{}}` |
| `file.newAdjustmentLayer` | `{"seconds":f64=5, "bin":binId?}` | `{"id":"file.newAdjustmentLayer","params":{"seconds":5}}` |
| `file.newBlackVideo` | see `describe file.newBlackVideo` | — |
| `file.newBarsAndTone` | `{"seconds": f64?}` | `{"id":"file.newBarsAndTone","params":{"seconds":10}}` |

Generators create a **project item**. Place it with `timeline.place` like imported media.

---

## 4. Import and media

### `file.import`
`{"paths": [str], "bin": binId?, "imageSequence": bool?, "replace": bool?}`
```jsonl
{"id":"file.import","params":{"paths":["/abs/a.mov","/abs/b.wav"]}}
```
Returns `{"items": [ids], "errors": []}`. Item ids follow the `paths` order. Use absolute paths; the
CLI makes relative paths absolute against its working directory.

### `file.importImageSequence`
`{"path": str, "bin": binId?}`
```jsonl
{"id":"file.importImageSequence","params":{"path":"/abs/frames/frame_0001.png"}}
```
Pass the **first** still. A rendered PNG sequence imports as one movie clip.
Verified: 30 numbered PNGs imported as `{"imageSequences":[{"frames":30,"item":15,"missing":[]}],"items":[15]}`.

### `media.status` / `media.relink`
`media.status {"item": id?}` · `media.relink {"item": id, "path": str, "force": bool=false, "confirmScriptSameFootage": bool=false, "relinkOthers": bool=true, "alignTimecode": bool=false, "match": {"fileName": bool, "extension": bool, "clipId": bool, "duration": bool, "mediaStart": bool, "metadata": bool}?}`
```jsonl
{"id":"media.status","params":{"item":8}}
{"id":"media.relink","params":{"item":8,"path":"/abs/moved/a.mov"}}
```
An export with offline media writes placeholder frames, warns on stderr and exits `1`
(`--allow-offline` accepts it). Check `media.status` when a render looks wrong.

### Clip-level media commands
| id | params (from `describe`) |
|---|---|
| `clip.audioGain` | `{"clips":[id]?, "mode":"set\|adjust\|normalizeMax\|normalizeAll"?, "db":f64, "relative":bool?}` |
| `clip.speedDuration` | `{"clips":[id]?, "speed":percent=100, "reverse":bool, "ripple":bool, "maintainPitch":bool?, "interpolation":"frameSampling\|frameBlending\|opticalFlow"?}` |
| `clip.extractAudio` | `{"items":[id]?, "dir":str?}` |
| `clip.scaleToFrameSize` | `{}` (acts on the selection) |
| `clip.nest` | `{"name": str?}` (acts on the selection) |

```jsonl
{"id":"clip.speedDuration","params":{"clips":[11],"speed":50,"ripple":true}}
{"id":"clip.extractAudio","params":{"items":[8],"dir":"/abs/audio"}}
```
`speed` is a percent: `50` is half speed, `200` is double.

---

## 5. Timeline placement and trimming

### `timeline.place` — the workhorse
`{"item": id | "items": [id] (back to back, one undo step), "track": "V1"|id|"A1" (sound only)|"new"?, "audioTrack": "A1"|id|"new"?, "time": ticks | "frame": i64 | "seconds": f64, "insert": bool, "sourceIn": ticks|{"frame"|"seconds"|"timecode"}?, "duration": ticks|{"frame"|"seconds"|"timecode"}?, "video": bool=true, "audio": bool=true, "matchSequence": bool=false}`
```jsonl
{"id":"timeline.place","params":{"item":8,"track":"V1","seconds":0}}
{"id":"timeline.place","params":{"item":9,"track":"V1","seconds":4}}
{"id":"timeline.place","params":{"item":8,"track":"A1","seconds":0,"video":false,"audio":true}}
{"id":"timeline.place","params":{"item":9,"track":"V2","seconds":0.5,"sourceIn":{"seconds":1},"duration":{"seconds":3}}}
```
Returns `{"clips": [ids]}`: the new clip, plus its linked audio clip when the media has sound. Start
and end snap to the frame grid. `track:"new"` adds a video track above the last one.
`matchSequence: true` makes an empty sequence take the first clip's size and rate.

### `timeline.razor`
`{"time": ticks, "track": "V1"|id?, "clip": id?}`
```jsonl
{"id":"timeline.razor","params":{"time":1524096000000,"clip":13}}
```
Verified: the result is `{"cuts": n}`, the number of clips it cut. A linked picture+sound pair counts
as 2, so one cut returned `{"cuts":2}`. To cut across several tracks at one time use
`sequence.addEdit` (verified: `{"cuts":2}` on a two-track timeline) or `sequence.addEditAllTracks`.
Name the `clip`: with only `track`, which clip is cut depends on the playhead, so a cut can land
somewhere you did not mean.

### Trim, ripple, roll, slip, slide
| id | params |
|---|---|
| `timeline.trim` | `{"clip":id, "edge":"in\|out", "mode":"regular\|ripple", "delta":ticks\|"deltaFrames":i64, "linked":bool?}` |
| `timeline.move` | `{"moves":[{"clip":id,"track":"V2"|id, "time":ticks\|{"seconds":f}\|{"frame":n}\|{"timecode":str}}], "insert":bool, "linked":bool?, "copy":bool?, "captions":[id]?}` |
| `timeline.delete` | `{"clips":[id]?, "clip":id?, "ripple":bool?}` |
| `timeline.roll` | `{"left":id, "right":id, "delta":ticks\|"deltaFrames":i64, "followLinks"?:bool}` |
| `timeline.slip` | `{"clip":id, "delta":ticks\|"deltaFrames":i64}` |
| `timeline.slide` | `{"clip":id, "delta":ticks\|"deltaFrames":i64}` |
| `timeline.rateStretch` | `{"clip":id, "edge":"in\|out", "delta":ticks, "linked":bool?}` |
| `edit.rippleDelete` | `{"clips":[id]?, "clip":id?}` |
| `edit.rippleDeleteHead` | `{"clips":[id]?, "clip":id?}` |
| `sequence.closeGap` | `{"track":"V1"\|id?, "time":ticks?}` |
| `sequence.lift` / `sequence.extract` | `{}` (act on the marked In/Out range) |

```jsonl
{"id":"timeline.trim","params":{"clip":11,"edge":"out","mode":"ripple","deltaFrames":-15}}
{"id":"timeline.slip","params":{"clip":11,"deltaFrames":10}}
{"id":"timeline.roll","params":{"left":11,"right":13,"deltaFrames":5}}
{"id":"timeline.move","params":{"moves":[{"clip":13,"track":"V1","time":0}],"linked":true}}
{"id":"timeline.delete","params":{"clips":[20]}}
{"id":"edit.rippleDelete","params":{"clips":[20]}}
```
Negative deltas pull in, positive deltas push out. `delta` is ticks, so use `deltaFrames` when you
think in frames.

Verified behaviour that surprises people:

- `timeline.roll` needs spare media (handles) on both clips. Two clips that use their whole source
  return `{"delta": 0}` and nothing moves. With handled clips, `deltaFrames: 5` returned
  `delta: 42336000000` (5 frames at 30 fps).
- `timeline.slide` and `timeline.slip` run but return `null`. Check the result with
  `sequence.inspect`.
- `sequence.closeGap` on a timeline with no gap fails with `nothing to do`.

### Playhead and selection
| id | params |
|---|---|
| `playhead.set` | `{"time":ticks \| "frame":i64 \| "seconds":f64 \| "timecode":str}` |
| `playhead.nextEdit` / `playhead.prevEdit` | `{}` |
| `timeline.select` | `{"clips":[id], "transitions":[id]?, "add":bool, "toggle":bool, "linked":bool?}` |
| `timeline.selectGap` | `{"track":"V1"|id, "time":ticks\|"frame":n\|"seconds":f}` |
| `edit.selectAll` / `edit.deselectAll` | `{}` |
| `timeline.selectClipAtPlayhead` | `{}` |
| `timeline.selectNextClip` / `timeline.selectPrevClip` | `{}` |

```jsonl
{"id":"playhead.set","params":{"seconds":3.5}}
{"id":"timeline.select","params":{"clips":[11,13]}}
```

---

## 6. Transitions

### `sequence.applyVideoTransition`
`{"clip": id?, "effect": "cross_dissolve|Cross Dissolve|…"?, "frames": i64?, "edge": "in"|"out"?, "align": "center"|"start"|"end"?, "params": {param:value}?, "reverse": bool?}`
```jsonl
{"id":"sequence.applyVideoTransition","params":{"clip":13,"effect":"cross_dissolve","frames":30,"edge":"in"}}
```
Returns `{"transition": 14}`. Apply it to the **incoming** clip's `in` edge for an A→B dissolve,
`frames` long. Effects can be named by id or by label ("Cross Dissolve").

Verified transition ids in this build: `cross_dissolve`, `film_dissolve`, `additive_dissolve`,
`non_additive_dissolve`, `blur_dissolve`, `shape_dissolve`. Inspect them with
`$FC --demo exec effects.list '{"kind":"VideoTransition"}'`.

Note: `sequence.inspect` does not list transitions in this build (its `transitionSelection` array is
for UI selection). Trust the returned transition id, and check the result with a rendered frame.

### `sequence.applyAudioTransition`
`{"clip": id?, "effect": "constant_power|Constant Power|…"?, "frames": i64?, "edge": "in"|"out"?, "align": "center"|"start"|"end"?, "params": {param:value}?, "reverse": bool?}`
```jsonl
{"id":"sequence.applyAudioTransition","params":{"clip":12,"effect":"constant_power","frames":30,"edge":"out"}}
```
Audio transition ids: `constant_power`, `constant_gain`, `exponential_fade`.

### Other
| id | params |
|---|---|
| `sequence.setTransition` | `{"transition":id, "params":{param:value}?, "reverse":bool?, "reset":bool?, "duration":ticks?\|"frames":n?, "align":"center"\|"start"\|"end"?\|"start":ticks?, "merge":bool?, "begin":bool?}` |
| `sequence.removeTransition` | `{"transitions":[id]?}` |
| `trim.applyDefaultTransition` | `{"clips":[id]?}` |
| `effects.setDefaultTransition` | `{"effect":"constant_power\|constant_gain\|exponential_fade\|<video transition>"}` |

```jsonl
{"id":"sequence.setTransition","params":{"transition":14,"frames":15}}
{"id":"sequence.removeTransition","params":{"transitions":[14]}}
```

---

## 7. Effects, color and keyframes

### `effects.apply`
`{"clips": [id]?, "effect": "gaussian_blur|Gaussian Blur|…"}`
```jsonl
{"id":"effects.apply","params":{"clips":[11],"effect":"lumetri"}}
```
Returns `{"applied": [{"clip":11,"effect":"lumetri","index":3}]}`. Keep that `index` for
`effects.remove` and `effects.toggleEnabled`. Effect names accept the id or the label.

### `effects.setParam`
`{"clip":id, "effect":"motion"|index, "param":str, "mask":n?, "value":num|[x,y]|"#rrggbb"|bool|path|"option name" (a choice takes its index or its name), "time":ticks? (where the keyframe goes when the parameter is animated; a parameter that is not animated gets a static value whatever the time), "keyframe":bool? (true: write a keyframe at time and animate the parameter), "merge":bool|key?, "begin":bool?}`
```jsonl
{"id":"effects.setParam","params":{"clip":11,"effect":"lumetri","param":"exposure","value":0.5}}
{"id":"effects.setParam","params":{"clip":11,"effect":"motion","param":"scale","value":110}}
```
Returns `{"param":"exposure","value":0.5,"keyframes":0}`.

### Effects this build ships with useful params for automation
| effect | id | params |
|---|---|---|
| Color Grading (Lumetri) | `lumetri` | `basic_on, input_lut, temperature, tint, exposure, contrast, highlights, shadows, whites, blacks, saturation, creative_on, look, look_intensity, faded_film, sharpen, vibrance, creative_sat, shadow_tint, highlight_tint, curves_on, wheel_*, vignette_*, …` |
| Brightness & Contrast | `brightness_contrast` | `brightness, contrast` |
| Motion | `motion` | `position, scale, scale_width, uniform_scale, rotation, anchor, anti_flicker` |
| Opacity | `opacity` | `opacity, blend` |
| Volume | `volume` | `bypass, level` (level is **dB**) |
| Amplify | `amplify` | `gain` |
| Panner | `panner` | `balance` |
| Time Remapping | `time_remap` | `speed` |

```sh
$FC --demo exec effects.list '{"kind":"Video","detail":true}'      # ids + param names
$FC --demo exec effects.list '{"kind":"Audio","detail":true}'
```

### Keyframes
| id | params |
|---|---|
| `effects.addKeyframe` | `{"clip":id, "effect":str\|index, "param":str, "mask":n?, "time":ticks?}` |
| `effects.setKeyframe` | `{"clip":id, "effect":str\|index, "param":str, "mediaTime":ticks, "value":any?, "inInfluence":0..1?, "outInfluence":0..1?, "merge":bool?, "begin":bool?}` |
| `effects.setInterpolation` | `{"clip":id, "effect":str\|index, "param":str, "mediaTime":ticks, "interpolation":"linear\|bezier\|autoBezier\|continuousBezier\|hold\|easeIn\|easeOut"}` |
| `effects.remove` | `{"clip":id, "index":n}` |
| `effects.toggleEnabled` | `{"clip":id, "index":n}` |
| `effects.reset` / `effects.resetParam` | see `describe` |

```jsonl
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":0,"time":508032000000,"keyframe":true}}
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":-60,"time":1016064000000,"keyframe":true}}
```
`effect` may be the id (`"volume"`) or the index from `effects.apply` (verified with index `3`).
`time` is timeline time for `effects.setParam` and **media** time for `effects.setKeyframe`.
`effects.setKeyframe` edits a keyframe that is already there; at a time with none it fails with
`no keyframe at that time`. Add keyframes with `effects.setParam` and `"keyframe": true`.

### Color presets and LUTs
| id | params |
|---|---|
| `lumetri.presets` | `{"folder": str?}` |
| `lumetri.applyPreset` | `{"name": str, "clips": [id]?}` |
| `lumetri.setInputLut` | `{"clip":id?, "lut":"lib:<id>"\|"builtin:<id>"\|""?, "path":str?}` |
| `lut.import` | `{"path": str, "name": str?}` |
| `lumetri.setLook` | `{"clip":id?, "lut":"lib:<id>"\|"builtin:<id>"\|""?, "path":str?}` |
| `sequence.colorSettings` | `{"workingSpace":"rec709"\|"rec2100-pq"\|"rec2100-hlg"?, "wideGamut":bool?, "autoToneMap":bool?}` |
| `color.spaces` | `{}` |

```sh
$FC --demo exec lumetri.presets '{}'     # preset names for lumetri.applyPreset
```

---

## 8. Titles, graphics and captions

### Titles as text clips
`graphics.newText {"text":str="New Text", "position":[x,y]?, "box":[w,h]?, "clip":id?, "newClip":bool?, "vertical":bool=false, "size":px=100, "font":str?, "fontStyle":str?, "seconds":f64=5, "track":index?, "time":ticks?}`
```jsonl
{"id":"graphics.newText","params":{"text":"Hello World","size":60,"seconds":4,"time":508032000000}}
```
Returns `{"clip":22,"layer":0}`. Without `track` the text lands on a new video track above the
picture. Edit it later with `graphics.setText {"clip":id, "text":str}` and style it with
`graphics.set`.

### `graphics.set`
`{"clip":id?, "clips":[i]?, "layer":n|name?, "props":{"font":"Inter","font_style":"Bold","size":120,"align":"center","tracking":50,"leading":0,"fill_color":"#ffcc00","stroke":true,"stroke_width":6,"background":true,"shadow":true,"position":[x,y],"scale":100,"rotation":0,"opacity":100,…}, "time":ticks?, "keyframe":bool?}`
```jsonl
{"id":"graphics.set","params":{"clip":22,"props":{"fill_color":"#ffcc00","background":true,"position":[960,900]}}}
```

### Rendered overlays (Blood graphics, PNG, ProRes with alpha)
Import the rendered file and place it on a track above the picture:
```jsonl
{"id":"file.import","params":{"paths":["/abs/graphics/title.mov"]}}
{"id":"timeline.place","params":{"item":23,"track":"V2","seconds":0,"video":true,"audio":false}}
```

### Captions
| id | params |
|---|---|
| `captions.newTrack` | `{"format":"Subtitle\|CEA-608\|CEA-708\|Teletext", "name":str?, "language":str?}` |
| `captions.import` | `{"path":str, "name":str?, "language":str?}` |
| `captions.add` | `{"track":id\|"C1"?, "text":str?, "time":ticks?, "seconds":f64?, "durationSeconds":f64=3}` |
| `captions.setText` | `{"caption": id?, "text": str?, "speaker": str\|null?}` |
| `captions.setTimes` | `{"caption":id?, "startTime\|startFrame\|startSeconds\|startTimecode":…, "endTime\|endFrame\|endSeconds\|endTimecode":…}` |
| `captions.setStyle` | `{"track":id\|"C1", "font":str?, "fontStyle":str="SemiBold", "size":f32?, "color":"#rrggbb[aa]"?, "background":bool?, "backgroundColor":"#rrggbbaa"?, "align":"left\|center\|right"?, "anchor":"top\|middle\|bottom"?, "margin":0..0.45?, "lineSpacing":f32?, "outline":f32?, "outlineColor":str?, "reset":bool?}` |
| `captions.export` | `{"path":str, "format":"srt\|vtt\|scc\|mcc\|stl\|ttml\|dfxp"?, "track":id\|"C1"?, "dropFrame":bool=true}` |
| `captions.list` | `{}` |

```jsonl
{"id":"captions.import","params":{"path":"/abs/caps.srt","name":"English"}}
{"id":"captions.setText","params":{"caption":18,"text":"New line"}}
{"id":"captions.setTimes","params":{"caption":18,"startSeconds":1.0,"endSeconds":2.5}}
```
Returns `{"captions":2,"format":"SubRip (SRT)","language":"en","sequence":7,"track":15,"warnings":[]}`.
Burn them in the export with `"burnCaptions": true` (see §11) — verified on a 30 fps 8 s sequence
(240 frames). SRT, WebVTT and SCC import; SRT, VTT, SCC, MCC, STL, TTML and DFXP export.

**Caption ids are not clip ids.** Read them from `captions.list`; each track lists `captions[].id`.
Verified: `captions.setText`, `captions.setTimes` (`{"start":…, "end":…}`) and `captions.export`
wrote the edited cue back to an SRT file.

---

## 9. Audio

`bin/fc-mix` does the common mix in one step (dialogue match, music bed, ducking);
`docs/AUDIO.md` explains the levels and the checks. The commands it uses:

| id | params |
|---|---|
| `clip.audioGain` | `{"clips":[id]?, "mode":"set\|adjust\|normalizeMax\|normalizeAll"?, "db":f64, "relative":bool?}` |
| `clip.audioPeak` | `{"clips":[id]?}` — peak of the selection, changes nothing |
| `mixer.setStrip` | `{"strip":"A1"\|"S1"\|"Mix"\|id, "name"?, "volumeDb"?, "pan"?, "muted"?, "solo"?, "recordArm"?, "soloSafe"?, "mode"?, "output"?, "inputMap"?, "channels"?}` |
| `mixer.setValue` | `{"strip":"A1"\|"S1"\|"Mix"\|id, "lane":"volume\|pan\|mute\|send.<i>.level\|fx.<slot>.<param>", "value":f64, "time":ticks?}` |
| `mixer.touch` / `mixer.release` | same params; hold and let go of a control (``"cancel":true`` drops the pass) |
| `mixer.recordStart` / `mixer.recordStop` | `{"time":ticks?}` — a recorded automation pass |
| `mixer.inspect` | `{"time":ticks?}` — every strip after the change, as `mixer.setStrip` returns |
| `clipMixer.set` | `{"clip":id, "effect":"volume"\|"panner", "param":"level"\|"balance", "value":f64, "keyframe":bool?, "time":ticks?}` |
| `essentialSound.setType` | `{"clips":[id]?, "type":"dialogue\|music\|sfx\|ambience"}` |
| `essentialSound.set` | `{"clips":[id]?, "key":"volume.levelDb\|ducking.reduceDb\|ducking.fadeS\|repair.noise.on\|…", "value":any, "values":{key:value}?}` |
| `essentialSound.autoMatch` | `{"clips":[id]?, "target":lufs?}` — needs a type first; returns measured and gain per clip |
| `essentialSound.generateDucking` | `{"clips":[id]?}` — music or ambience only; replaces the clip's level keys |
| `essentialSound.inspect` | `{"clips":[id]?}` |
| `sequence.normalizeMixTrack` | see `describe` |

```jsonl
{"id":"essentialSound.setType","params":{"clips":[10],"type":"dialogue"}}
{"id":"essentialSound.autoMatch","params":{"clips":[10],"target":-16}}
{"id":"essentialSound.setType","params":{"clips":[11],"type":"music"}}
{"id":"clip.audioGain","params":{"clips":[11],"mode":"set","db":-20}}
{"id":"essentialSound.set","params":{"clips":[11],"values":{"volume.levelDb":0,"ducking.reduceDb":-9,"ducking.fadeS":0.2,"ducking.against":["dialogue"]}}}
{"id":"essentialSound.generateDucking","params":{"clips":[11]}}
```

Verified on a 6 s sequence: the dialogue measured −22.58 LUFS and took +6.58 dB to reach −16; the
ducking found 3 speech regions and wrote 11 keys; the music fell 8.6 dB under the dialogue when
measured on the exported WAV. `ducking.fadeS` is **seconds** (the panel shows milliseconds), and
ducking replaces any level keys the clip already had.

```jsonl
{"id":"clip.audioGain","params":{"clips":[15],"mode":"set","db":-18}}
```
Verified: `mode:"set", db:-18` lowers the clip by exactly 18 dB (ffmpeg `volumedetect` measured
-21.1 dB → -39.1 dB on the same source).

Fades are `volume` `level` keyframes in **dB**, and they stack on top of the gain:
```jsonl
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":0,"time":508032000000,"keyframe":true}}
{"id":"effects.setParam","params":{"clip":15,"effect":"volume","param":"level","value":-60,"time":1016064000000,"keyframe":true}}
```
`time` here is **timeline** time, and the clip's own start is not subtracted: for a clip that starts
at 2 s and ends at 6 s, write 2 s and 6 s, not 0 s and 4 s. Verified: the last 0.5 s of a
0→-60 dB ramp measured -91.0 dB mean (-90.3 dB max) against -39.1 dB at the head, with the -18 dB
gain included.

---

## 10. Markers

| id | params |
|---|---|
| `markers.add` | `{"target":"program\|source", "time":ticks?, "name":str?, "comment":str?, "color":label_or_hex?, "author":str?, "durationFrames":i64?}` |
| `markers.addRange` | `{"time":ticks?, "durationFrames":i64=1s, "duration":ticks?, "name":str?, "comment":str?, "color":label_or_hex?, "author":str?}` |
| `markers.edit` | `{"target":"program\|source", "sequence":id?, "item":id?, "marker":id\|"markers":[id], "time":ticks?, "frame":i64?, "durationFrames":i64?, "name":str?, "comment":str?, "author":str?, "url":str?, "color":label_or_hex?, "kind":"comment\|chapter\|segmentation\|webLink\|flashCue"?}` |
| `markers.exportCsv` | `{"path": str}` (all markers of the active sequence) |
| `markers.delete` | see `describe`, takes `markers` |
| `markers.goNext` / `markers.goPrev` | `{"target":"program\|source"}` |

```jsonl
{"id":"markers.add","params":{"target":"program","time":2286144000000,"name":"Beat 1","comment":"music hit","color":"mango"}}
```
`time` is ticks only — convert beats to ticks yourself. Returns `{"marker": 16}`. Label colours
(`mango`, `violet`, `forest`, …) become "Mango", "Violet", …; `#rrggbb` also works.

---

## 11. Export

### `file.exportMedia`
`{"path":str, "preset":str?, "settings":ExportSettings?, "format":"h264|hevc|prores|dnxhr|apv|mjpeg|mxf-op1a|mxf-opatom|png|tiff|bmp|jpg|tga|dpx|exr|gif|wav|aiff|aac|mp3|flac"?, "audioCodec":"auto|aac|pcm|flac"?, "flacLevel":0..8=5, "width":u32?, "height":u32?, "fps":f64?, "bitrateKbps":u32?, "bitrateMode":"cbr|vbr1Pass|vbr2Pass|crf"?, "crf":0..51=23, "hardwareEncoding":"off|auto"?, "scale":f32=1, "audio":bool=true, "quality":0..100, "burnCaptions":bool=false, "alpha":bool=false, "exrCompression":"none|rle|zips|zip"?, "captionSidecar":"srt|vtt"?, "loudnessLufs":f64?, "proresProfile":"proxy|lt|standard|hq|4444|4444xq"?, "dnxProfile":"lb|sq|hq|hqx"?, "apvProfile":…, "h264Profile":"baseline|main|high|high10"?, "h264IntraOnly":bool=false, "mxfVideoCodec":"dnxhr|proRes|h264"?, "sequence":id?, "range":"entire|inOut|workArea|custom"?, "startSeconds":f64?, "endSeconds":f64?, "wait":bool=false}`
```jsonl
{"id":"file.exportMedia","params":{"path":"/abs/out.mp4","format":"h264","wait":true}}
{"id":"file.exportMedia","params":{"path":"/abs/preview.mp4","format":"h264","range":"custom","startSeconds":0,"endSeconds":10,"wait":true}}
{"id":"file.exportMedia","params":{"path":"/abs/burn.mp4","format":"h264","burnCaptions":true,"scale":0.5,"wait":true}}
```
`wait:true` blocks until the file is written. In a `run` script the CLI forces `wait:true` unless you
say `false`. `alpha:true` with `format:"prores"` and `proresProfile:"4444"` writes transparency.

### Export from the shell (simplest)
```sh
$FC --project p.fcproj export out.mp4                                # format from the extension
$FC --project p.fcproj export out.mp4 --preset "YouTube 1080p Full HD"
$FC --project p.fcproj export preview.mp4 --start 0 --end 10         # 10 s preview
$FC --project p.fcproj export out.mov --preset "Apple ProRes 422 HQ" --scale 0.5
$FC --project p.fcproj export --list-presets youtube                 # find preset names
```
This build lists 45 presets. Verified names: `YouTube 1080p Full HD` (1920×1080 H.264),
`YouTube 2160p 4K Ultra HD`, `YouTube Shorts 1080×1920`, `Vimeo 1080p Full HD`, `TikTok 1080×1920`,
`Instagram Reels 1080×1920`, `Apple ProRes 422 HQ`, `Apple ProRes 4444`, `Apple ProRes 4444 with Alpha`,
`PNG Sequence`.

### Export queue and jobs
| id | params |
|---|---|
| `export.queue.add` | `{…export settings, "path":str\|dir?, "sequences":[id]?, "ranges":[range]?, "start":bool?, "wait":bool?}` |
| `export.queue.list` / `export.queue.start` / `export.queue.stop` / `export.queue.cancel` | `{}` / ids |
| `jobs.list` | `{}` |
| `jobs.cancel` | `{"job": id}` |
| `file.exportFrame` | `{"path":str?, "format":"png\|jpeg\|tiff\|bmp"?, "depth":8\|16?, "import":bool?, "target":"source\|program"?, "item":id?, "sequence":id?, "time":ticks?}` |

`jobs.list` is how you watch a background export: each job has `kind`, `progress`, `etaSeconds`,
`finished` and `result`.

---

## 12. Render and inspect

```sh
# one PNG of the program at a time, in seconds
$FC --project p.fcproj render --seconds 3.5 --out frame.png [--scale 0.5]

# JSON state
$FC --project p.fcproj inspect project
$FC --project p.fcproj inspect sequence
$FC --project p.fcproj exec state.inspect '{}'
$FC --project p.fcproj exec jobs.list '{}'
```

| id | params |
|---|---|
| `project.inspect` | `{}` |
| `sequence.inspect` | `{"item": id?}` |
| `state.inspect` | `{}` |
| `effects.list` | `{"kind":"Video"\|"Audio"\|"VideoTransition"\|"AudioTransition"?, "folder":str?, "detail":bool?}` |
| `jobs.list` | `{}` |
| `file.exportFrame` | see §11 |
| `markers.exportCsv` | `{"path": str}` |

`render` and `exportFrame` are read-only: they leave the playhead and selection as they were.

---

## 13. Gotchas, all found by testing this build

1. `timeline.place {"time": {"seconds": 4}}` is ignored. Use `"seconds": 4` or a tick number.
2. A clip with sound comes back as two linked ids (`{"clips":[11,12]}`). Trim and move the picture
   clip with `"linked": true`, or name both.
3. `effect` accepts an id (`lumetri`) or an index (`3`). Ids are stable across saves; indexes are not.
4. `run` stops at the first failing line and does **not** save. Add `--keep-going` to save the lines
   that pass.
5. Offline media exports as placeholder frames and exits `1` after writing the file.
6. Two `run`s that save the same project take turns; run different projects in parallel instead.
7. `sequence.inspect` has no list of transitions in this build; it only carries
   `transitionSelection`. Keep the id that `sequence.applyVideoTransition` returns.
8. Selection-scoped commands fail until something is selected, e.g. `timeline.delete` with no
   arguments answers `command edit.clear is not available right now: nothing selected`. Pass
   `clips`/`items`.
9. `sequence.lift` and `sequence.extract` need an In or Out point first: without one they answer
   `mark an In or Out point first`.

---

## 14. What was run against this binary

Run on FilmCraft 0.21.1, Linux x86_64, with a 30 fps 640×360 project.

Ran and produced the result shown in this file: `file.newProject`, `file.newSequence`, `file.import`,
`file.importImageSequence`, `media.status`, `media.relink`, `timeline.place` (V1, V2, A1, `new`),
`timeline.trim` (regular, ripple, `linked`), `timeline.razor` (`clip` and `track`),
`sequence.addEdit`, `sequence.applyVideoTransition` (`cross_dissolve`, `film_dissolve`,
`additive_dissolve`, `blur_dissolve`, `shape_dissolve`, label form `Cross Dissolve`),
`sequence.setTransition`, `sequence.removeTransition`, `trim.applyDefaultTransition`,
`sequence.applyAudioTransition`, `effects.apply`, `effects.setParam` (by id and by index, static and
keyframed), `effects.setInterpolation`, `lumetri.applyPreset`, `lumetri.presets`, `clip.audioGain`,
`mixer.setValue`, `mixer.inspect`, `markers.add`, `markers.goNext`, `markers.exportCsv`,
`graphics.newText`, `graphics.set`, `graphics.setText`, `captions.import`, `captions.list`,
`captions.setStyle`, `captions.setText`, `captions.setTimes`, `captions.export`,
`sequence.addTracks`, `file.newColorMatte`, `file.newAdjustmentLayer`, `file.newBarsAndTone`,
`file.newBlackVideo`, `file.exportMedia` (plain, `preset`, custom range, `scale`, `burnCaptions`,
ProRes 4444 with `alpha` and `captionSidecar`), and the CLI `export` with `--preset`, `--start/--end`,
`--scale`, `--no-audio`, `--list-presets`, plus `render`, `inspect`, `commands`, `describe`.

Ran but reported no number, so only "it works" is proven: `timeline.roll` (with handles),
`timeline.slide`, `timeline.slip`, `edit.rippleDelete`.

**Not run in this build** (params come from `describe` only): `timeline.move`, `timeline.rateStretch`,
`timeline.selectGap`, `sequence.lift` / `sequence.extract` (they refused without a mark),
`edit.rippleDeleteHead`, `clip.speedDuration`, `clip.extractAudio`, `clip.scaleToFrameSize`,
`clip.nest`, `essentialSound.set`, `sequence.normalizeMixTrack`, `lumetri.setInputLut`,
`lumetri.setLook`, `lut.import`, `color.spaces`, `sequence.colorSettings`, `export.queue.*`,
`jobs.list`, `file.exportFrame`, `markers.edit`, `markers.addRange`, `markers.delete`,
`captions.newTrack`, `captions.add`, `sequence.closeGap` (refused: no gap to close).
