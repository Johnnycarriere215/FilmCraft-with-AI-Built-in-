#!/usr/bin/env python3
"""Mix a FilmCraft project's audio: dialogue level, music bed and ducking, in one step.

The script tags the dialogue clips, matches their loudness, sets the music bed's level and makes
the music drop under the dialogue. It prints what it changed, so the caller can check the numbers.

    bin/fc-mix --project my-video
    bin/fc-mix --project my-video --music-db -22 --duck 12 --dialogue-target -14
    bin/fc-mix --project my-video --dialogue A1 --music A2 --measure
    bin/fc-mix --project my-video --dry-run        # show the steps, change nothing

Track names are `A1`, `A2`, ... or the track's own name (`Audio 1`). The defaults are A1 for the
dialogue and A2 for the music. Values are in dB or LUFS, as `docs/AUDIO.md` explains.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fc_desk  # noqa: E402
from fc_desk import DeskError, engine_commands, inspect_project  # noqa: E402

# A bed at -20 dB, ducked by 9 dB under dialogue, is the desk's starting point.
MUSIC_DB = -20.0
DIALOGUE_TARGET = -16.0
DUCK_DB = 9.0
SENSITIVITY = 5.0
FADE_S = 0.2


def _tracks(sequence: dict) -> list[dict]:
    """The active sequence's audio tracks: their ref (`A1`), name and clip ids."""
    out = []
    for at, track in enumerate(sequence.get("audio") or []):
        clips = [int(c["clip"]) for c in (track.get("items") or []) if c.get("clip") is not None]
        out.append({"ref": f"A{at + 1}", "name": track.get("name") or f"Audio {at + 1}", "clips": clips})
    return out


def _resolve(which: str, tracks: list[dict], what: str) -> dict:
    """The track `which` names: its ref (`A1`) or its name (`Audio 1`), ignoring case."""
    for track in tracks:
        if which.lower() in (track["ref"].lower(), track["name"].lower()):
            return track
    names = ", ".join(f"{t['ref']} ({t['name']})" for t in tracks) or "none"
    raise DeskError(f"no audio track `{which}` for the {what}; the sequence has: {names}")


def _steps(dialogue: list[int], music: list[int], *, music_db: float, target: float, duck: float,
           sensitivity: float, fade: float, no_match: bool, no_duck: bool, master_db: float | None) -> list[dict]:
    steps = []
    if dialogue and not no_match:
        steps.append({"id": "essentialSound.setType", "params": {"clips": dialogue, "type": "dialogue"}})
        steps.append({"id": "essentialSound.autoMatch", "params": {"clips": dialogue, "target": target}})
    if music:
        steps.append({"id": "essentialSound.setType", "params": {"clips": music, "type": "music"}})
        steps.append({"id": "clip.audioGain", "params": {"clips": music, "mode": "set", "db": music_db}})
        if not no_duck:
            steps.append({"id": "essentialSound.set", "params": {"clips": music, "values": {
                # A level of 0 on the clip's volume lane keeps the bed at its gain; the duck keys
                # are written relative to it.
                "volume.levelDb": 0.0,
                "ducking.reduceDb": -abs(duck),
                "ducking.sensitivity": sensitivity,
                "ducking.fadeS": fade,
                "ducking.against": ["dialogue"],
                "ducking.againstUntyped": False,
            }}})
            steps.append({"id": "essentialSound.generateDucking", "params": {"clips": music}})
    if master_db is not None:
        steps.append({"id": "mixer.setStrip", "params": {"strip": "Mix", "volumeDb": master_db}})
    return steps


def _result(results: list[dict], command: str) -> dict | None:
    """The first answer of `command` in a run's results."""
    for line in results:
        if line.get("ok") and line.get("id") == command:
            return line.get("result") or {}
    return None


def _measure(slug: str) -> dict:
    """The mix's loudness and peak, from a WAV the engine writes and ffmpeg reads."""
    with tempfile.TemporaryDirectory() as folder:
        wav = Path(folder) / "mix.wav"
        done = fc_desk._run([fc_desk.FC_CLI, "--project", fc_desk._fcproj(slug), "export", str(wav)], timeout=1800)
        if done.returncode != 0 or not wav.exists():
            raise DeskError(f"the mix did not export: {(done.stderr or done.stdout).strip()[:400]}")
        meter = subprocess.run(
            ["ffmpeg", "-hide_banner", "-nostats", "-i", str(wav), "-af", "ebur128=peak=true:framelog=quiet", "-f", "null", "-"],
            capture_output=True, text=True, timeout=600,
        )
    text = meter.stderr
    def last(pattern: str) -> float | None:
        found = re.findall(pattern, text)
        return float(found[-1]) if found else None
    return {
        "integratedLufs": last(r"I:\s*(-?\d+(?:\.\d+)?) LUFS"),
        "rangeLu": last(r"LRA:\s*(-?\d+(?:\.\d+)?) LU"),
        "truePeakDb": last(r"Peak:\s*(-?\d+(?:\.\d+)?) dBFS"),
    }


def mix(project: str, *, dialogue_track: str, music_track: str, music_db: float, target: float,
        duck: float, sensitivity: float, fade: float, master_db: float | None, no_match: bool,
        no_duck: bool, dry_run: bool, measure: bool) -> dict:
    meta = fc_desk.project_meta(project)
    slug = meta["slug"]
    sequence = inspect_project(slug, "sequence")
    tracks = _tracks(sequence)
    dialogue = _resolve(dialogue_track, tracks, "dialogue")
    music = _resolve(music_track, tracks, "music")
    if not dialogue["clips"]:
        raise DeskError(f"the dialogue track {dialogue['ref']} ({dialogue['name']}) has no clip")
    if not music["clips"]:
        raise DeskError(f"the music track {music['ref']} ({music['name']}) has no clip")
    if dialogue["ref"] == music["ref"]:
        raise DeskError("the dialogue and the music are on the same track; give --music another track")

    steps = _steps(dialogue["clips"], music["clips"], music_db=music_db, target=target, duck=duck,
                   sensitivity=sensitivity, fade=fade, no_match=no_match, no_duck=no_duck,
                   master_db=master_db)
    report: dict = {
        "ok": True,
        "project": slug,
        "dialogue": {"track": dialogue["ref"], "name": dialogue["name"], "clips": dialogue["clips"]},
        "music": {"track": music["ref"], "name": music["name"], "clips": music["clips"]},
        "musicDb": music_db,
        "duckedDb": None if no_duck else round(music_db - abs(duck), 2),
        "dryRun": dry_run,
        "steps": steps if dry_run else None,
    }
    if dry_run:
        return report

    run = engine_commands(slug, steps)
    if not run.get("ok"):
        raise DeskError(f"the mix stopped: {json.dumps(run.get('errors') or run)[:500]}")
    results = run.get("results") or []

    matched = _result(results, "essentialSound.autoMatch")
    if matched:
        report["match"] = matched.get("clips")
    gained = _result(results, "clip.audioGain")
    if gained:
        report["gainDb"] = gained.get("gainDb")
    ducked = _result(results, "essentialSound.generateDucking")
    if ducked:
        clip = (ducked.get("clips") or [{}])[0]
        keys = clip.get("keyframes") or []
        report["duck"] = {
            "regions": clip.get("regions") or [],
            "keyframes": len(keys),
            "lowestDb": min((k.get("levelDb", 0.0) for k in keys), default=None),
            "highestDb": max((k.get("levelDb", 0.0) for k in keys), default=None),
            "replacedKeyframes": len(clip.get("replacedKeyframes") or []),
        }
    if measure:
        report["loudness"] = _measure(slug)
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description="Mix a FilmCraft project's audio: dialogue, music bed and ducking.")
    parser.add_argument("--project", required=True, help="the project slug")
    parser.add_argument("--dialogue", default="A1", help="the dialogue track: A1, A2 … or its name (default A1)")
    parser.add_argument("--music", default="A2", help="the music track: A1, A2 … or its name (default A2)")
    parser.add_argument("--music-db", type=float, default=MUSIC_DB, help=f"the music bed level in dB (default {MUSIC_DB:g})")
    parser.add_argument("--dialogue-target", type=float, default=DIALOGUE_TARGET, help=f"the dialogue loudness in LUFS (default {DIALOGUE_TARGET:g})")
    parser.add_argument("--duck", type=float, default=DUCK_DB, help=f"how far the music drops under dialogue, dB (default {DUCK_DB:g})")
    parser.add_argument("--sensitivity", type=float, default=SENSITIVITY, help=f"ducking trigger sensitivity, 0-10 (default {SENSITIVITY:g})")
    parser.add_argument("--fade", type=float, default=FADE_S, help=f"ducking fade, seconds (default {FADE_S:g})")
    parser.add_argument("--master-db", type=float, help="set the Mix fader too, dB (default: leave it)")
    parser.add_argument("--no-match", action="store_true", help="leave the dialogue levels alone")
    parser.add_argument("--no-duck", action="store_true", help="set the bed level but do not duck it")
    parser.add_argument("--dry-run", action="store_true", help="show the steps, change nothing")
    parser.add_argument("--measure", action="store_true", help="export a WAV and report its loudness and peak (slow)")
    args = parser.parse_args()
    try:
        summary = mix(
            args.project,
            dialogue_track=args.dialogue,
            music_track=args.music,
            music_db=args.music_db,
            target=args.dialogue_target,
            duck=args.duck,
            sensitivity=args.sensitivity,
            fade=args.fade,
            master_db=args.master_db,
            no_match=args.no_match,
            no_duck=args.no_duck,
            dry_run=args.dry_run,
            measure=args.measure,
        )
    except DeskError as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    print(json.dumps(summary, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
