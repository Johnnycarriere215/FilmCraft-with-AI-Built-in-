#!/usr/bin/env python3
"""Background music for a FilmCraft project.

Downloads a track (a direct Newgrounds audio link, or any direct audio URL), imports it into
`projects/<slug>/media/`, places it on A1, sets its level and fades it out, in one step.

    bin/fc-music --project my-video --url https://audio.ngfiles.com/1061000/1061656_cYsmix---Freya.mp3
    bin/fc-music --project my-video --file ~/Music/track.mp3 --db -18 --fade 2

A Newgrounds track page (newgrounds.com/audio/listen/<id>) answers 403 to scripts. Open the page,
right-click the player and copy the audio address (`https://audio.ngfiles.com/...mp3`), or use the
Download button and pass the file with `--file`. Both work.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fc_desk  # noqa: E402
from fc_desk import DeskError, PROJECTS, engine_commands, import_media  # noqa: E402

TICKS = 254_016_000_000
AUDIO_SUFFIXES = {".mp3", ".wav", ".ogg", ".m4a", ".flac", ".aac", ".opus"}
UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"


def _clean(name: str) -> str:
    """A file name safe on every system: letters, digits and dashes."""
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-") or "music"


def _download(url: str, dest: Path) -> None:
    """Downloads the audio at `url` into `dest`."""
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    try:
        with urllib.request.urlopen(req, timeout=120) as answer:
            kind = answer.headers.get("Content-Type", "")
            if not (kind.startswith("audio/") or kind in ("application/octet-stream", "binary/octet-stream")):
                raise DeskError(f"this link is not an audio file ({kind or 'no type'}); give a direct .mp3 link, or a file with --file")
            with open(dest, "wb") as out:
                shutil.copyfileobj(answer, out)
    except urllib.error.HTTPError as error:
        if "newgrounds.com/audio/listen/" in url and error.code in (403, 401):
            raise DeskError(
                "Newgrounds blocks scripts on its track pages. Open the page, right-click the player, "
                "copy the audio address (https://audio.ngfiles.com/...mp3) and use that link, or download "
                "the track and pass the file with --file"
            ) from None
        raise DeskError(f"download failed: HTTP {error.code}") from None
    except urllib.error.URLError as error:
        raise DeskError(f"download failed: {error.reason}") from None
    if dest.stat().st_size < 1024:
        dest.unlink(missing_ok=True)
        raise DeskError("the download is empty")


def _seconds(path: Path) -> float:
    """The track's length in seconds, from ffprobe."""
    try:
        done = subprocess.run(
            ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", str(path)],
            capture_output=True, text=True, timeout=60,
        )
        return float(done.stdout.strip())
    except (OSError, ValueError):
        raise DeskError(f"could not read the length of {path.name}; is ffprobe installed?") from None


def _first_audio_track(slug: str) -> str:
    """`A1` when the sequence has an audio track, else a new one."""
    sequence = fc_desk.inspect_project(slug, "sequence")
    audio = sequence.get("audio", []) if isinstance(sequence, dict) else []
    return "A1" if audio else "new"


def add_music(project: str, *, path: Path | None, url: str | None, name: str | None,
              db: float, fade: float, fade_in: float, start: float, dry_run: bool) -> dict:
    meta = fc_desk.project_meta(project)
    slug = meta["slug"]
    media = PROJECTS / slug / "media"
    media.mkdir(parents=True, exist_ok=True)

    if path is not None:
        source = Path(path).expanduser().resolve()
        if not source.exists():
            raise DeskError(f"no such file: {source}")
        if source.suffix.lower() not in AUDIO_SUFFIXES:
            raise DeskError(f"{source.name} is not an audio file ({', '.join(sorted(AUDIO_SUFFIXES))})")
        track = name or source.stem
        dest = media / f"music-{_clean(track)}{source.suffix.lower()}"
        if not dest.exists():
            shutil.copy2(source, dest)
    elif url is not None:
        link = urllib.parse.urlparse(url).path
        suffix = Path(link).suffix.lower() or ".mp3"
        if suffix not in AUDIO_SUFFIXES:
            raise DeskError("the link must end in an audio file name (.mp3, .wav, .ogg …), or give a file with --file")
        track = name or Path(link).stem
        dest = media / f"music-{_clean(track)}{suffix}"
        if not dest.exists():
            _download(url, dest)
    else:
        raise DeskError("give --url or --file")

    seconds = _seconds(dest)
    steps = []
    if not dry_run:
        imported = import_media(slug, [str(dest)])
        item = imported["items"][0]["item"]
        steps.append({"id": "timeline.place", "params": {
            "item": item, "track": _first_audio_track(slug), "seconds": start, "video": False, "audio": True}})
        placed = engine_commands(slug, steps)
        clip = _clip_of(placed)
        steps = []
        if db is not None:
            steps.append({"id": "clip.audioGain", "params": {"clips": [clip], "mode": "set", "db": db}})
        length = min(seconds, 36000.0)
        if fade_in and fade_in > 0:
            steps.append(_level(clip, 0.0 if start <= 0 else start, -60))
            steps.append(_level(clip, start + fade_in, 0))
        if fade and fade > 0:
            fade = min(fade, length)
            steps.append(_level(clip, max(start, start + length - fade), 0))
            steps.append(_level(clip, start + length, -60))
        if steps:
            engine_commands(slug, steps)
    summary = {
        "ok": True,
        "project": slug,
        "file": str(dest),
        "seconds": round(seconds, 3),
        "levelDb": db,
        "fadeOutSeconds": fade,
        "fadeInSeconds": fade_in,
        "start": start,
        "dryRun": dry_run,
        "steps": steps if dry_run else None,
    }
    return summary


def _level(clip: int, at: float, db: float) -> dict:
    return {"id": "effects.setParam", "params": {
        "clip": clip, "effect": "volume", "param": "level",
        "value": db, "time": int(round(at * TICKS)), "keyframe": True}}


def _clip_of(result: dict) -> int:
    for line in result.get("results", []):
        if line.get("ok") and isinstance(line.get("result"), dict) and line["result"].get("clips"):
            return int(line["result"]["clips"][0])
    raise DeskError(f"the track did not land on the timeline: {json.dumps(result)[:400]}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Add background music to a FilmCraft project.")
    parser.add_argument("--project", required=True, help="the project slug")
    parser.add_argument("--url", help="a direct audio link (Newgrounds: https://audio.ngfiles.com/...mp3)")
    parser.add_argument("--file", help="an audio file on this computer")
    parser.add_argument("--name", help="the track name to keep in media/")
    parser.add_argument("--db", type=float, default=-18.0, help="the music level in dB (default -18)")
    parser.add_argument("--fade", type=float, default=2.0, help="fade out, seconds (default 2)")
    parser.add_argument("--fade-in", type=float, default=0.0, help="fade in, seconds (default 0)")
    parser.add_argument("--start", type=float, default=0.0, help="where the music starts, seconds")
    parser.add_argument("--dry-run", action="store_true", help="show the plan, change nothing")
    args = parser.parse_args()
    if bool(args.url) == bool(args.file):
        parser.error("give one of --url or --file")
    try:
        summary = add_music(args.project, path=Path(args.file) if args.file else None, url=args.url,
                            name=args.name, db=args.db, fade=args.fade, fade_in=args.fade_in,
                            start=args.start, dry_run=args.dry_run)
    except DeskError as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    print(json.dumps(summary, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
