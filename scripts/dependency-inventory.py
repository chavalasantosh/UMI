"""Generate a registry and local package inventory from locked Cargo metadata."""
import subprocess, json, csv, tomllib
from pathlib import Path
root=Path(__file__).resolve().parents[1]
data=json.loads(subprocess.check_output(['cargo','metadata','--locked','--format-version','1'],cwd=root))
vendored=json.loads((root/'upstream/sources.json').read_text(encoding='utf8'))
checks={(r['name'],r['version']):r.get('checksum','') for r in tomllib.loads((root/'Cargo.lock').read_text(encoding='utf8'))['package']}
with (root/'dependencies.csv').open('w',encoding='utf8',newline='') as f:
    out=csv.writer(f)
    out.writerow(['Package','Version','Source','Declared license','Repository','Original crate SHA256'])
    for p in sorted(data['packages'],key=lambda x:(x['name'],x['version'])):
        name=p['name']
        kind='UMI workspace' if p['id'] in data['workspace_members'] else 'Local OpenMLS' if name in vendored else p['source']
        out.writerow([name,p['version'],kind,p['license'],p['repository'],vendored.get(name,{}).get('crate_sha256') or checks[name,p['version']]])
