"""Smoke-test the ddns plugin binary over protocol 1 (newline JSON-RPC).

Runs ~35 s: one cron cycle, one forced cycle, status before and after.
"""
import json
import os
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1] if len(sys.argv) > 1 else r"target\\debug\\ddns.exe"

cfg = """
[scheduler]
cron = "*/15 * * * * *"

[[detect]]
priority = 10
kind = "http"
url = "https://ipinfo.io/ip"
timeout = 3000
family = "v4"

[[provider]]
kind = "cloudflare"
alias = "cf-test"
zone = "example.com"
record = "home"
record_type = "A"
ttl = 0
token = "definitely-not-a-real-token"
"""

tmp = tempfile.mkdtemp(prefix="ddns-smoke-")
cfg_path = os.path.join(tmp, "ddns.toml")
with open(cfg_path, "w", encoding="utf-8") as handle:
    handle.write(cfg)

env = os.environ.copy()
env.update({"SVCD_CONFIG": cfg_path, "SVCD_PLUGIN_ID": "ddns", "SVCD_PLUGIN_DIR": tmp})

proc = subprocess.Popen(
    [EXE], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env
)


def send(frame):
    proc.stdin.write(json.dumps(frame) + "\n")
    proc.stdin.flush()


def call(call_id, name):
    send({"jsonrpc": "2.0", "id": call_id, "method": "tools/call", "params": {"name": name, "arguments": {}}})


time.sleep(0.5)
send({"jsonrpc": "2.0", "id": 1, "method": "svcd.ping"})
time.sleep(1)
call(2, "status")          # mid-cycle: proves status answers while the cycle runs
time.sleep(20)
call(3, "status")          # after the first cycle: next_tick must be set
time.sleep(1)
call(4, "update_now")      # force a cycle out of band
time.sleep(18)
call(5, "status")
time.sleep(1)
send({"jsonrpc": "2.0", "id": 6, "method": "svcd.shutdown"})

out, err = proc.communicate(timeout=40)
print("=== stdout ===")
for line in out.splitlines():
    print(line)
print("=== stderr ===")
print(err)
print("=== exit:", proc.returncode)
