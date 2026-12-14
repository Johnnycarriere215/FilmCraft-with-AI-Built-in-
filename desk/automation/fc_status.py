#!/usr/bin/env python3
"""Report what an agent is doing on a project, for the Agent panel in the app.

    bin/fc-status --project my-video --state working --title "Wedding — rough cut" \\
        --message "cutting the first pass"
    bin/fc-status --project my-video --state done --title "Wedding — rough cut" \\
        --message "finished/my-video-1080p.mp4"

The app reads `projects/<slug>/agent-status.json` and shows the title as the session's tab name,
then the state and the message. A run that gives no `--title` keeps the title written before, so
the name survives every state change. `--clear` removes the file.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fc_desk  # noqa: E402

STATES = ("working", "done", "failed")
FILE = "agent-status.json"


def previous_title(path: Path) -> str:
    """The title the file already holds, so a status without `--title` keeps its session's name."""
    try:
        held = json.loads(path.read_text())
    except (OSError, ValueError):
        return ""
    title = held.get("title")
    return title if isinstance(title, str) else ""


def set_status(project: str, state: str, message: str, agent: str | None = None, title: str | None = None) -> dict:
    meta = fc_desk.project_meta(project)
    path = fc_desk.PROJECTS / meta["slug"] / FILE
    name = (title or "").strip() or previous_title(path)
    data = {
        "project": meta["slug"],
        "name": meta.get("name") or meta["slug"],
        "state": state,
        "title": name,
        "message": message,
        "agent": agent or os.environ.get("FC_AGENT", ""),
        "updated": int(time.time()),
    }
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=1))
    tmp.replace(path)
    return {**data, "path": str(path)}


def clear(project: str) -> dict:
    meta = fc_desk.project_meta(project)
    path = fc_desk.PROJECTS / meta["slug"] / FILE
    path.unlink(missing_ok=True)
    return {"ok": True, "project": meta["slug"], "cleared": True}


def main() -> int:
    parser = argparse.ArgumentParser(description="Tell the app what an agent is doing on a project.")
    parser.add_argument("--project", required=True, help="the project slug")
    parser.add_argument("--state", choices=STATES, help="working, done or failed")
    parser.add_argument("--title", default="", help="the session's name: 2 to 5 words on what the video is for")
    parser.add_argument("--message", default="", help="one line the app shows for the project")
    parser.add_argument("--agent", help="who reports (freebuff, claude, codex, opencode …)")
    parser.add_argument("--clear", action="store_true", help="remove the status")
    args = parser.parse_args()
    try:
        if args.clear:
            print(json.dumps(clear(args.project), indent=1))
            return 0
        if not args.state:
            parser.error("give --state, or --clear")
        print(json.dumps(set_status(args.project, args.state, args.message, args.agent, args.title), indent=1))
    except fc_desk.DeskError as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
