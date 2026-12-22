#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Refresh crates/tuck-core/data/supported-devices.tsv.gz from Google Play's
list of supported devices: the names phones go by in the sidebar
(tuck_core::devname). Run from the repository's root:

    python3 dev/supported-devices.py

It keeps each device's maker, its name, its code name and its model, and
leaves out the rows with no name."""

import csv
import datetime
import gzip
import io
import urllib.request

URL = "https://storage.googleapis.com/play_public/supported_devices.csv"
OUT = "crates/tuck-core/data/supported-devices.tsv.gz"

raw = urllib.request.urlopen(URL, timeout=120).read()
# (UTF-16 with its byte order mark)
text = raw.decode("utf-16")
rows = set()
reader = csv.reader(io.StringIO(text))
next(reader)
for row in reader:
    if len(row) < 4:
        continue
    brand, name, device, model = (x.strip().replace("\t", " ") for x in row[:4])
    if name:
        rows.add((brand, name, device, model))
rows = sorted(rows, key=lambda x: (x[0].lower(), x[1].lower(), x[2], x[3]))
head = (
    f"# Google Play's supported devices ({URL}), {datetime.date.today()}\n"
    "# Retail Branding\tMarketing Name\tDevice\tModel; rows without a marketing name left out\n"
)
body = "".join("\t".join(r) + "\n" for r in rows)
with gzip.GzipFile(OUT, "wb", compresslevel=9, mtime=0) as f:
    f.write((head + body).encode())
print(f"{len(rows)} devices written to {OUT}")
