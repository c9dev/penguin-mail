#!/usr/bin/env python3
"""Writes a .pot of the words the native Mac views pass to tr("...").

    scripts/extract-swift-po.py OUT.pot FILE.swift...
    scripts/extract-swift-po.py --self-test

xgettext reads Swift as C and trips on multi-line strings and string
interpolation, so this walks the source itself: it skips comments and string
literals, and reads the argument of each call to tr. That argument must be one
plain "..." literal, because anything else could never be looked up. A
concatenation, an interpolation, a raw or multi-line string, a variable or a
bad escape is an error with the file and line; put a {name} in the text and
pass the value to fill() instead.
"""
import re
import sys

ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", '"': '"', "'": "'", "\\": "\\"}
CALL = re.compile(r"(?<![\w.])tr\(\s*")
DECLARATION = re.compile(r"\bfunc\s+$")


class Unreadable(Exception):
    offset = 0


def skip_string(text, i):
    """Index after the string literal (any kind) that starts at text[i]."""
    n = len(text)
    hashes = 0
    while text[i] == "#":
        hashes, i = hashes + 1, i + 1
    close = '"' * (3 if text.startswith('"""', i) else 1) + "#" * hashes
    i += len(close) - hashes
    escape = "\\" + "#" * hashes
    while i < n and not text.startswith(close, i):
        if text.startswith(escape, i) and i + len(escape) < n:
            i += len(escape) + 1
            if text[i - 1] == "(":
                depth = 1
                while depth and i < n:
                    depth += {"(": 1, ")": -1}.get(text[i], 0)
                    i += 1
        else:
            i += 1
    return min(n, i + len(close))


def plain_literal(text, i):
    """(body, index after) of the plain "..." at text[i], or Unreadable."""
    if text[i] != '"' or text.startswith('"""', i):
        raise Unreadable("tr() takes one plain \"...\" string")
    body, j, n = [], i + 1, len(text)
    while j < n and text[j] != '"':
        c = text[j]
        if c == "\n":
            raise Unreadable("a tr() string ends at its line")
        if c != "\\":
            body.append(c)
            j += 1
            continue
        nxt = text[j + 1:j + 2]
        if nxt == "(":
            raise Unreadable("tr() takes a plain string; use fill() for values")
        if nxt == "u":
            hexa = re.match(r"\{([0-9A-Fa-f]{1,8})\}", text[j + 2:])
            if not hexa:
                raise Unreadable("bad \\u{...} escape")
            body.append(chr(int(hexa.group(1), 16)))
            j += 2 + hexa.end()
        elif nxt in ESCAPES:
            body.append(ESCAPES[nxt])
            j += 2
        else:
            raise Unreadable(f"unknown escape \\{nxt}")
    if j >= n:
        raise Unreadable("unterminated string")
    return "".join(body), j + 1


def calls(text):
    """Yield (offset, msgid) for each tr call; raise Unreadable for a bad one."""
    i, n = 0, len(text)
    while i < n:
        two = text[i:i + 2]
        if two == "//":
            i = text.find("\n", i)
            i = n if i < 0 else i
        elif two == "/*":
            i = text.find("*/", i)
            i = n if i < 0 else i + 2
        elif text[i] == '"' or (text[i] == "#" and re.match(r"#+\"", text[i:i + 40])):
            i = skip_string(text, i)
        else:
            m = CALL.match(text, i)
            if m and not DECLARATION.search(text[max(0, i - 12):i]):
                try:
                    body, j = plain_literal(text, m.end())
                    after = re.compile(r"\s*").match(text, j).end()
                    if text[after:after + 1] != ")":
                        raise Unreadable("tr() takes one string and nothing else")
                except Unreadable as err:
                    err.offset = i
                    raise
                yield i, body
                i = j
            else:
                i = m.end() if m else i + 1


def scan(path, text):
    found = []
    try:
        for offset, body in calls(text):
            found.append((body, f"{path}:{text.count(chr(10), 0, offset) + 1}"))
    except Unreadable as err:
        line = text.count("\n", 0, err.offset) + 1
        sys.exit(f"{path}:{line}: {err}")
    return found


def quote(s):
    out = s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t")
    return '"' + out + '"'


def main(out, files):
    found = {}
    for path in files:
        with open(path, encoding="utf-8") as f:
            for body, ref in scan(path, f.read()):
                found.setdefault(body, []).append(ref)
    with open(out, "w", encoding="utf-8") as f:
        f.write('msgid ""\nmsgstr ""\n"Content-Type: text/plain; charset=UTF-8\\n"\n\n')
        for body, refs in found.items():
            f.write("".join(f"#: {r}\n" for r in refs))
            f.write(f"msgid {quote(body)}\nmsgstr \"\"\n\n")


def self_test():
    def ids(src):
        return [b for b, _ in scan("t.swift", src)]

    def refused(src):
        try:
            scan("t.swift", src)
        except SystemExit as err:
            return str(err).startswith("t.swift:")
        return False

    assert ids('x = tr("Save")') == ["Save"]
    assert ids('tr(\n  "Save"\n)') == ["Save"]
    assert ids(r'tr("a \"b\" \u{2026} \n")') == ['a "b" \u2026 \n']
    assert ids('// tr("no")\n/* tr("no") */ let s = "tr(\\"no\\")"') == []
    assert ids('let s = #"tr("no")"#; let t = """\ntr("no")\n"""') == []
    assert ids('PenguinMailFFI.tr(msgid: m); public func tr(_ msgid: String)') == []
    assert ids('fill(tr("Saved {file}"), ["file": n])') == ["Saved {file}"]
    assert ids('let s = "ends in a backslash\\') == []
    for bad in ['tr("a" + "b")', 'tr("""\nx\n""")', 'tr(#"x"#)', 'tr(name)',
                'tr("a \\(b)")', 'tr("a\\q")', 'tr("a", "b")', 'tr("a\nb")']:
        assert refused(bad), bad
    print("extract-swift-po: self-test passed")


if sys.argv[1:] == ["--self-test"]:
    self_test()
else:
    main(sys.argv[1], sys.argv[2:])
