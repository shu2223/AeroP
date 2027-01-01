"""Generate a dependency inventory and retain copyright notices from locally installed crates."""
from pathlib import Path
import subprocess as sp,json,hashlib,sys
targets=['x86_64-pc-windows-msvc','x86_64-unknown-linux-musl']
data=json.loads(sp.check_output(['cargo','metadata','--locked','--format-version','1',*[arg for target in targets for arg in ('--filter-platform',target)]]))
selected = set()
for target in targets:
    rows = sp.check_output(['cargo','tree','--locked','--target',target,
                            '--prefix','none','--format','{p}','--no-dedupe'], encoding='utf-8')
    selected.update(tuple(row.split()[:2]) for row in rows.splitlines() if row.strip())
pkgs=[p for p in data['packages'] if p['source'] and (p['name'],'v'+p['version']) in selected]
assert {i for i in selected if i[0] != 'aerop3'} == {(p['name'],'v'+p['version']) for p in pkgs}
report=Path(sys.argv[1]) if len(sys.argv)>1 else Path('outputs/reports')
texts={}
missing=[]
listing=[]
for p in sorted(pkgs,key=lambda x:(x['name'],x['version'])):
    folder=Path(p['manifest_path']).parent
    name=p['name']+' '+p['version']
    ids=[]
    for file in sorted(folder.iterdir()):
        if file.is_file() and file.name.upper().startswith(('LICENSE','LICENCE','NOTICE','COPYING','COPYRIGHT','UNLICENSE')) and file.stat().st_size<150000:
            value=file.read_text(encoding='utf8',errors='replace').strip()
            ident=hashlib.sha256(value.encode()).hexdigest()[:12]
            ids.append(ident)
            texts[ident]=value
    extra=Path('docs/licenses')/(p['name']+'.txt')
    if not ids and extra.is_file():
        value=extra.read_text(encoding='utf8').strip()
        ident=hashlib.sha256(value.encode()).hexdigest()[:12]
        texts[ident]=value
        ids.append(ident)
    if not ids:missing.append(name)
    listing.append(dict(crate=p['name'],version=p['version'],license=p['license'],texts=ids))
report.mkdir(parents=True,exist_ok=True)
(report/'licenses.json').write_text(json.dumps(dict(platforms=targets,packages=listing,missing_text=missing),indent=1),encoding='utf8')
with (report/'THIRD_PARTY_NOTICES.txt').open('w',encoding='utf8') as f:
    for item in listing:
        print(item['crate'],item['version'],item['license'],', '.join(item['texts']),file=f)
    for key,txt in texts.items(): print('\n--- '+key+' ---\n'+txt,file=f)
print('crates',len(pkgs),'no top-level notice',len(missing))
