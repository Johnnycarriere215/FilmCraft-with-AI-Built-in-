#!/usr/bin/env python3
"""Design and master a short promo mix: music bed, synced effects, loudness target.

Makes the sound pass for a short video in one command. It builds the effects from the cue
sheet, mixes them with the music, ducks the music under impact hits, and masters to
-14 LUFS with true peak at or below -1 dBTP at 48 kHz.

    bin/fc-sound --music gfx/music/track.mp3 --cues cues.json --duration 12 --out finished/mix.wav

A cue sheet is a JSON list. Each cue has a time in seconds, a type, a linear gain and an
optional pan (-1 left, 1 right):

    [
      {"t": 1.0, "type": "thud", "gain": 0.55},
      {"t": 1.9, "type": "snip", "gain": 0.5, "pan": 0.15},
      {"t": 4.0, "type": "whoosh", "gain": 0.3, "pan": 0.0}
    ]

Cue types: tick, key, snip, pop, thud, whoosh, riser. Use few, quiet cues: one for each
real on-screen event, and the loudest for the biggest moment. The mix is then rendered by
the graphics app with `filmcraft-gfx render ... --audio=finished/mix.wav`.
"""

from __future__ import annotations

import argparse
import array
import json
import math
import random
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

RATE = 48000
TARGET_I = -14.0
TARGET_TP = -1.5
TARGET_LRA = 7.0


class SoundError(Exception):
    pass


# ----------------------------- effects -----------------------------

def _seed(kind: str, index: int) -> random.Random:
    return random.Random(f"{kind}:{index}")


def _make_tick(rng: random.Random):
    """Tiny UI tick: a short filtered click for small state changes."""
    n = int(RATE * 0.018)
    out = []
    prev = 0.0
    for i in range(n):
        t = i / RATE
        x = rng.uniform(-1.0, 1.0)
        hp = x - prev
        prev = x
        env = math.exp(-t * 180.0) * (1.0 - math.exp(-t * 2200.0))
        ping = math.sin(2.0 * math.pi * 2300.0 * t) * math.exp(-t * 260.0) * 0.25
        out.append((hp * 0.45 + ping) * env)
    return out


def _make_key(rng: random.Random):
    """Keyboard key press: two soft micro-clicks, for typed command lines."""
    n = int(RATE * 0.045)
    out = [0.0] * n
    for start, amp, freq in ((0.0, 0.55, 1700.0), (0.013, 0.35, 1250.0)):
        s = int(start * RATE)
        prev = 0.0
        for i in range(s, min(n, s + int(RATE * 0.028))):
            t = (i - s) / RATE
            x = rng.uniform(-1.0, 1.0)
            hp = x - prev
            prev = x
            env = math.exp(-t * 260.0)
            out[i] += (hp * 0.5 + math.sin(2.0 * math.pi * freq * t) * 0.2) * env * amp
    return out


def _make_snip(rng: random.Random):
    """Razor cut: one clean high transient, the sound of an edit landing on a frame."""
    n = int(RATE * 0.05)
    out = []
    prev = 0.0
    for i in range(n):
        t = i / RATE
        x = rng.uniform(-1.0, 1.0)
        hp = x - prev
        prev = x
        env = math.exp(-t * 95.0) * (1.0 - math.exp(-t * 9000.0))
        ping = math.sin(2.0 * math.pi * 3900.0 * t) * math.exp(-t * 180.0) * 0.35
        out.append((hp * 0.55 + ping) * env)
    return out


def _make_pop(rng: random.Random):
    """Soft snap: a clip lands, short pitch drop and a little air."""
    n = int(RATE * 0.12)
    out = []
    phase = 0.0
    for i in range(n):
        t = i / RATE
        freq = 82.0 + 110.0 * math.exp(-t * 55.0)
        phase += 2.0 * math.pi * freq / RATE
        env = (1.0 - math.exp(-t * 900.0)) * math.exp(-t * 42.0)
        click = (rng.uniform(-1.0, 1.0)) * math.exp(-t * 700.0) * 0.12
        out.append(math.sin(phase) * env * 0.8 + click)
    return out


def _make_thud(rng: random.Random):
    """Low impact: a controlled sub hit for the drop or a headline landing."""
    n = int(RATE * 0.62)
    out = []
    phase = 0.0
    lp = 0.0
    for i in range(n):
        t = i / RATE
        freq = 44.0 + 26.0 * math.exp(-t * 18.0)
        phase += 2.0 * math.pi * freq / RATE
        env = (1.0 - math.exp(-t * 260.0)) * math.exp(-t * 7.5)
        body = math.sin(phase) * 0.9 + math.sin(2.0 * phase) * 0.12
        noise = rng.uniform(-1.0, 1.0)
        lp += (noise - lp) * 0.02
        thump = lp * math.exp(-t * 55.0) * 0.7
        out.append((body * env + thump) * 0.95)
    # short fade out at the tail
    tail = int(RATE * 0.06)
    for i in range(n - tail, n):
        out[i] *= max(0.0, (n - i) / tail)
    return out


def _make_whoosh(rng: random.Random, seconds: float = 0.42):
    """Short air sweep for a layout change. The peak sits at the cut."""
    n = int(RATE * seconds)
    out = []
    lp = 0.0
    lp2 = 0.0
    for i in range(n):
        u = i / n
        env = math.sin(math.pi * min(1.0, u * 1.06)) ** 2.2
        cutoff = 0.05 + 0.22 * math.sin(math.pi * u)
        x = rng.uniform(-1.0, 1.0)
        lp += (x - lp) * cutoff
        lp2 += (lp - lp2) * cutoff
        body = (lp - lp2 * 0.55) * env
        out.append(body)
    peak = max(1e-9, max(abs(v) for v in out))
    return [v / peak * 0.85 for v in out]


def _make_riser(rng: random.Random, seconds: float = 0.9):
    """Build-up into a drop: rising noise and a rising sine, cut clean at the end."""
    n = int(RATE * seconds)
    out = []
    lp = 0.0
    phase = 0.0
    for i in range(n):
        u = i / n
        env = (u ** 2.4) * (1.0 if u < 0.96 else max(0.0, (1.0 - u) / 0.04))
        x = rng.uniform(-1.0, 1.0)
        lp += (x - lp) * (0.04 + 0.18 * u)
        freq = 180.0 + 520.0 * (u ** 1.8)
        phase += 2.0 * math.pi * freq / RATE
        out.append((lp * 0.7 + math.sin(phase) * 0.25) * env)
    peak = max(1e-9, max(abs(v) for v in out))
    return [v / peak * 0.8 for v in out]


def _synth(kind: str, index: int, seconds: float | None = None):
    rng = _seed(kind, index)
    if kind == "tick":
        return _make_tick(rng)
    if kind == "key":
        return _make_key(rng)
    if kind == "snip":
        return _make_snip(rng)
    if kind == "pop":
        return _make_pop(rng)
    if kind == "thud":
        return _make_thud(rng)
    if kind == "whoosh":
        return _make_whoosh(rng, seconds or 0.42)
    if kind == "riser":
        return _make_riser(rng, seconds or 0.9)
    raise SoundError(f"unknown cue type '{kind}'; use tick, key, snip, pop, thud, whoosh or riser")


def _sfx_stem(cues: list[dict], duration: float, path: Path) -> None:
    """Write the stereo effect stem as 16-bit WAV at 48 kHz."""
    total = int(round((duration + 0.05) * RATE))
    left = array.array("f", [0.0]) * total
    right = array.array("f", [0.0]) * total
    for idx, cue in enumerate(cues):
        try:
            t = float(cue["t"])
            kind = str(cue["type"])
            gain = float(cue.get("gain", 0.5))
            pan = max(-1.0, min(1.0, float(cue.get("pan", 0.0))))
            seconds = cue.get("dur")
        except (KeyError, TypeError, ValueError) as error:
            raise SoundError(f"cue {idx} is malformed: {error}") from None
        samples = _synth(kind, idx, float(seconds) if seconds is not None else None)
        start = int(round(t * RATE))
        if start >= total:
            continue
        angle = (pan + 1.0) * math.pi * 0.25
        gl = math.cos(angle) * gain * 1.4142
        gr = math.sin(angle) * gain * 1.4142
        # whoosh sweeps across the stereo field
        sweep = kind == "whoosh"
        n = min(len(samples), total - start)
        for i in range(n):
            v = samples[i]
            if sweep:
                u = i / max(1, n - 1)
                a = (pan - 0.55 + 1.1 * u + 1.0) * math.pi * 0.25
                left[start + i] += v * math.cos(a) * gain * 1.4142
                right[start + i] += v * math.sin(a) * gain * 1.4142
            else:
                left[start + i] += v * gl
                right[start + i] += v * gr
    # soft clip the stem so summed cues never wrap
    pcm = array.array("h")
    for i in range(total):
        lv = max(-1.0, min(1.0, left[i]))
        rv = max(-1.0, min(1.0, right[i]))
        pcm.append(int(lv * 32767.0))
        pcm.append(int(rv * 32767.0))
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(RATE)
        wf.writeframes(pcm.tobytes())


def _run(cmd: list[str]) -> subprocess.CompletedProcess:
    done = subprocess.run(cmd, capture_output=True, text=True)
    if done.returncode != 0:
        tail = (done.stderr or done.stdout or "").strip().splitlines()[-4:]
        raise SoundError("ffmpeg failed: " + " | ".join(tail))
    return done


def _loudnorm_json(stderr: str) -> dict:
    start = stderr.rfind("{")
    end = stderr.rfind("}")
    if start < 0 or end <= start:
        raise SoundError("could not read the loudness measurement")
    return json.loads(stderr[start : end + 1])


def _measure(path: Path) -> dict:
    done = _run([
        "ffmpeg", "-hide_banner", "-i", str(path), "-af",
        f"loudnorm=I={TARGET_I}:TP={TARGET_TP}:LRA={TARGET_LRA}:print_format=json",
        "-f", "null", "-",
    ])
    data = _loudnorm_json(done.stderr)
    return {
        "integratedLufs": round(float(data.get("input_i", 0.0)), 2),
        "truePeakDb": round(float(data.get("input_tp", 0.0)), 2),
        "rangeLu": round(float(data.get("input_lra", 0.0)), 2),
    }


def design(music: Path, cues_path: Path | None, out: Path, duration: float,
           music_db: float = -1.5, hit_duck_db: float = 3.0, fade_out: float = 0.7,
           fade_in: float = 0.03) -> dict:
    if not music.exists():
        raise SoundError(f"music file not found: {music}")
    cues: list[dict] = []
    if cues_path is not None:
        if not cues_path.exists():
            raise SoundError(f"cue sheet not found: {cues_path}")
        try:
            cues = json.loads(cues_path.read_text())
        except json.JSONDecodeError as error:
            raise SoundError(f"cue sheet is not valid JSON: {error}") from None
        if not isinstance(cues, list):
            raise SoundError("cue sheet must be a JSON list of cues")
    probe = _run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", str(music)])
    try:
        music_len = float(probe.stdout.strip())
    except ValueError:
        raise SoundError("could not read the music length") from None
    if duration <= 0.0:
        duration = music_len
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="fc-sound-") as tmp:
        tmpdir = Path(tmp)
        sfx = tmpdir / "sfx.wav"
        _sfx_stem(cues, duration, sfx)
        premix = tmpdir / "premix.wav"
        fade_st = min(fade_out, duration * 0.45)
        music_chain = (
            f"[0:a]atrim=0:{duration:.3f},asetpts=PTS-STARTPTS,aresample={RATE},"
            f"aformat=sample_fmts=fltp:channel_layouts=stereo,"
            f"afade=t=in:st=0:d={fade_in:.3f},"
            f"afade=t=out:st={max(0.0, duration - fade_st):.3f}:d={fade_st:.3f},"
            f"volume={music_db:.2f}dB[m]"
        )
        sfx_chain = f"[1:a]atrim=0:{duration:.3f},asetpts=PTS-STARTPTS,aresample={RATE},aformat=sample_fmts=fltp:channel_layouts=stereo[s]"
        mix_rest = "amix=inputs=2:normalize=0:dropout_transition=0,highpass=f=28,lowpass=f=18500[pre]"
        hits = [float(c["t"]) for c in cues if c.get("type") == "thud" and float(c.get("gain", 0.5)) >= 0.3]
        if hit_duck_db > 0.0 and hits:
            # gentle duck: dip the music around each thud, with short fade edges
            windows = "+".join(
                f"clip((t-{max(0.0, t - 0.045):.3f})/0.03,0,1)*clip(({t + 0.30:.3f}-t)/0.14,0,1)"
                for t in hits
            )
            duck = f"volume='1-{hit_duck_db / 20.0:.4f}*min(1,{windows})':eval=frame"
            mix_m = f"[m]{duck}[md]"
        else:
            mix_m = "[m]anull[md]"
        filt = music_chain + ";" + sfx_chain + ";" + mix_m + ";[md][s]" + mix_rest
        _run([
            "ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
            "-i", str(music), "-i", str(sfx),
            "-filter_complex", filt, "-map", "[pre]",
            "-c:a", "pcm_s24le", "-ar", str(RATE), str(premix),
        ])
        # two-pass loudness normalisation to the delivery target
        first = _run([
            "ffmpeg", "-hide_banner", "-i", str(premix), "-af",
            f"loudnorm=I={TARGET_I}:TP={TARGET_TP}:LRA={TARGET_LRA}:print_format=json",
            "-f", "null", "-",
        ])
        m = _loudnorm_json(first.stderr)
        second_filter = (
            f"loudnorm=I={TARGET_I}:TP={TARGET_TP}:LRA={TARGET_LRA}"
            f":measured_I={m['input_i']}:measured_TP={m['input_tp']}:measured_LRA={m['input_lra']}"
            f":measured_thresh={m['input_thresh']}:offset={m['target_offset']}"
            ":linear=true:print_format=json"
        )
        done = _run([
            "ffmpeg", "-y", "-hide_banner", "-i", str(premix), "-af",
            second_filter + f",aresample={RATE}", "-ar", str(RATE),
            "-c:a", "pcm_s24le", str(out),
        ])
        try:
            applied = _loudnorm_json(done.stderr)
        except SoundError:
            applied = {}
    check = _measure(out)
    report = {
        "ok": True,
        "out": str(out),
        "durationSeconds": round(duration, 3),
        "music": str(music),
        "musicSeconds": round(music_len, 2),
        "musicGainDb": music_db,
        "hitDuckDb": hit_duck_db,
        "cues": len(cues),
        "cueTypes": sorted({str(c.get("type")) for c in cues}),
        "loudness": check,
        "normalizationType": applied.get("normalization_type"),
    }
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description="Design and master a promo mix: music bed, synced effects, loudness target.")
    parser.add_argument("--music", required=True, help="music bed file (mp3, wav, m4a ...)")
    parser.add_argument("--cues", help="JSON cue sheet with {t, type, gain, pan} entries")
    parser.add_argument("--out", required=True, help="output mastered WAV")
    parser.add_argument("--duration", type=float, default=0.0, help="length in seconds (default: the music length)")
    parser.add_argument("--music-db", type=float, default=-1.5, help="music level before the master, dB (default -1.5)")
    parser.add_argument("--hit-duck-db", type=float, default=3.0, help="dip the music around each thud, dB (default 3, 0 to disable)")
    parser.add_argument("--fade-out", type=float, default=0.7, help="end fade, seconds (default 0.7)")
    args = parser.parse_args()
    try:
        report = design(
            Path(args.music), Path(args.cues) if args.cues else None, Path(args.out),
            args.duration, music_db=args.music_db, hit_duck_db=args.hit_duck_db,
            fade_out=args.fade_out,
        )
    except SoundError as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    except (OSError, subprocess.SubprocessError) as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    print(json.dumps(report, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
