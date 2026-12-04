import re, sys
from pathlib import Path
def anchors(text):
    out=set(); seen={}
    for line in text.splitlines():
        m=re.match(r'^(#{1,6})\s+(.*)$', line)
        if not m: continue
        h=re.sub(r'<!--.*?-->','',m.group(2)).strip()
        h=re.sub(r'`','',h).lower()
        h=re.sub(r'[^\w\- ]','',h).replace(' ','-')
        n=seen.get(h,0); seen[h]=n+1
        out.add(h if n==0 else f'{h}-{n}')
    return out
errors=0
for f in sys.argv[1:]:
    p=Path(f); text=p.read_text()
    for target in re.findall(r'\]\(([^)\s]+)\)', text):
        if '://' in target or target.startswith('mailto:'): continue
        path, _, frag = target.partition('#')
        dest = p if not path else (p.parent/path)
        if not dest.exists(): print(f'{f}: broken {target}'); errors+=1; continue
        if frag and dest.suffix=='.md' and frag not in anchors(dest.read_text()):
            print(f'{f}: missing anchor {target}'); errors+=1
print(f'checked {len(sys.argv)-1} files, {errors} errors'); sys.exit(1 if errors else 0)
