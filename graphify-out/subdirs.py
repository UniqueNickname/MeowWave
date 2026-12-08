import json
from pathlib import Path
detect = json.loads(Path('graphify-out/.graphify_detect.json').read_text(encoding='utf-8'))
scan_root = detect.get('scan_root', '')
from graphify.detect import detect as _unused  # noqa
# collect all file lists across types
all_files = []
for key in ('code', 'document', 'paper', 'image', 'video'):
    all_files.extend(detect.get('files', {}).get(key, []))
# exclude graphify-out sidecars
prefix = scan_root + '/graphify-out/'
files = [f for f in all_files if not f.startswith(prefix)]
counts = {}
for f in files:
    stripped = f[len(scan_root):]
    parts = [p for p in stripped.split('\\') if p]
    # first component, or '(root)' if no subdirectory
    label = parts[0] if len(parts) > 1 else '(root)'
    counts[label] = counts.get(label, 0) + 1
# rank top 5
ranked = sorted(counts.items(), key=lambda x: -x[1])[:5]
print('Corpus:', len(all_files), 'files')
print('total_words:', detect.get('total_words'))
for name, count in ranked:
    print(f'  {name}: {count} files')
print('skipped_sensitive:', detect.get('skipped_sensitive'))