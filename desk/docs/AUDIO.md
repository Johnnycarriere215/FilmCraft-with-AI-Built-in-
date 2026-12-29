# Audio for agents

How to mix a project's sound with the desk: dialogue, a music bed, ducking, track levels and the
checks that prove the mix is right. Every command here exists in FilmCraft 0.21.1 and the numbers
marked *Measured* were run on this computer.

## 1. The model, in one page

- **Tracks.** `A1`, `A2`, … hold the sound clips. `S1`, `S2`, … are submixes. `Mix` is the master.
- **Two gains on every clip.** `clip.audioGain` sets the clip's own gain in dB. The clip's `volume`
  effect has a `level` lane in dB, and this lane carries fades and ducking. Both apply, in that
  order.
- **The track fader.** `mixer` lane `volume` is the track's fader, one more gain in the chain.
- **Essential Sound.** Each clip can carry an audio type: `dialogue`, `music`, `sfx` or `ambience`.
  The type turns on loudness match, repair and ducking for that clip.
- **Ducking.** `essentialSound.generateDucking` writes `volume` `level` keyframes on the music clip.
  It **replaces** the level keyframes that were already there.

Chain for a music clip: clip gain + volume level keys + track fader + master fader.

## 2. One command that mixes a project

```sh
bin/fc-mix --project my-video
bin/fc-mix --project my-video --music-db -22 --duck 12 --dialogue-target -14
bin/fc-mix --project my-video --dialogue A1 --music A2 --measure
bin/fc-mix --project my-video --dry-run          # show the steps, change nothing
```

What it does, in order:

1. Tags the dialogue clips `dialogue` and matches their loudness to the target.
2. Tags the music clips `music` and sets the bed level with `clip.audioGain`.
3. Sets the ducking: `reduceDb` = `--duck`, `sensitivity`, `fadeS`, against `dialogue`.
4. Generates the ducking keyframes.
5. Prints what it did. With `--measure` it also exports a WAV and reports LUFS and true peak.

Options: `--music-db` (default −20), `--dialogue-target` (default −16 LUFS), `--duck` (default 9),
`--sensitivity` (0–10, default 5), `--fade` (seconds, default 0.2), `--master-db`, `--no-match`,
`--no-duck`.

The answer, from a run on a 6 s test sequence:

```json
{
 "dialogue": {"track": "A1", "clips": [10]},
 "music": {"track": "A2", "clips": [11]},
 "musicDb": -20.0,
 "duckedDb": -29.0,
 "match": [{"clip": 10, "measuredLufs": -22.58, "targetLufs": -16.0, "gainDb": 6.58}],
 "gainDb": [{"clip": 11, "gainDb": -20.0}],
 "duck": {"regions": [[0.0, 1.43], [1.98, 3.44], [3.99, 5.44]],
          "keyframes": 11, "lowestDb": -9.0, "highestDb": 0.0},
 "loudness": {"integratedLufs": -13.0, "rangeLu": 1.2, "truePeakDb": -10.9}
}
```

`match` is the loudness match. `duck.regions` are the seconds where the dialogue plays. `keyframes`
is how many level keys the duck wrote.

## 3. Levels that work

| Sound | Target | How |
|---|---|---|
| Dialogue | −16 LUFS, peak under −3 dBFS | `essentialSound.autoMatch` |
| Music bed | −18 to −24 dB under the dialogue | `clip.audioGain mode:"set", db:-20` |
| Music under dialogue | 6 to 12 dB lower, 0.2 s fades | `essentialSound.generateDucking` |
| Master for the web | −14 LUFS integrated, true peak ≤ −1 dBTP | `--master-db` then `--measure` |
| Broadcast | −23 LUFS (EBU R128) | `--dialogue-target` and `--master-db` |

*Measured* on the test sequence, music gain −20 dB, duck 9 dB, fade 0.2 s:

- music only, in a gap: **−41.5 dB** mean
- music only, under dialogue: **−50.1 dB** mean — 8.6 dB lower, the duck with its fades
- full mix: **−13.0 LUFS** integrated, 1.2 LU range, true peak **−10.9 dBFS**

## 4. Recipes

### 4.1 Set a clip's level

```jsonl
{"id":"clip.audioGain","params":{"clips":[15],"mode":"set","db":-18}}
{"id":"clip.audioGain","params":{"clips":[15,16],"mode":"adjust","db":-3}}
{"id":"clip.audioGain","params":{"clips":[15],"mode":"normalizeMax","db":-6}}
```

`normalizeMax` moves the loudest clip to `db`. `normalizeAll` sets each clip so each peaks at `db`.
`clip.audioPeak` reads the peaks without changing anything.

### 4.2 Tag and match dialogue

```jsonl
{"id":"essentialSound.setType","params":{"clips":[10],"type":"dialogue"}}
{"id":"essentialSound.autoMatch","params":{"clips":[10],"target":-16}}
```

`autoMatch` skips a clip with no type and says `"skipped": "no audio type"`. It measures each clip
and writes one match gain per clip, in one undo step. Repair after the type is set:

```jsonl
{"id":"essentialSound.set","params":{"clips":[10],"values":{"repair.noise.on":true,"repair.noise.amount":6}}}
```

### 4.3 Music bed with ducking, step by step

```jsonl
{"id":"essentialSound.setType","params":{"clips":[11],"type":"music"}}
{"id":"clip.audioGain","params":{"clips":[11],"mode":"set","db":-20}}
{"id":"essentialSound.set","params":{"clips":[11],"values":{
  "volume.levelDb":0, "ducking.reduceDb":-9, "ducking.sensitivity":5,
  "ducking.fadeS":0.2, "ducking.against":["dialogue"], "ducking.againstUntyped":false}}}
{"id":"essentialSound.generateDucking","params":{"clips":[11]}}
```

- `ducking.fadeS` is **seconds**. The panel shows milliseconds, so 200 ms is `0.2` here.
- `ducking.against` holds the types that push the music down.
- The duck's keys are relative to the clip's `volume` level, so set `volume.levelDb` to the level you
  want in the gaps (0 leaves the clip gain alone) **before** generating.
- Run `generateDucking` again after you change the level, or the new keys follow the old ones.

### 4.4 Track faders and automation

```jsonl
{"id":"mixer.setStrip","params":{"strip":"A1","volumeDb":-6,"pan":-10}}
{"id":"mixer.setStrip","params":{"strip":"A2","muted":true}}
{"id":"mixer.setValue","params":{"strip":"Mix","lane":"volume","value":-3}}
{"id":"mixer.inspect","params":{}}
```

`mixer.setStrip` takes `name`, `volumeDb`, `pan`, `muted`, `solo`, `recordArm`, `soloSafe`, `mode`,
`output`, `inputMap` and `channels`, and returns the strip after the change. Lanes for `setValue`
and `touch` are `volume`, `pan`, `mute`, `send.<i>.level` and `fx.<slot>.<param>`.

To ride a fader like a person would (a recorded pass):

```jsonl
{"id":"mixer.recordStart","params":{}}
{"id":"mixer.touch","params":{"strip":"A1","lane":"volume","value":-9,"time":0}}
{"id":"mixer.touch","params":{"strip":"A1","lane":"volume","value":-5,"time":508032000000}}
{"id":"mixer.release","params":{"strip":"A1","lane":"volume","time":1016064000000}}
{"id":"mixer.recordStop","params":{}}
```

`touch` moves the value while the control is held; `release` lets go, which records the end of the
pass. `mixer.release` with `"cancel":true` drops the pass. This pass was not run for this file: its
parameters are the ones the three commands list, and `mixer_tests` covers the behaviour.

### 4.5 Check the mix

Do not trust levels by eye. Measure them:

```sh
bin/fc-mix --project my-video --measure
```

Or by hand:

```sh
./.tools/bin/filmcraft-cli --project projects/my-video/project.fcproj export /tmp/mix.wav
ffmpeg -hide_banner -i /tmp/mix.wav -af ebur128=peak=true:framelog=quiet -f null - 2>&1 | grep -E "I:|LRA:|Peak:"
ffmpeg -hide_banner -ss 2 -t 1 -i /tmp/mix.wav -af volumedetect -f null - 2>&1 | grep mean_volume
```

To hear one track alone, mute the other one, export again, then unmute:

```sh
./.tools/bin/filmcraft-cli --project projects/my-video/project.fcproj --save exec mixer.setStrip '{"strip":"A1","muted":true}'
```

## 5. Mistakes to avoid

- **`autoMatch` before the type** does nothing for that clip.
- **Ducking replaces level keys.** A fade written first is gone after `generateDucking`. Write fades
  after the duck if you need both.
- **`ducking.fadeS` in seconds**, not milliseconds.
- **Clip gain and the volume lane stack.** A bed at −20 dB with a −9 dB duck plays at −29 dB.
- **The type decides ducking.** Untyped clips trigger the duck only when `ducking.againstUntyped`
  is true.
- **Ids come from the last call.** `sequence.inspect` lists `audio[].items[].clip`; use those ids.
- **A silent clip is not matched.** `autoMatch` reports `"skipped": "silent"`.

## 6. What was verified

Run on this computer, 6 s sequence, 30 fps, one dialogue clip on A1 and one music clip on A2:
`essentialSound.setType` (dialogue, music), `essentialSound.autoMatch` (measured −22.58 LUFS, gain
+6.58 dB to −16), `essentialSound.set` (`volume.levelDb`, `ducking.*`), `essentialSound.generateDucking`
(3 speech regions, 11 keys, −9 dB), `clip.audioGain` (set), `mixer.setStrip` (mute, unmute),
`mixer.inspect`, and `bin/fc-mix` with `--dry-run` and `--measure`. Levels measured with
`volumedetect` and `ebur128` on an exported WAV, as in §3.

Not checked: a recorded automation pass (`mixer.recordStart` … `mixer.recordStop`), 5.1 strips and
the 5.1 panner, submix routing with `mixer.setStrip output`, sends, `solo`, the Audio Clip Mixer
(`clipMixer.set`), the repair and clarity keys of `essentialSound.set`, `--master-db` applied (only
the dry run was seen), and ducking against `sfx` or `ambience`.

## 7. Promo sound pass (`bin/fc-sound`)

Promo videos have no dialogue, so the mix is music plus a few short cues. `bin/fc-sound` builds that
mix offline: it synthesizes each cue from a JSON cue sheet, mixes it over a music track, ducks the
music 3 dB for 140 ms around each `thud`, adds short fades and gentle filtering, and runs two-pass
`loudnorm` to -14 LUFS and -1.5 dBTP target (final true peak stays under -1 dBTP). Output is a
48 kHz 24-bit stereo WAV. It prints a JSON report with the cue list, cue types and measured loudness.

Cue sheet (`gfx/cues/desk-film.json`):

```json
[
  {"t": 0.12, "type": "whoosh", "gain": 0.24, "pan": -0.1},
  {"t": 1.00, "type": "thud", "gain": 0.40},
  {"t": 1.90, "type": "snip", "gain": 0.72, "pan": 0.12}
]
```

Cue types: `tick`, `key`, `snip`, `pop`, `thud`, `whoosh`, `riser`. `t` is seconds, `gain` is
0..1, `pan` is -1..1 (optional).

```sh
bin/fc-sound --music gfx/music/desk-studio.mp3 --cues gfx/cues/desk-film.json --duration 12 --out /tmp/desk-film.wav
bin/fc-sound --music gfx/music/desk-vertical.mp3 --cues gfx/cues/desk-film-vertical.json --duration 8 --out /tmp/desk-film-vertical.wav
```

Sync cues to the picture: whoosh on a scene change, thud on a landed headline, snip on the cut, pop
on the title clip, tick on the music duck. Then pass the mastered WAV to the renderer with
`--audio=/tmp/desk-film.wav`.

Verified on this computer: the 12 s DeskFilm mix measured -13.94 LUFS integrated with true peak
-1.47 dB; the 8 s vertical mix measured -14.12 LUFS with true peak -1.34 dB. Cue RMS against a
music-only render (24-bit WAV decoded directly): DeskFilm thud at 1.0 s 0.217 vs 0.051, pop at
2.8 s 0.222 vs 0.160; vertical pop at 2.8 s 0.113 vs 0.004 and thud at 4.0 s 0.283 vs 0.185.
Not checked: listening by ear. The levels and cue presence above are measured, not heard.
