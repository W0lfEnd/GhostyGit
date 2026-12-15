"""Prepare isolated, controlled Git transports and hooks for native progress tests."""
import json
import subprocess
import sys
from pathlib import Path

root = Path(sys.argv[1]).resolve()
mode = sys.argv[2]
menu = json.loads(subprocess.check_output([sys.executable, str(Path(__file__).with_name("create-menu-fixture.py")), str(root), "--all-refs"], text=True))
repo = Path(menu["repo"])
controls = root / "controls"
controls.mkdir()

def git(*args):
    return subprocess.check_output(["git", "-C", str(repo), *args], text=True, stderr=subprocess.PIPE).strip()

helper = controls / "operation.py"
helper.write_text('''import os,subprocess,sys,time
from pathlib import Path
p=Path(__file__).parent
mode=MODE
if mode=='modal' and sys.argv[-1]!='prepared':sys.exit(0)
(p/'entered').write_text(str(os.getpid()))
def wait(name):
 end=time.monotonic()+40
 while not (p/name).exists():
  if time.monotonic()>end:sys.exit(1)
  time.sleep(.02)
if mode=='fetch':
 wait('count');sys.stderr.write('remote: Counting objects: 2500\\r');sys.stderr.flush()
 wait('compress');sys.stderr.write('remote: Compressing objects: 50%\\r');sys.stderr.flush()
 wait('receive');sys.stderr.write('remote: Receiving objects: 50%\\r');sys.stderr.flush()
 wait('resolve');sys.stderr.write('remote: Resolving deltas: 80%\\r');sys.stderr.flush()
wait('release')
if mode=='fetch':sys.exit(subprocess.call(['git','upload-pack',*sys.argv[1:]]))
''' .replace("MODE", repr(mode)), encoding="utf-8")
command = f'"{sys.executable.replace(chr(92), "/")}" "{helper.as_posix()}"'
if mode == "fetch":
    git("config", "remote.origin.uploadpack", command)
elif mode in ("opening", "modal"):
    hook = repo / ".git/hooks" / ("progress-fsmonitor" if mode == "opening" else "reference-transaction")
    hook.write_text(f'#!/bin/sh\nexec {command} "$@"\n', encoding="utf-8", newline="\n")
    hook.chmod(0o755)
    if mode == "opening":
        git("config", "core.fsmonitor", hook.as_posix())
    else:
        # Install the transaction hook after the initial stash exists.
        hook.rename(hook.with_suffix(".inactive"))
        git("stash", "push", "-m", "Progress fixture")
        hook.with_suffix(".inactive").rename(hook)
else:
    raise ValueError("Unknown progress fixture mode.")
menu.update(controls=str(controls), head=git("rev-parse", "HEAD"))
print(json.dumps(menu))
