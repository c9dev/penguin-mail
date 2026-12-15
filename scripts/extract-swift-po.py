#!/usr/bin/env python3
"""Writes a .pot of the words the native Mac views pass to tr("...").

    scripts/extract-swift-po.py OUT.pot FILE.swift...

xgettext reads Swift as C and trips on multi-line strings and string
interpolation, so this walks the source itself: it skips comments and every
string literal except the one right after `tr(`. A tr literal with an
interpolation is an error, because its text could never be looked up; put a
{name} in it and pass the value to fill() instead.
"""
import re
import sys

ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", '"': '"', "'": "'", "\\": "\\"}


def literals(text):
    """Yield (offset, body, interpolated, end) for each single-line string."""
    i, n = 0, len(text)
    while i < n:
        two = text[i:i + 2]
        if two == "//":
            i = text.find("\n", i)
            i = n if i < 0 else i
        elif two == "/*":
            i = text.find("*/", i)
            i = n if i < 0 else i + 2
        elif text.startswith('"""', i):
            i = text.find('"""', i + 3)
            i = n if i < 0 else i + 3
        elif text[i] == '"':
            start, j, body, interp = i, i + 1, [], False
            while j < n and text[j] != '"':
                if text[j] == "\\":
                    nxt = text[j + 1]
                    if nxt == "(":
                        interp = True
                        depth, j = 1, j + 2
                        while depth and j < n:
                            depth += {"(": 1, ")": -1}.get(text[j], 0)
                            j += 1
                        continue
                    body.append(ESCAPES.get(nxt, nxt))
                    j += 2
                else:
                    body.append(text[j])
                    j += 1
            yield start, "".join(body), interp
            i = j + 1
        else:
            i += 1


def quote(s):
    out = s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t")
    return '"' + out + '"'


def main(out, files):
    found = {}
    for path in files:
        text = open(path, encoding="utf-8").read()
        for offset, body, interp in literals(text):
            if not re.search(r"(?<![\w.])tr\(\s*$", text[max(0, offset - 40):offset]):
                continue
            line = text.count("\n", 0, offset) + 1
            if interp:
                sys.exit(f"{path}:{line}: tr() takes a plain string; use fill() for values")
            found.setdefault(body, []).append(f"{path}:{line}")
    with open(out, "w", encoding="utf-8") as f:
        f.write('msgid ""\nmsgstr ""\n"Content-Type: text/plain; charset=UTF-8\\n"\n\n')
        for body, refs in found.items():
            f.write("".join(f"#: {r}\n" for r in refs))
            f.write(f"msgid {quote(body)}\nmsgstr \"\"\n\n")


main(sys.argv[1], sys.argv[2:])
