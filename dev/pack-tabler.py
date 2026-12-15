#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Packs Tabler's whole outline set for folder symbols (Properties ›
Customization): data/icons/tabler-all.zst, one line per icon,
"name<TAB>category<TAB>tags<TAB>svg", zstd-compressed.

  npm pack @tabler/icons; tar xzf tabler-icons-*.tgz
  cargo run --release -p tuck-core --example convert_icons -- package/icons/outline /tmp/sym
  python3 dev/pack-tabler.py package/icons.json /tmp/sym data/icons/tabler-all.zst
"""
import json, os, sys

import zstandard  # pip install zstandard

index, sym, out = sys.argv[1:4]
meta = json.load(open(index))
lines = []
for f in sorted(os.listdir(sym)):
    if not f.endswith(".svg"):
        continue
    name = f[:-4]
    m = meta.get(name, {})
    svg = open(os.path.join(sym, f)).read().replace("\n", "").replace("\t", " ")
    tags = " ".join(str(t) for t in m.get("tags", []))
    lines.append(f"{name}\t{m.get('category', '')}\t{tags}\t{svg}\n")
data = "".join(lines).encode()
open(out, "wb").write(zstandard.ZstdCompressor(level=19).compress(data))
print(f"{len(lines)} icons, {len(data)} bytes, {os.path.getsize(out)} packed")
