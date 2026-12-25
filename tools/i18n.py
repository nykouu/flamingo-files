#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Flamingo Files' translations (crates/tuck-core/src/i18n.rs).

  tools/i18n.py pot      po/flamingo-files.pot: every text the code marks,
                         t("…"), tr!("…", …), n_!("…") and tn("…", "…", n)
  tools/i18n.py merge    the pot merged into each po/LANG.po (msgmerge),
                         new texts left untranslated, gone ones made obsolete
  tools/i18n.py check    each catalogue's untranslated texts, counted

The catalogues are built into the program, so a change shows at the next
build. A translation keeps the text's {} (or puts them in another order as
{0}, {1}…).
"""
import os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
POT = os.path.join(ROOT, "po", "flamingo-files.pot")
LANGS = ["de", "es", "fr", "pt_BR"]

STR = r'"((?:[^"\\]|\\.)*)"'
ONE = re.compile(r'(?<![A-Za-z0-9_])(?:t|tr!|n_!|i18n::t)\(\s*' + STR)
RAW = re.compile(r'r(#+)"[\s\S]*?"\1|(?<![A-Za-z0-9_])r"[^"]*"')
PLURAL = re.compile(r'(?<![A-Za-z0-9_])tn\(\s*' + STR + r'\s*,\s*' + STR)


def rust_to_po(s):
    # (Rust's escapes are C's for these texts; a line break is \n either way)
    # (a backslash at a line's end: the break and the next line's indent go)
    s = re.sub(r"\\\n\s*", "", s)
    s = s.replace("\n", "\\n")
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m.group(1), 16)), s)
    s = s.replace("\\'", "'")
    return s


def collect():
    seen = {}
    for base, _, files in os.walk(os.path.join(ROOT, "crates")):
        for f in sorted(files):
            if not f.endswith(".rs") or f == "i18n.rs":
                continue
            path = os.path.join(base, f)
            rel = os.path.relpath(path, ROOT)
            text = open(path, encoding="utf-8").read()
            k = text.find("#[cfg(test)]")
            if k >= 0:
                text = text[:k]
            # (raw strings hold no marked texts, but may look as if they do:
            # blanked, their lines kept)
            text = RAW.sub(lambda m: re.sub(r"[^\n]", " ", m.group(0)), text)
            for m in PLURAL.finditer(text):
                line = text.count("\n", 0, m.start()) + 1
                key = (rust_to_po(m.group(1)), rust_to_po(m.group(2)))
                seen.setdefault(key, []).append("%s:%d" % (rel, line))
            for m in ONE.finditer(text):
                line = text.count("\n", 0, m.start()) + 1
                key = (rust_to_po(m.group(1)), None)
                seen.setdefault(key, []).append("%s:%d" % (rel, line))
    return seen


def write_pot():
    seen = collect()
    out = ['msgid ""', 'msgstr ""', '"Project-Id-Version: flamingo-files\\n"', '"Content-Type: text/plain; charset=UTF-8\\n"',
           '"Plural-Forms: nplurals=2; plural=(n != 1);\\n"', ""]
    for (one, many), refs in sorted(seen.items(), key=lambda kv: kv[1][0]):
        out.append("#: " + " ".join(refs[:6]))
        out.append('msgid "%s"' % one)
        if many is not None:
            out.append('msgid_plural "%s"' % many)
            out.append('msgstr[0] ""')
            out.append('msgstr[1] ""')
        else:
            out.append('msgstr ""')
        out.append("")
    open(POT, "w", encoding="utf-8").write("\n".join(out))
    print("%s: %d texts" % (os.path.relpath(POT, ROOT), len(seen)))


def merge():
    for l in LANGS:
        po = os.path.join(ROOT, "po", l + ".po")
        subprocess.run(["msgmerge", "-q", "--no-fuzzy-matching", "--update", "--backup=none", po, POT], check=True)
    print("merged into", ", ".join(LANGS))


def check():
    for l in LANGS:
        po = os.path.join(ROOT, "po", l + ".po")
        r = subprocess.run(["msgfmt", "-c", "--statistics", "-o", "/dev/null", po], capture_output=True, text=True)
        print(l + ":", (r.stderr or r.stdout).strip())


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "pot"
    {"pot": write_pot, "merge": merge, "check": check}[cmd]()
