"""Verify the host layout: config lives at <plugin dir>/config, no SVCD_CONFIG."""
import json
import os
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1] if len(sys.argv) > 1 else r"target\\debug\\ddns.exe"

cfg = """
[scheduler]
cron = "0 */5 * * * *"

[[detect]]
priority = 10
kind = "http"
url = "https://ipinfo.io/ip"
timeout = 3000
family = "v4"

[[provider]]
kind = "cloudflare"
alias = "cf-host"
zone = "example.com"
record = "home"
record_type = "A"
token = "definitely-not-a-real-token"
"""

root = tempfile.mkdtemp(prefix="ddns-plugin-")
with open(os.path.join(root, "config"), "w", encoding="utf-8") as handle:
    handle.write(cfg)

env = os.environ.copy()
env.pop("SVCD_CONFIG", None)
env["SVCD_PLUGIN_DIR"] = root
env["SVCD_PLUGIN_ID"] = "ddns"

proc = subprocess.Popen(
    [EXE], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env
)


def send(frame):
    proc.stdin.write(json.dumps(frame) + "\n")
    proc.stdin.flush()


time.sleep(0.5)
send({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "status", "arguments": {}}})
time.sleep(20)
send({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "status", "arguments": {}}})
time.sleep(0.5)
send({"jsonrpc": "2.0", "id": 3, "method": "svcd.shutdown"})

out, err = proc.communicate(timeout=30)
print(out)
print("=== stderr ===")
print(err)
print("=== exit:", proc.returncode)
