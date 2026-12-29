"""Drives `penguin-mail --mcp` against the running demo and checks what the
outside tools may and may not do. Run through scripts/mcp-check.sh."""

import json
import os
import subprocess
import time

BIN = os.environ["MCP_BIN"]
sock = os.path.join(os.environ["XDG_RUNTIME_DIR"], "penguin-mail", "mcp.sock")
for _ in range(60):
    if os.path.exists(sock):
        break
    time.sleep(0.5)
assert oct(os.stat(sock).st_mode & 0o777) == "0o600", "socket is not private"
assert oct(os.stat(os.path.dirname(sock)).st_mode & 0o777) == "0o700", "folder is not private"

relay = subprocess.Popen([BIN, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
count = 0


def rpc(method, params=None):
    global count
    count += 1
    message = {"jsonrpc": "2.0", "id": count, "method": method, "params": params or {}}
    relay.stdin.write(json.dumps(message) + "\n")
    relay.stdin.flush()
    return json.loads(relay.stdout.readline())


def call(name, arguments):
    result = rpc("tools/call", {"name": name, "arguments": arguments})["result"]
    text = result["content"][0]["text"]
    return result["isError"], (json.loads(text) if not result["isError"] else text)


assert rpc("initialize", {"protocolVersion": "2025-06-18"})["result"]["serverInfo"]["name"] == "penguin-mail"
names = {tool["name"] for tool in rpc("tools/list")["result"]["tools"]}
assert {"list_mail", "send_email", "save_draft", "delete_contact", "create_event"} <= names, names
assert not {"change_setting", "run_command", "fetch_page", "export_mail"} & names, names

failed, accounts = call("list_accounts", {})
assert not failed and accounts["accounts"]
failed, inbox = call("list_mail", {"mailbox": "inbox", "limit": 3})
row = inbox["conversations"][0]
failed, _ = call("read_conversation", {"account": row["account"], "thread_id": row["thread_id"]})
assert not failed
target = [{"account": row["account"], "thread_id": row["thread_id"]}]
assert not call("organize", {"targets": target, "action": "flag"})[0]
assert not call("organize", {"targets": target, "action": "unflag"})[0]


def signed(saved):
    # A saved draft carries the account's signature, once however often it is saved.
    where = {"account": DANA, "thread_id": saved["thread_id"]}
    failed, read = call("read_conversation", where)
    assert not failed, read
    assert json.dumps(read).count("Penguin Office") == 1, read


DANA = "dana@fernwood.example"
message = {"account": DANA, "to": ["bo@example.com"], "subject": "Kites", "body": "Saturday?"}
failed, saved = call("save_draft", message)
assert not failed, saved
signed(saved)
draft = {"account": DANA, "message_id": saved["message_id"]}
assert draft["message_id"] in [d["message_id"] for d in call("list_drafts", {})[1]["drafts"]]
failed, text = call("edit_draft", {**draft, "subject": "Kites again"})
assert not failed, text
signed(text)
mine = [d for d in call("list_drafts", {})[1]["drafts"] if d["subject"] == "Kites again"]
assert len(mine) == 1, mine
failed, text = call("delete_draft", {**draft, "message_id": mine[0]["message_id"]})
assert not failed, text

for name, arguments, why in [
    ("list_mail", {"mailbox": 3}, "allowed values"),
    ("search_mail", {"query": "a", "path": "/etc/passwd"}, "not an argument"),
    ("change_setting", {"name": "threading", "value": False}, "no tool called"),
    ("search_mail", {"query": "x" * 300000}, "characters"),
    ("send_email", {"to": ["a@example.com"], "subject": "x", "body": "y", "attachments": [{"path": "/etc/hostname"}]}, "cannot be attached"),
]:
    failed, text = call(name, arguments)
    assert failed and why in text, (name, text)

relay.stdin.close()
assert relay.wait(timeout=10) == 0
open(os.environ["MCP_RESULT"], "w").write("ok\n")
