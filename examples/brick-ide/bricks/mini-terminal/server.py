#!/usr/bin/env python3
from collections import deque
import html
import json
import os
import subprocess
import sys
import threading

MAX_HISTORY = 50
MAX_OUTPUT_CHARS = 8192

SLOT_SLUGS = {
    "LeftSidebar": "left-sidebar",
    "RightSidebar": "right-sidebar",
    "BottomPanel": "bottom-panel",
    "StatusBar": "status-bar",
    "MainEditor": "main-editor",
    "CommandPalette": "command-palette",
    "Modal": "modal",
}

write_lock = threading.Lock()
pending_lock = threading.Lock()
pending = {}
next_id = 1

state_lock = threading.Lock()
workspace_root = None
effective_slot = "BottomPanel"
history = deque(maxlen=MAX_HISTORY)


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


def truncate_output(text):
    if len(text) <= MAX_OUTPUT_CHARS:
        return text
    return text[:MAX_OUTPUT_CHARS] + "\n... [truncated]"


def exec_command(cmd_text):
    with state_lock:
        cwd = workspace_root if workspace_root and os.path.isdir(workspace_root) else os.getcwd()

    try:
        proc = subprocess.run(
            ["/bin/sh", "-c", cmd_text],
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=10,
        )
        record = {
            "command": cmd_text,
            "stdout": truncate_output(proc.stdout or ""),
            "stderr": truncate_output(proc.stderr or ""),
            "exit_code": proc.returncode,
        }
    except subprocess.TimeoutExpired:
        record = {
            "command": cmd_text,
            "stdout": "",
            "stderr": "command timed out after 10s",
            "exit_code": 124,
        }
    except OSError as exc:
        record = {
            "command": cmd_text,
            "stdout": "",
            "stderr": str(exc),
            "exit_code": 1,
        }

    with state_lock:
        history.append(record)
        slot = effective_slot

    try:
        call_host("ui/request_slot_refresh", {"slot": slot})
    except Exception:
        pass

    return record


def render_html(slot):
    slug = SLOT_SLUGS.get(slot, "bottom-panel")
    with state_lock:
        entries = list(history)

    header = (
        '<header class="brick-header">'
        '<div><h3>Mini Terminal</h3><span class="brick-id">@official/mini-terminal</span></div>'
        '<button type="button" class="btn-ghost" hx-post="/commands/mini_terminal.clear" hx-swap="none">Clear</button>'
        "</header>"
    )

    if not entries:
        log_html = '<p style="margin:0;color:var(--muted);font-size:0.76rem;">No commands executed yet.</p>'
    else:
        blocks = []
        for entry in entries:
            cmd_esc = html.escape(entry["command"], quote=True)
            exit_code = int(entry["exit_code"])
            badge_cls = "badge-clean" if exit_code == 0 else "badge-dirty"
            out_parts = []
            if entry["stdout"]:
                out_parts.append(
                    f'<pre style="margin:0.2rem 0 0;white-space:pre-wrap;font-size:0.75rem;">{html.escape(entry["stdout"], quote=True)}</pre>'
                )
            if entry["stderr"]:
                out_parts.append(
                    f'<pre style="margin:0.2rem 0 0;white-space:pre-wrap;font-size:0.75rem;color:var(--warn);">{html.escape(entry["stderr"], quote=True)}</pre>'
                )
            blocks.append(
                '<div class="terminal-entry" style="border-bottom:1px solid var(--border);padding-bottom:0.35rem;">'
                '<div style="display:flex;justify-content:space-between;align-items:center;font-size:0.76rem;">'
                f'<code>$ {cmd_esc}</code>'
                f'<span class="badge {badge_cls}">exit {exit_code}</span>'
                "</div>"
                + "".join(out_parts)
                + "</div>"
            )
        log_html = (
            '<div class="terminal-output" style="display:flex;flex-direction:column;gap:0.35rem;max-height:11rem;overflow:auto;">'
            + "".join(blocks)
            + "</div>"
        )

    form_html = (
        f'<div class="terminal-form" hx-post="/commands/mini_terminal.exec" hx-target="#slot-{slug}" hx-swap="none" '
        'style="display:flex;gap:0.4rem;margin-top:0.5rem;">'
        '<input type="text" name="command" placeholder="Run shell command..." '
        'style="flex:1;min-width:0;padding:0.3rem 0.5rem;border:1px solid var(--border);border-radius:4px;background:var(--panel-alt);color:var(--text);font-size:0.78rem;" />'
        '<button type="submit" class="btn-primary">Run</button>'
        "</div>"
    )

    stream_box = (
        '<pre id="mini-terminal-stream" data-subscribe="terminal:output" '
        'style="margin:0.35rem 0;padding:0.4rem;background:rgba(0,0,0,0.2);border-radius:4px;max-height:7rem;overflow:auto;"></pre>'
        "<script>(function(){var el=document.getElementById('mini-terminal-stream');"
        "if(el&&!el.dataset.wired){el.dataset.wired='1';document.body.addEventListener('terminal:output',function(e){"
        "var c=(e.detail&&e.detail.chunk)||'';if(c)el.textContent+=c;});}})();</script>"
    )

    return (
        '<section class="brick-panel" data-brick-tier="sidecar">'
        f"{header}{log_html}{stream_box}{form_html}"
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
            call_host("bus/subscribe", {"topic_pattern": "workspace:*"})
            call_host("bus/register_command", {"command": "mini_terminal.exec"})
            call_host("bus/register_command", {"command": "mini_terminal.clear"})
            call_host("bus/register_command", {"command": "terminal.run"})
            result = {"protocol_version": "2.0"}
        elif method == "brick/on_event":
            event = params.get("event") or {}
            topic = event.get("topic") or ""
            if topic.startswith("workspace:"):
                with state_lock:
                    slot = effective_slot
                try:
                    call_host("ui/request_slot_refresh", {"slot": slot})
                except Exception:
                    pass
            result = None
        elif method == "brick/on_command":
            cmd = params.get("command")
            payload = params.get("payload") or {}
            if cmd == "mini_terminal.exec":
                raw_cmd = payload.get("command")
                if not isinstance(raw_cmd, str) or not raw_cmd.strip():
                    send_json({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": {"code": -32602, "message": "mini_terminal.exec requires non-empty 'command'"},
                    })
                    return
                result = exec_command(raw_cmd.strip())
            elif cmd == "terminal.run":
                raw_cmd = payload.get("command")
                if not isinstance(raw_cmd, str) or not raw_cmd.strip():
                    send_json({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": {"code": -32602, "message": "terminal.run requires non-empty 'command'"},
                    })
                    return
                async_req_id = payload.get("request_id", 0)
                cmd_str = raw_cmd.strip()
                def _run_async():
                    res = exec_command(cmd_str)
                    out = res.get("stdout", "") or res.get("stderr", "")
                    if out:
                        send_json({
                            "jsonrpc": "2.0",
                            "method": "brick/event",
                            "params": {
                                "topic": "terminal:output",
                                "payload": {"chunk": out},
                            },
                        })
                    call_host("command/complete", {
                        "request_id": async_req_id,
                        "ok": True,
                        "value": res,
                    })
                threading.Thread(target=_run_async, daemon=True).start()
                result = {"accepted": True}
            elif cmd == "mini_terminal.clear":
                with state_lock:
                    history.clear()
                    slot = effective_slot
                try:
                    call_host("ui/request_slot_refresh", {"slot": slot})
                except Exception:
                    pass
                result = {"cleared": True}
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
            with state_lock:
                cur_slot = effective_slot
            result = {"html": render_html(cur_slot)}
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
