"""Compare native Rebased document saving with its recorded fixture."""
from pathlib import Path
import argparse,base64,json
root=Path.cwd()
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--update',action='store_true')
args=parser.parse_args()
lines=(root/'artifacts/reference-save/save-lifecycle.txt').read_text(encoding='utf-8-sig').splitlines()
assert lines[:2]==['SETTINGS\tdeactivate=true\tidle=false\ttimeout=15','CTRL_S\t[SaveAll]'],lines[:2]
result={}
for line in lines[2:]:
    if not line.strip() or line.startswith('# '):continue
    phase,index,memory,disk,dirty,opened=line.split('\t')
    state=dict(memory=base64.b64decode(memory).decode(),disk=base64.b64decode(disk).decode(),dirty=dirty=='true',open=opened=='true')
    key=phase+'-'+index
    assert key not in result,key
    result[key]=state
assert len(result)==14,len(result)
target=root/'tests/data/save-lifecycle-oracle.json'
if args.update:target.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
else:assert json.loads(target.read_text(encoding='utf-8'))==result,'The native saving states differ from the fixture.'

views={}
for line in lines:
    if not line.startswith('# VIEW\t'):continue
    _,phase,index,caret,start,end=line.split('\t')
    views[phase+'-'+index]=dict(caret=int(caret),start=int(start),end=int(end))
view_target=root/'tests/data/closed-view-oracle.json'
if args.update:view_target.write_text(json.dumps(views,indent=2)+'\n',encoding='utf-8')
else:assert json.loads(view_target.read_text(encoding='utf-8'))==views,'The native closed editor states changed.'
assert views['edited-0']==views['reopened-0']==dict(caret=8,start=3,end=8)
print(json.dumps(dict(result='passed',states=len(result),deactivate=True,idle=False,inactive_timeout=15,ctrl_s='SaveAll')))
