"""Compare vendored sources against the supplied import baseline. Python 3.11+."""
import hashlib, json, tomllib
from pathlib import Path
root=Path(__file__).resolve().parents[1]
source=root/'upstream'
manifest=json.loads((source/'sources.json').read_text(encoding='utf8'))
patch=tomllib.loads((root/'Cargo.toml').read_text(encoding='utf8'))['patch']['crates-io']
fail=[]
if set(patch)!=set(manifest):fail.append('unexpected patch set')
for name,record in manifest.items():
    folder=source/name
    if patch.get(name,{}).get('path')!='upstream/'+name:fail.append('wrong patch '+name)
    files={p.relative_to(folder).as_posix():hashlib.sha256(p.read_bytes()).hexdigest()
           for p in folder.rglob('*') if p.is_file()}
    mismatched=[k for k in sorted(set(files)|set(record['files'])) if files.get(k)!=record['files'].get(k)]
    fail.extend(f'{name}/{k}' for k in mismatched)
    print(name,record['version'],len(files),'files',len(mismatched),'differences')
if fail:raise SystemExit('Review changes before updating the baseline.\n'+'\n'.join(fail))
print('All source files match the recorded import baseline.')
