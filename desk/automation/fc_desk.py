#!/usr/bin/env python3
"""FilmCraft Desk: headless, multi-project video editing for AI agents.

One project = one .fcproj file in projects/<slug>/. Every edit is a short-lived
`filmcraft-cli --project ... --save run` process, so different projects edit in
parallel (separate processes, separate locks) and no app window is ever opened.

Two front ends:
  * MCP server on stdio  -> `fc_desk.py serve`
  * human/shell CLI      -> `fc_desk.py new|ls|import|cmd|inspect|frame|export|jobs|gfx|doctor`
"""

from __future__ import annotations

import inspect
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from datetime import datetime
from pathlib import Path

VERSION = "1.0.0"
ROOT = Path(__file__).resolve().parent.parent
TOOLS = ROOT / ".tools"
FC_CLI = TOOLS / "bin" / "filmcraft-cli"
NODE_DIR = TOOLS / "node" / "bin"
NODE = NODE_DIR / "node"
PROJECTS = ROOT / "projects"
FINISHED = ROOT / "finished"  # every final video lands here, nowhere else
GFX = ROOT / "gfx"

# Heavy renders (export, Remotion) share this: two at a time keeps the box usable.
HEAVY = threading.BoundedSemaphore(2)
_registry_lock = threading.Lock()
_project_locks: dict[str, threading.Lock] = {}
_jobs_lock = threading.Lock()


class DeskError(Exception):
    """Something the caller can fix: bad project, missing file, failed command."""


# --------------------------------------------------------------------------- utils


def _env() -> dict:
    e = dict(os.environ)
    e["PATH"] = f"{NODE_DIR}:{TOOLS / 'bin'}:{e.get('PATH', '')}"
    e.setdefault("CI", "1")
    return e


def _now() -> str:
    return datetime.now().strftime("%Y-%m-%dT%H:%M:%S")


def _stamp() -> str:
    return datetime.now().strftime("%Y%m%d-%H%M%S")


def slugify(name: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", name.strip().lower()).strip("-")
    return slug or "project"


def _run(cmd: list, *, input_text: str | None = None, timeout: int = 1800, cwd: Path | None = None):
    try:
        return subprocess.run(
            [str(c) for c in cmd],
            input=input_text,
            capture_output=True,
            text=True,
            timeout=timeout,
            cwd=str(cwd) if cwd else None,
            env=_env(),
        )
    except FileNotFoundError as e:
        raise DeskError(f"command not found: {cmd[0]} ({e})") from e
    except subprocess.TimeoutExpired as e:
        raise DeskError(f"timed out after {timeout}s: {' '.join(str(c) for c in cmd)}") from e


def _json(text: str, what: str):
    try:
        return json.loads(text)
    except json.JSONDecodeError as e:
        raise DeskError(f"{what}: expected JSON, got: {text[:400]!r} ({e})") from e


def _lock_for(slug: str) -> threading.Lock:
    with _registry_lock:
        return _project_locks.setdefault(slug, threading.Lock())  # one lock per project


def _check_tools() -> None:
    missing = [str(p) for p in (FC_CLI, NODE) if not p.exists()]
    if missing:
        raise DeskError("missing tools: " + ", ".join(missing) + " (run: bin/fc doctor)")


# ----------------------------------------------------------------------- projects


def _all_slugs() -> list:
    if not PROJECTS.exists():
        return []
    return [p.name for p in sorted(PROJECTS.iterdir()) if (p / "meta.json").exists()]


def project_meta(slug_or_name: str) -> dict:
    slug = slugify(slug_or_name)
    meta_path = PROJECTS / slug / "meta.json"
    if not meta_path.exists():
        known = ", ".join(sorted(p.name for p in PROJECTS.iterdir())) if PROJECTS.exists() else "none"
        raise DeskError(f"unknown project '{slug_or_name}' (known: {known}). Create it with fc_new_project.")
    return json.loads(meta_path.read_text())


def _save_meta(slug: str, meta: dict) -> None:
    path = PROJECTS / slug / "meta.json"
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(meta, indent=2))
    tmp.replace(path)


def _fcproj(slug: str) -> Path:
    return PROJECTS / slug / "project.fcproj"

AGENT_DOC = """# {name}

This is a FilmCraft video project. You are in its folder.

- Edit the video with `../../bin/fc` from this folder. It prints JSON.
- Read `../../AGENTS.md` first: the rules, the paths and the pipeline.
- The command list is `../../docs/FILMCRAFT_COMMANDS.md`; recipes are in `../../docs/RECIPES.md`.
- This folder holds `project.fcproj` (the edit), `media/` (copies of the sources),
  `graphics/` (overlays) and `previews/` (stills).
- Final videos go in `../../finished/`. Name them `{slug}-<what>.mp4`.
- Never edit `project.fcproj` by hand. Use `bin/fc` and let it save.
- Never move or delete the source files.
- To open this project in FilmCraft, save it, then run the command `file.open` with this folder's
  `project.fcproj` path (through the `filmcraft` MCP server, or the CLI on the window's control
  port). The window shows it at once, with no dialog.
- Mix the sound before you export: `../../bin/fc-mix --project {slug} --measure` tags the
  dialogue, matches it to -16 LUFS, sets the music bed and ducks it under the dialogue.
  `../../docs/AUDIO.md` has the levels and the checks.
- Look at a still (`../../bin/fc frame {slug} <seconds>`) and confirm the export with `ffprobe`
  (length, size, codecs) before you call the video done.
"""

CLAUDE_DOC = """# {name}

Read this file and `../../AGENTS.md` before you change anything.

You are in a FilmCraft video project folder. The Freebuff CLI reads AGENTS.md;
Claude Code reads this file. Both say the same thing.

- Edit the video with `../../bin/fc` from this folder. It prints JSON.
- The command list is `../../docs/FILMCRAFT_COMMANDS.md`; recipes are in `../../docs/RECIPES.md`.
- This folder holds `project.fcproj` (the edit), `media/` (copies of the sources),
  `graphics/` (overlays) and `previews/` (stills).
- Final videos go in `../../finished/`. Name them `{slug}-<what>.mp4`.
- Never edit `project.fcproj` by hand. Use `bin/fc` and let it save.
- Never move or delete the source files.
- To open this project in FilmCraft, save it, then run the command `file.open` with this folder's
  `project.fcproj` path (through the `filmcraft` MCP server, or the CLI on the window's control
  port). The window shows it at once, with no dialog.
- Mix the sound before you export: `../../bin/fc-mix --project {slug} --measure` tags the
  dialogue, matches it to -16 LUFS, sets the music bed and ducks it under the dialogue.
  `../../docs/AUDIO.md` has the levels and the checks.
- Look at a still (`../../bin/fc frame {slug} <seconds>`) and confirm the export with `ffprobe`
  (length, size, codecs) before you call the video done.
"""


def write_agent_docs(slug: str, name: str) -> None:
    """The notes an AI agent reads in a project folder: AGENTS.md and CLAUDE.md."""
    pdir = PROJECTS / slug
    (pdir / "AGENTS.md").write_text(AGENT_DOC.format(name=name, slug=slug))
    (pdir / "CLAUDE.md").write_text(CLAUDE_DOC.format(name=name, slug=slug))



def new_project(name: str, fps: int = 30, width: int = 1920, height: int = 1080,
                overwrite: bool = False) -> dict:
    _check_tools()
    slug = slugify(name)
    pdir = PROJECTS / slug
    if pdir.exists() and not overwrite:
        raise DeskError(f"project '{slug}' already exists at {pdir} (pass overwrite=true to replace)")
    if pdir.exists():
        shutil.rmtree(pdir)
    for sub in ("media", "graphics", "previews"):
        (pdir / sub).mkdir(parents=True, exist_ok=True)

    # A project file is made by an in-memory session and saved to the new path.
    r = _run([FC_CLI, "exec", "file.newProject", f"name={name}", "--save-as", str(pdir / "project.fcproj")])
    if r.returncode != 0:
        raise DeskError(f"could not create the project file: {r.stderr.strip() or r.stdout.strip()}")

    seq = _engine_run(slug, [{
        "id": "file.newSequence",
        "params": {"name": "Main", "fps": int(fps), "width": int(width), "height": int(height)},
    }])
    sequence = seq["results"][0]["result"]["sequence"]

    meta = {
        "slug": slug,
        "name": name,
        "created": _now(),
        "fps": int(fps),
        "width": int(width),
        "height": int(height),
        "sequence": sequence,
        "fcproj": str(pdir / "project.fcproj"),
    }
    write_agent_docs(slug, name)
    _save_meta(slug, meta)
    return meta


def list_projects() -> dict:
    out = []
    for slug in _all_slugs():
        p = PROJECTS / slug
        meta = json.loads((p / "meta.json").read_text())
        jobs = _load_jobs(meta["slug"])
        out.append({
            "project": meta["slug"],
            "name": meta["name"],
            "size": f"{meta['width']}x{meta['height']}",
            "fps": meta["fps"],
            "media": len(list((p / "media").glob("*"))) if (p / "media").exists() else 0,
            "graphics": len(list((p / "graphics").glob("*"))) if (p / "graphics").exists() else 0,
            "finished": [f.name for f in sorted(FINISHED.glob(f"{meta['slug']}-*"))][-5:] if FINISHED.exists() else [],
            "updated": meta.get("updated", meta.get("created")),
            "jobs_running": [j["id"] for j in jobs if j.get("status") == "running"],
        })
    return {"projects": out, "root": str(PROJECTS)}


# ------------------------------------------------------------------------- engine


def _engine_run(slug: str, steps: list, keep_going: bool = False) -> dict:
    """Run engine commands for one project in one process, then save."""
    _check_tools()
    if not isinstance(steps, list) or not steps:
        raise DeskError("steps must be a non-empty list of {id, params}")
    lines = []
    for i, s in enumerate(steps):
        if not isinstance(s, dict) or "id" not in s:
            raise DeskError(f"step {i + 1}: each step needs an 'id', for example timeline.place")
        lines.append(json.dumps({"id": s["id"], "params": s.get("params") or {}}))
    script = "\n".join(lines) + "\n"

    with _lock_for(slug):
        cmd = [FC_CLI, "--project", _fcproj(slug), "--save", "run", "-"]
        if keep_going:
            cmd.insert(-1, "--keep-going")
        r = _run(cmd, input_text=script)
    results = []
    for line in r.stdout.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                results.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    errors = [x for x in results if not x.get("ok")]
    if not results and r.returncode != 0:
        raise DeskError(f"filmcraft-cli failed: {r.stderr.strip() or r.stdout.strip()[:600]}")

    if (PROJECTS / slug / "meta.json").exists():
        meta = project_meta(slug)
        meta["updated"] = _now()
        meta["last_commands"] = [s["id"] for s in steps][-20:]
        _save_meta(slug, meta)

    ok = not errors and r.returncode == 0
    out = {"ok": ok, "project": slug, "results": results}
    if errors:
        out["errors"] = [{"id": e.get("id"), "error": e.get("error")} for e in errors]
        if not keep_going:
            out["note"] = "A step failed, so the run stopped and nothing was saved."
    if r.returncode != 0 and not errors:
        out["stderr"] = r.stderr.strip()[:1000]
    return out


def engine_commands(slug: str, steps: list, keep_going: bool = False) -> dict:
    project_meta(slug)  # validate first, so a typo never creates a stray file
    return _engine_run(slug, steps, keep_going)


def inspect_project(slug: str, what: str = "all") -> dict:
    project_meta(slug)
    what = (what or "all").lower()
    if what not in ("all", "project", "sequence"):
        raise DeskError("what must be project, sequence or all")
    cmd = [FC_CLI, "--project", _fcproj(slug), "inspect"] + ([] if what == "all" else [what])
    with _lock_for(slug):
        r = _run(cmd)
    if r.returncode != 0:
        raise DeskError(r.stderr.strip() or "inspect failed")
    return _json(r.stdout, "inspect")


def import_media(slug: str, paths: list, image_sequence: bool = False) -> dict:
    meta = project_meta(slug)
    if isinstance(paths, str):
        paths = [paths]
    if not paths:
        raise DeskError("paths must name at least one file")
    pdir = PROJECTS / meta["slug"]
    copies, missing = [], []
    for raw in paths:
        src = Path(raw).expanduser().resolve()
        if not src.exists():
            missing.append(raw)
            continue
        inside = str(src).startswith(str(pdir) + os.sep)
        if inside:
            copies.append(str(src))
            continue
        dest = pdir / "media" / src.name
        n = 1
        while dest.exists():
            dest = pdir / "media" / f"{src.stem}-{n}{src.suffix}"
            n += 1
        shutil.copy2(src, dest)
        copies.append(str(dest))
    if missing:
        raise DeskError(f"files not found: {', '.join(missing)}")
    params = {"paths": copies}
    if image_sequence:
        params["imageSequence"] = True
    res = _engine_run(meta["slug"], [{"id": "file.import", "params": params}])
    line = res["results"][0] if res["results"] else {}
    if not line.get("ok"):
        raise DeskError(f"import failed: {line.get('error')}")
    imported = line["result"].get("items", [])
    names = [Path(p).name for p in copies]
    return {
        "ok": True,
        "project": meta["slug"],
        "items": [{"item": i, "file": n} for i, n in zip(imported, names)],
        "copies": copies,
        "errors": line["result"].get("errors", []),
    }


def render_frame(slug: str, seconds: float, scale: float = 1.0) -> dict:
    meta = project_meta(slug)
    out = PROJECTS / meta["slug"] / "previews" / f"frame-{seconds:07.2f}s.png"
    out.parent.mkdir(exist_ok=True)
    with _lock_for(meta["slug"]):
        r = _run([FC_CLI, "--project", _fcproj(meta["slug"]), "render",
                  "--seconds", str(seconds), "--out", str(out), "--scale", str(scale),
                  "--allow-offline"])
    if r.returncode != 0 or not out.exists():
        raise DeskError(f"frame render failed: {r.stderr.strip()[:500]}")
    return {"ok": True, "path": str(out), "seconds": seconds, "scale": scale}


# --------------------------------------------------------------------------- jobs


def _jobs_path(slug: str) -> Path:
    return PROJECTS / slug / "jobs.json"


def _load_jobs(slug: str) -> list:
    p = _jobs_path(slug)
    if not p.exists():
        return []
    try:
        return json.loads(p.read_text())
    except json.JSONDecodeError:
        return []


def _write_jobs(slug: str, jobs: list) -> None:
    p = _jobs_path(slug)
    tmp = p.with_suffix(".tmp")
    tmp.write_text(json.dumps(jobs[-50:], indent=2))
    tmp.replace(p)


def _update_job(slug: str, job_id: str, **fields) -> dict:
    with _jobs_lock:
        jobs = _load_jobs(slug)
        job = next((j for j in jobs if j["id"] == job_id), None)
        if job is None:
            raise DeskError(f"unknown job {job_id}")
        job.update(fields)
        _write_jobs(slug, jobs)
        return dict(job)


def _append_job(slug: str, job: dict) -> None:
    with _jobs_lock:
        jobs = _load_jobs(slug)
        jobs.append(job)
        _write_jobs(slug, jobs)


def _spawn(slug: str, kind: str, work) -> dict:
    job = {
        "id": f"{kind}-{_stamp()}-{os.urandom(2).hex()}",
        "kind": kind,
        "project": slug,
        "status": "running",
        "started": _now(),
        "log": "",
        "result": None,
    }
    _append_job(slug, job)
    job_id = job["id"]

    def runner():
        with HEAVY:
            try:
                result = work()
                _update_job(slug, job_id, status="done", ended=_now(), result=result, log="")
            except Exception as e:  # noqa: BLE001 - a failed job is data, not a crash
                _update_job(slug, job_id, status="failed", ended=_now(), log=str(e)[:4000])

    threading.Thread(target=runner, name=f"{kind}-{slug}", daemon=True).start()
    return job


def jobs(slug: str | None = None, job: str | None = None, wait: float = 0) -> dict:
    deadline = time.time() + max(0.0, float(wait or 0))
    while True:
        if slug:
            meta = project_meta(slug)
            items = _load_jobs(meta["slug"])
        else:
            items = []
            for other in _all_slugs():
                items.extend(_load_jobs(other))
        if job:
            items = [j for j in items if j["id"] == job]
        if wait <= 0 or not any(j.get("status") == "running" for j in items) or time.time() > deadline:
            return {"jobs": items}
        time.sleep(1.0)


def export(slug: str, out: str | None = None, preset: str | None = None,
           format: str | None = None, start: float | None = None, end: float | None = None,
           scale: float | None = None, quality: int | None = None, audio: bool = True,
           wait: bool = False) -> dict:
    meta = project_meta(slug)
    # Final videos go to finished/. A relative name is a name inside finished/.
    out_path = Path(out).expanduser() if out else Path(f"{meta['slug']}-{_stamp()}.mp4")
    if not out_path.is_absolute():
        out_path = FINISHED / out_path
    out_path.parent.mkdir(parents=True, exist_ok=True)

    cmd = [FC_CLI, "--project", _fcproj(meta["slug"]), "export", str(out_path)]
    # A sequence with no in/out set still reports a one-frame range, so always ask for the whole
    # sequence unless the caller gives explicit seconds.
    if start is None and end is None:
        cmd += ["--range", "entire"]
    if preset:
        cmd += ["--preset", preset]
    elif format:
        cmd += ["--format", format]
    if start is not None or end is not None:
        if end is None:
            raise DeskError("give both start and end seconds, or neither")
        cmd += ["--start", str(float(start or 0)), "--end", str(float(end))]
    if scale:
        cmd += ["--scale", str(scale)]
    if quality is not None:
        cmd += ["--quality", str(int(quality))]
    if not audio:
        cmd += ["--no-audio"]
    cmd += ["--allow-offline"]  # a missing file must not stop a batch job

    def work():
        if not _fcproj(meta["slug"]).exists():
            raise DeskError(f"project file is gone: {_fcproj(meta['slug'])}")
        r = _run(cmd, timeout=7200)
        if r.returncode != 0 or not out_path.exists():
            raise DeskError((r.stderr.strip() or r.stdout.strip())[-1500:] or "export failed")
        size = out_path.stat().st_size
        return {"path": str(out_path), "bytes": size, "warnings": r.stderr.strip()[-2000:]}

    job = _spawn(meta["slug"], "export", work)
    if wait:
        done = jobs(meta["slug"], job["id"], wait=7200)
        return {"job": done["jobs"][0] if done["jobs"] else job}
    return {"job": job, "hint": "poll with fc_jobs"}


# ------------------------------------------------------------------------ graphics


def gfx_registry() -> dict:
    reg = GFX / "compositions.json"
    if not reg.exists():
        raise DeskError(f"no graphics registry at {reg}")
    return json.loads(reg.read_text())


def gfx_list() -> dict:
    reg = gfx_registry()
    return {
        "engine": "remotion",
        "root": str(GFX),
        "compositions": [
            {
                "id": c["id"],
                "description": c.get("description", ""),
                "defaultDurationSeconds": c.get("defaultDurationSeconds", 5),
                "defaultProps": c.get("defaultProps", {}),
                "fields": c.get("fields", {}),
            }
            for c in reg.get("compositions", [])
        ],
    }


def gfx_render(slug: str, composition: str, props: dict | None = None,
               seconds: float | None = None, fps: float | None = None,
               width: int | None = None, height: int | None = None,
               alpha: bool = True, out: str | None = None, wait: bool = True) -> dict:
    _check_tools()
    meta = project_meta(slug)
    reg = gfx_registry()
    comp = next((c for c in reg["compositions"] if c["id"].lower() == str(composition).lower()), None)
    if comp is None:
        ids = ", ".join(c["id"] for c in reg["compositions"])
        raise DeskError(f"unknown composition '{composition}' (available: {ids})")

    fps_v = float(fps or meta["fps"])
    width_v = int(width or meta["width"])
    height_v = int(height or meta["height"])
    secs = float(seconds if seconds is not None else comp.get("defaultDurationSeconds", 5))
    frames = max(1, round(secs * fps_v))
    full_props = dict(comp.get("defaultProps") or {})
    full_props.update(props or {})
    full_props.update({"durationInFrames": frames, "fps": fps_v, "width": width_v, "height": height_v})

    pdir = PROJECTS / meta["slug"]
    ext = ".mov" if alpha else ".mp4"
    out_path = Path(out) if out else pdir / "graphics" / f"{comp['id']}-{_stamp()}{ext}"
    if not out_path.is_absolute():
        out_path = pdir / out_path
    out_path.parent.mkdir(parents=True, exist_ok=True)
    props_path = out_path.with_suffix(".props.json")
    props_path.write_text(json.dumps(full_props, indent=2))

    remotion = GFX / "node_modules" / ".bin" / "remotion"
    if not remotion.exists():
        raise DeskError(f"Remotion is not installed in {GFX} (run: bin/fc doctor)")
    cmd = [NODE, remotion, "render", comp["id"], str(out_path), f"--props={props_path}"]
    if alpha:
        cmd += ["--codec=prores", "--prores-profile=4444"]
    else:
        cmd += ["--codec=h264", "--crf=18"]

    def work():
        r = _run(cmd, timeout=3600, cwd=GFX)
        if r.returncode != 0 or not out_path.exists():
            raise DeskError((r.stderr.strip() or r.stdout.strip())[-2000:] or "render failed")
        return {
            "path": str(out_path),
            "composition": comp["id"],
            "seconds": secs,
            "frames": frames,
            "size": f"{width_v}x{height_v}",
            "alpha": bool(alpha),
            "bytes": out_path.stat().st_size,
        }

    job = _spawn(meta["slug"], "graphics", work)
    if wait:
        done = jobs(meta["slug"], job["id"], wait=3600)
        final = done["jobs"][0] if done["jobs"] else job
        if final.get("status") == "failed":
            raise DeskError(f"graphics render failed: {final.get('log', '')}")
        return {"job": final["id"], "result": final.get("result"), "hint": "import it with fc_import, then place it on a track above the picture"}
    return {"job": job, "hint": "poll with fc_jobs"}


# --------------------------------------------------------------------------- help


def help_commands(query: str = "", command: str = "") -> dict:
    _check_tools()
    if command:
        r = _run([FC_CLI, "describe", command])
        if r.returncode != 0:
            raise DeskError(r.stderr.strip() or f"unknown command {command}")
        d = _json(r.stdout, "describe")
        return {"id": d.get("id"), "label": d.get("label"), "menu": d.get("menu"),
                "shortcut": d.get("shortcut"), "params": d.get("params"), "enabled": d.get("enabled")}
    r = _run([FC_CLI, "commands", query, "--json"])
    if r.returncode != 0:
        raise DeskError(r.stderr.strip() or "commands failed")
    cmds = _json(r.stdout, "commands")
    return {
        "count": len(cmds),
        "commands": [
            {"id": c.get("id"), "label": c.get("label"), "params": c.get("params")}
            for c in cmds[:80]
        ],
        "note": "docs/FILMCRAFT_COMMANDS.md has grouped, verified examples; docs/RECIPES.md has full task recipes.",
    }


# ---------------------------------------------------------------------------- MCP

MCP_TOOLS = [
    {
        "name": "fc_new_project",
        "description": "Create a new video project in this folder (projects/<slug>/ with media, graphics, renders, previews and a Main sequence). One project per video.",
        "schema": {
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Project name, e.g. 'Launch trailer'."},
                "fps": {"type": "integer", "default": 30},
                "width": {"type": "integer", "default": 1920},
                "height": {"type": "integer", "default": 1080},
                "overwrite": {"type": "boolean", "default": False},
            },
            "required": ["name"],
        },
        "fn": new_project,
    },
    {
        "name": "fc_list_projects",
        "description": "List every project here with its media, graphics, renders and running jobs.",
        "schema": {"type": "object", "properties": {}},
        "fn": list_projects,
    },
    {
        "name": "fc_import",
        "description": "Copy media into the project folder and import it. Returns the item ids that timeline.place needs.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "paths": {"type": "array", "items": {"type": "string"}, "description": "Absolute paths of video, audio or image files."},
                "image_sequence": {"type": "boolean", "default": False},
            },
            "required": ["project", "paths"],
        },
        "fn": import_media,
    },
    {
        "name": "fc_commands",
        "description": "Run FilmCraft engine commands on a project and save. This is the main editing tool: cuts, trims, transitions, effects, color, audio, titles, captions, markers. Steps run in order, atomically: if one fails, nothing is saved. Read docs/FILMCRAFT_COMMANDS.md for ids and params.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "steps": {
                    "type": "array",
                    "description": "Ordered engine commands.",
                    "items": {
                        "type": "object",
                        "properties": {"id": {"type": "string"}, "params": {"type": "object"}},
                        "required": ["id"],
                    },
                },
                "keep_going": {"type": "boolean", "default": False, "description": "Run every step and save even if one fails."},
            },
            "required": ["project", "steps"],
        },
        "fn": engine_commands,
    },
    {
        "name": "fc_inspect",
        "description": "Read the project tree or the active sequence (tracks, clips, effects, markers, playhead).",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "what": {"type": "string", "enum": ["all", "project", "sequence"], "default": "all"},
            },
            "required": ["project"],
        },
        "fn": inspect_project,
    },
    {
        "name": "fc_frame",
        "description": "Render one still of the program at a time in seconds, and return the PNG path. Use it to see the result of an edit.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "seconds": {"type": "number"},
                "scale": {"type": "number", "default": 1.0},
            },
            "required": ["project", "seconds"],
        },
        "fn": render_frame,
    },
    {
        "name": "fc_export",
        "description": "Export the active sequence to a file. Runs in the background: poll fc_jobs. The file goes to finished/ at the top of this folder; a relative name is a name inside finished/. Default: H.264 MP4.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "out": {"type": "string", "description": "File name inside finished/, or an absolute path."},
                "preset": {"type": "string", "description": "e.g. 'YouTube 1080p Full HD', 'TikTok 1080x1920'."},
                "format": {"type": "string", "description": "h264|hevc|prores|dnxhr|png|wav|gif when no preset is given."},
                "start": {"type": "number"},
                "end": {"type": "number"},
                "scale": {"type": "number"},
                "quality": {"type": "integer"},
                "audio": {"type": "boolean", "default": True},
                "wait": {"type": "boolean", "default": False},
            },
            "required": ["project"],
        },
        "fn": export,
    },
    {
        "name": "fc_jobs",
        "description": "List export and graphics jobs with status, result and log. Set wait to block until they finish.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "job": {"type": "string"},
                "wait": {"type": "number", "description": "Seconds to wait for running jobs."},
            },
        },
        "fn": jobs,
    },
    {
        "name": "fc_gfx_list",
        "description": "List the Remotion graphic templates (TitleCard, LowerThird, EndCard, Callout, Caption, Countdown) with their props.",
        "schema": {"type": "object", "properties": {}},
        "fn": gfx_list,
    },
    {
        "name": "fc_gfx_render",
        "description": "Render a Remotion graphic with your text and timing, transparent ProRes 4444 MOV by default. Then fc_import the path and place it on a track above the picture.",
        "schema": {
            "type": "object",
            "properties": {
                "project": {"type": "string"},
                "composition": {"type": "string"},
                "props": {"type": "object", "description": "Template props, e.g. headline, subline, accentColor."},
                "seconds": {"type": "number"},
                "fps": {"type": "number"},
                "width": {"type": "integer"},
                "height": {"type": "integer"},
                "alpha": {"type": "boolean", "default": True},
                "out": {"type": "string"},
                "wait": {"type": "boolean", "default": True},
            },
            "required": ["project", "composition"],
        },
        "fn": gfx_render,
    },
    {
        "name": "fc_help",
        "description": "Search the 748 FilmCraft engine commands, or describe one command's params.",
        "schema": {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Filter, e.g. 'transition', 'fade', 'trim'."},
                "command": {"type": "string", "description": "Exact command id to describe."},
            },
        },
        "fn": help_commands,
    },
]

SUPPORTED_VERSIONS = ["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"]
_TOOLS_BY_NAME = {t["name"]: t for t in MCP_TOOLS}


def _mcp_log(msg: str) -> None:
    print(f"[fc_desk] {msg}", file=sys.stderr, flush=True)


def _send(obj: dict) -> None:
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def _call_tool(name: str, args: dict):
    tool = _TOOLS_BY_NAME.get(name)
    if tool is None:
        raise DeskError(f"unknown tool '{name}'. Tools: {', '.join(_TOOLS_BY_NAME)}")
    sig = inspect.signature(tool["fn"])
    accepted = set(sig.parameters)
    args = dict(args)
    # The public name is `project`; the helpers take it as `slug`.
    if "project" in args and "project" not in accepted and "slug" in accepted:
        args["slug"] = args.pop("project")
    unknown = [k for k in args if k not in accepted]
    if unknown:
        raise DeskError(f"unknown argument(s) {', '.join(unknown)} for {name}; expected: {', '.join(sorted(accepted))}")
    return tool["fn"](**args)


def serve() -> int:
    _mcp_log(f"filmcraft desk {VERSION} ready; root {ROOT}")
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            msg = json.loads(raw)
        except json.JSONDecodeError as e:
            _send({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": f"parse error: {e}"}})
            continue
        if not isinstance(msg, dict):
            continue
        method = msg.get("method")
        mid = msg.get("id")
        if method is None or mid is None:
            continue  # a response, or a notification we need not answer
        params = msg.get("params") or {}
        try:
            if method == "initialize":
                want = params.get("protocolVersion")
                version = want if want in SUPPORTED_VERSIONS else SUPPORTED_VERSIONS[0]
                result = {
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": False}},
                    "serverInfo": {"name": "filmcraft-desk", "version": VERSION},
                    "instructions": "Headless FilmCraft. One project per video; fc_commands edits, fc_export renders, fc_gfx_render makes Remotion overlays.",
                }
            elif method == "ping":
                result = {}
            elif method == "tools/list":
                result = {"tools": [
                    {"name": t["name"], "description": t["description"], "inputSchema": t["schema"],
                     "annotations": {"readOnlyHint": t["name"] in ("fc_list_projects", "fc_inspect", "fc_frame", "fc_jobs", "fc_gfx_list", "fc_help")}}
                    for t in MCP_TOOLS
                ]}
            elif method == "tools/call":
                name = params.get("name")
                try:
                    out = _call_tool(name, params.get("arguments") or {})
                    result = {"content": [{"type": "text", "text": json.dumps(out, indent=2)}], "isError": False}
                except DeskError as e:
                    result = {"content": [{"type": "text", "text": f"{name}: {e}"}], "isError": True}
                except Exception as e:  # noqa: BLE001
                    result = {"content": [{"type": "text", "text": f"{name}: {type(e).__name__}: {e}"}], "isError": True}
            elif method == "resources/list":
                result = {"resources": []}
            elif method == "prompts/list":
                result = {"prompts": []}
            elif method == "logging/setLevel":
                result = {}
            else:
                _send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"method not found: {method}"}})
                continue
            _send({"jsonrpc": "2.0", "id": mid, "result": result})
        except Exception as e:  # noqa: BLE001
            _send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32603, "message": f"{type(e).__name__}: {e}"}})
    return 0


# ---------------------------------------------------------------------------- CLI


def doctor() -> dict:
    checks = {
        "filmcraft-cli": _run([FC_CLI, "--version"]).stdout.strip() if FC_CLI.exists() else False,
        "node": _run([NODE, "-v"]).stdout.strip() if NODE.exists() else False,
        "remotion": (GFX / "node_modules" / ".bin" / "remotion").exists(),
        "ffprobe": shutil.which("ffprobe") is not None,
        "projects dir": PROJECTS.exists(),
        "graphics registry": (GFX / "compositions.json").exists(),
    }
    return {"ok": all(checks.values()), "checks": checks, "root": str(ROOT)}


def _print(obj) -> None:
    print(json.dumps(obj, indent=2))


def main(argv: list) -> int:
    import argparse

    ap = argparse.ArgumentParser(prog="fc", description="Headless FilmCraft for AI agents.")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("new", help="create a project")
    p.add_argument("name")
    p.add_argument("--fps", type=int, default=30)
    p.add_argument("--width", type=int, default=1920)
    p.add_argument("--height", type=int, default=1080)
    p.add_argument("--overwrite", action="store_true")

    sub.add_parser("ls", help="list projects")

    p = sub.add_parser("import", help="import media")
    p.add_argument("project")
    p.add_argument("files", nargs="+")

    p = sub.add_parser("cmd", help="run engine commands from JSON on stdin or as an argument")
    p.add_argument("project")
    p.add_argument("steps", nargs="?", default="-", help="'-' for stdin, or a JSON array / JSONL file")
    p.add_argument("--keep-going", action="store_true")

    p = sub.add_parser("inspect", help="project or sequence as JSON")
    p.add_argument("project")
    p.add_argument("what", nargs="?", default="all", choices=["all", "project", "sequence"])

    p = sub.add_parser("frame", help="render one frame")
    p.add_argument("project")
    p.add_argument("seconds", type=float)
    p.add_argument("--scale", type=float, default=1.0)

    p = sub.add_parser("export", help="export the sequence")
    p.add_argument("project")
    p.add_argument("out", nargs="?")
    p.add_argument("--preset")
    p.add_argument("--format")
    p.add_argument("--start", type=float)
    p.add_argument("--end", type=float)
    p.add_argument("--scale", type=float)
    p.add_argument("--quality", type=int)
    p.add_argument("--no-audio", action="store_true")
    p.add_argument("--wait", action="store_true")

    p = sub.add_parser("jobs", help="list jobs")
    p.add_argument("project", nargs="?")
    p.add_argument("--job")
    p.add_argument("--wait", type=float, default=0)

    g = sub.add_parser("gfx", help="Remotion graphics")
    gsub = g.add_subparsers(dest="gfx_cmd", required=True)
    gsub.add_parser("list")
    r = gsub.add_parser("render")
    r.add_argument("project")
    r.add_argument("composition")
    r.add_argument("--props", default="{}", help="JSON object of template props")
    r.add_argument("--seconds", type=float)
    r.add_argument("--fps", type=float)
    r.add_argument("--width", type=int)
    r.add_argument("--height", type=int)
    r.add_argument("--h264", action="store_true", help="opaque MP4 instead of transparent ProRes 4444")
    r.add_argument("--out")
    r.add_argument("--no-wait", action="store_true")

    sub.add_parser("doctor", help="check the toolchain")
    sub.add_parser("serve", help="MCP server on stdio")

    a = ap.parse_args(argv)
    try:
        if a.cmd == "new":
            _print(new_project(a.name, a.fps, a.width, a.height, a.overwrite))
        elif a.cmd == "ls":
            _print(list_projects())
        elif a.cmd == "import":
            _print(import_media(a.project, a.files))
        elif a.cmd == "cmd":
            if a.steps == "-":
                raw = sys.stdin.read()
            elif a.steps.startswith("["):
                raw = a.steps
            else:
                raw = Path(a.steps).read_text()
            try:
                steps = json.loads(raw)
            except json.JSONDecodeError:
                steps = [json.loads(l) for l in raw.splitlines() if l.strip() and not l.strip().startswith("#")]
            _print(engine_commands(a.project, steps, a.keep_going))
        elif a.cmd == "inspect":
            _print(inspect_project(a.project, a.what))
        elif a.cmd == "frame":
            _print(render_frame(a.project, a.seconds, a.scale))
        elif a.cmd == "export":
            _print(export(a.project, a.out, a.preset, a.format, a.start, a.end, a.scale, a.quality,
                          not a.no_audio, a.wait))
        elif a.cmd == "jobs":
            _print(jobs(a.project, a.job, a.wait))
        elif a.cmd == "gfx":
            if a.gfx_cmd == "list":
                _print(gfx_list())
            else:
                try:
                    props = json.loads(a.props)
                except json.JSONDecodeError as e:
                    raise DeskError(f"--props must be a JSON object: {e}") from e
                _print(gfx_render(a.project, a.composition, props, a.seconds, a.fps, a.width, a.height,
                                  not a.h264, a.out, not a.no_wait))
        elif a.cmd == "doctor":
            _print(doctor())
        elif a.cmd == "serve":
            return serve()
    except DeskError as e:
        print(json.dumps({"error": str(e)}, indent=2), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
