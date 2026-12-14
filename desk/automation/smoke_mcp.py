#!/usr/bin/env python3
"""End-to-end smoke test: drive the MCP server the way an agent does.

    python3 automation/smoke_mcp.py [--keep]

Creates project "smoke test", imports two clips, renders a Remotion title, places it,
renders a still and exports an MP4. Deletes the project unless --keep is given.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = Path("/tmp/fc-smoke-media")


def main() -> int:
    keep = "--keep" in sys.argv[1:]
    FIXTURES.mkdir(exist_ok=True)
    a, b = FIXTURES / "a.mp4", FIXTURES / "b.mp4"
    for path, src in ((a, "testsrc2"), (b, "smptebars")):
        if not path.exists():
            subprocess.run([
                "ffmpeg", "-y", "-f", "lavfi", "-i", f"{src}=size=640x360:rate=30:duration=4",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", str(path),
            ], check=True, capture_output=True)

    proc = subprocess.Popen(
        [str(ROOT / "bin" / "fc"), "serve"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1,
    )
    counter = 0

    def call(method: str, params: dict | None = None):
        nonlocal counter
        counter += 1
        proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": counter, "method": method,
                                     "params": params or {}}) + "\n")
        proc.stdin.flush()
        while True:
            line = proc.stdout.readline()
            if not line:
                raise SystemExit("server closed the pipe")
            msg = json.loads(line)
            if msg.get("id") == counter:
                return msg

    def tool(tool_name: str, /, **args):
        msg = call("tools/call", {"name": tool_name, "arguments": args})
        res = msg.get("result", {})
        text = res["content"][0]["text"]
        if res.get("isError"):
            raise SystemExit(f"{tool_name} failed: {text}")
        return json.loads(text)

    try:
        init = call("initialize", {"protocolVersion": "2026-07-28", "capabilities": {},
                                   "clientInfo": {"name": "smoke", "version": "1"}})["result"]
        print("initialize:", init["protocolVersion"], init["serverInfo"]["name"])

        proj = tool("fc_new_project", name="smoke test", fps=30, width=640, height=360, overwrite=True)
        print("project:", proj["slug"])

        media = tool("fc_import", project=proj["slug"], paths=[str(a), str(b)])
        ids = [m["item"] for m in media["items"]]
        print("items:", ids)

        tool("fc_commands", project=proj["slug"], steps=[
            {"id": "timeline.place", "params": {"item": ids[0], "track": "V1", "seconds": 0}},
            {"id": "timeline.place", "params": {"item": ids[1], "track": "V1", "seconds": 4}},
        ])

        gfx = tool("fc_gfx_render", project=proj["slug"], composition="TitleCard",
                   props={"headline": "Smoke Test", "subline": "through MCP"}, seconds=3)
        print("graphic:", gfx["result"]["path"])

        overlay = tool("fc_import", project=proj["slug"], paths=[gfx["result"]["path"]])
        tool("fc_commands", project=proj["slug"], steps=[
            {"id": "timeline.place", "params": {"item": overlay["items"][0]["item"],
                                               "track": "new", "seconds": 1}},
        ])

        still = tool("fc_frame", project=proj["slug"], seconds=2)
        print("still:", still["path"])

        exp = tool("fc_export", project=proj["slug"])
        done = tool("fc_jobs", project=proj["slug"], job=exp["job"]["id"], wait=120)["jobs"][0]
        out = (done.get("result") or {}).get("path")
        print("export:", done["status"], out)
        if done["status"] != "done":
            raise SystemExit(f"export failed: {done.get('log')}")
        if not str(out).startswith(str(ROOT / "finished")):
            raise SystemExit(f"export did not land in finished/: {out}")
        return 0
    finally:
        proc.stdin.close()
        proc.wait(timeout=10)
        if not keep:
            subprocess.run(["rm", "-rf", str(ROOT / "projects" / "smoke-test")])
            for f in (ROOT / "finished").glob("smoke-test-*"):
                f.unlink()


if __name__ == "__main__":
    sys.exit(main())
