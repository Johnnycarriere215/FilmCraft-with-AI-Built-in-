#!/usr/bin/env python3
"""Report what an agent is doing on a project, for the Agent panel in the app.

    bin/fc-status --project my-video --state working --message "cutting the rough cut"
    bin/fc-status --project my-video --state done --message "finished/my-video-1080p.mp4"

The app reads `projects/<slug>/agent-status.json` and shows the state and the message in the
session's tab and in the panel's project strip. `--clear` removes the file.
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


def set_status(project: str, state: str, message: str, agent: str | None = None) -> dict:
    meta = fc_desk.project_meta(project)
    path = fc_desk.PROJECTS / meta["slug"] / FILE
    data = {
        "project": meta["slug"],
        "name": meta.get("name") or meta["slug"],
        "state": state,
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
        print(json.dumps(set_status(args.project, args.state, args.message, args.agent), indent=1))
    except fc_desk.DeskError as error:
        print(json.dumps({"ok": False, "error": str(error)}))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
