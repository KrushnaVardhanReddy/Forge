#!/usr/bin/env python3
import html
import json
import os
import subprocess
import sys
import threading

write_lock = threading.Lock()
pending_lock = threading.Lock()
pending = {}
next_id = 1

state_lock = threading.Lock()
workspace_root = None
effective_slot = "RightSidebar"


def send_json(obj):
    line = json.dumps(obj, separators=(",", ":"))
    with write_lock:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


def call_host(method, params):
    global next_id
    with pending_lock:
        req_id = next_id
        next_id += 1
        ev = threading.Event()
        box = {}
        pending[req_id] = (ev, box)
    send_json({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
    if not ev.wait(timeout=5.0):
        with pending_lock:
            pending.pop(req_id, None)
        raise RuntimeError(f"host RPC timeout calling {method}")
    resp = box.get("resp") or {}
    if "error" in resp and resp["error"] is not None:
        raise RuntimeError(resp["error"].get("message", "host RPC error"))
    return resp.get("result")


def collect_git_status():
    with state_lock:
        ws = workspace_root

    if not ws or not os.path.isdir(ws):
        return {
            "has_workspace": False,
            "is_repo": False,
            "branch": None,
            "entries": [],
        }

    try:
        proc = subprocess.run(
            ["git", "status", "--porcelain", "-b"],
            cwd=ws,
            capture_output=True,
            text=True,
            timeout=5,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return {
            "has_workspace": True,
            "is_repo": False,
            "branch": None,
            "entries": [],
            "error": str(exc),
        }

    if proc.returncode != 0:
        return {
            "has_workspace": True,
            "is_repo": False,
            "branch": None,
            "entries": [],
        }

    branch = None
    entries = []
    for raw_line in proc.stdout.splitlines():
        if raw_line.startswith("## "):
            branch_info = raw_line[3:].strip()
            if "..." in branch_info:
                branch = branch_info.split("...", 1)[0].strip()
            elif branch_info.startswith("No commits yet on "):
                branch = branch_info.replace("No commits yet on ", "", 1).strip() + " (initial)"
            else:
                branch = branch_info
        elif len(raw_line) >= 4:
            status_code = raw_line[:2]
            file_path = raw_line[3:]
            entries.append({"status": status_code, "path": file_path})

    return {
        "has_workspace": True,
        "is_repo": True,
        "branch": branch or "HEAD",
        "entries": entries,
    }


def render_html(status_data):
    header = (
        '<header class="brick-header">'
        '<div><h3>Git Status</h3><span class="brick-id">@official/git-status-sidecar</span></div>'
        '<button type="button" class="btn-ghost" hx-post="/commands/git_status.refresh" hx-swap="none">Refresh</button>'
        "</header>"
    )

    if not status_data["has_workspace"]:
        body = '<p style="margin:0;color:var(--muted);font-size:0.78rem;">No workspace configured.</p>'
    elif not status_data["is_repo"]:
        body = '<p style="margin:0;color:var(--muted);font-size:0.78rem;">Not a git repository</p>'
    else:
        branch_esc = html.escape(status_data["branch"] or "HEAD", quote=True)
        entries = status_data["entries"]
        branch_bar = (
            '<div class="brick-meta" style="margin-bottom:0.45rem;">'
            f'<span>Branch: <strong>{branch_esc}</strong></span>'
            f'<span class="badge {"badge-dirty" if entries else "badge-clean"}">{len(entries)} changed</span>'
            "</div>"
        )
        if not entries:
            list_html = '<p style="margin:0;color:var(--muted);font-size:0.76rem;">Working tree clean.</p>'
        else:
            items = []
            for entry in entries:
                code = html.escape(entry["status"].strip() or "?", quote=True)
                path = html.escape(entry["path"], quote=True)
                items.append(
                    '<li style="display:flex;gap:0.45rem;align-items:baseline;font-size:0.76rem;">'
                    f'<span class="badge badge-dirty" style="min-width:1.6rem;text-align:center;">{code}</span>'
                    f'<span style="word-break:break-all;">{path}</span>'
                    "</li>"
                )
            list_html = (
                '<ul class="git-status-list" style="list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:0.25rem;">'
                + "".join(items)
                + "</ul>"
            )
        body = branch_bar + list_html

    return (
        '<section class="brick-panel" data-brick-tier="sidecar">'
        f"{header}{body}"
        "</section>"
    )


def handle_request(req):
    global workspace_root, effective_slot
    req_id = req.get("id")
    method = req.get("method")
    params = req.get("params") or {}

    try:
        if method == "brick/initialize":
            with state_lock:
                workspace_root = params.get("workspace_root")
            call_host("bus/subscribe", {"topic_pattern": "buffer:saved"})
            call_host("bus/subscribe", {"topic_pattern": "workspace:*"})
            call_host("bus/register_command", {"command": "git_status.refresh"})
            result = {"protocol_version": "2.0"}
        elif method == "brick/on_event":
            event = params.get("event") or {}
            topic = event.get("topic") or ""
            if topic == "buffer:saved" or topic.startswith("workspace:"):
                with state_lock:
                    slot = effective_slot
                try:
                    call_host("ui/request_slot_refresh", {"slot": slot})
                except Exception:
                    pass
            result = None
        elif method == "brick/on_command":
            cmd = params.get("command")
            if cmd == "git_status.refresh":
                result = collect_git_status()
                with state_lock:
                    slot = effective_slot
                try:
                    call_host("ui/request_slot_refresh", {"slot": slot})
                except Exception:
                    pass
            else:
                send_json({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {"code": -32601, "message": f"unknown command '{cmd}'"},
                })
                return
        elif method == "brick/render_slot":
            slot = params.get("slot")
            if isinstance(slot, str) and slot:
                with state_lock:
                    effective_slot = slot
            status_data = collect_git_status()
            result = {"html": render_html(status_data)}
        elif method == "brick/shutdown":
            send_json({"jsonrpc": "2.0", "id": req_id, "result": None})
            os._exit(0)
        else:
            send_json({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": -32601, "message": f"unknown method '{method}'"},
            })
            return

        if req_id is not None:
            send_json({"jsonrpc": "2.0", "id": req_id, "result": result})
    except Exception as exc:
        if req_id is not None:
            send_json({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": -32000, "message": str(exc)},
            })


def main():
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if "method" in msg:
            threading.Thread(target=handle_request, args=(msg,), daemon=True).start()
        elif "id" in msg:
            req_id = msg["id"]
            with pending_lock:
                entry = pending.pop(req_id, None)
            if entry is not None:
                ev, box = entry
                box["resp"] = msg
                ev.set()


if __name__ == "__main__":
    main()
