#!/usr/bin/env python3
"""Lists what the GTK app shows that the Mac app may lack.

Penguin Mail has two front ends, the GTK app in app/ and the SwiftUI app in
macos/, and a feature a person can use in one belongs in the other. Every
word the GTK app shows is in po/penguin-mail.pot with a reference under
app/. One that no code outside app/ holds as a string literal (client,
sync, domain, ffi and the Swift sources) is something only the GTK app
says: a feature the Mac app has not got, or has in words of its own, or
one that is Linux only. The template alone cannot tell: update-po.sh keeps
one file's references for a string several files share. macos/parity.toml
says which, file by file; this script lists each GTK-only string it does not
cover, and each covered string that is no longer GTK-only, so the list
shrinks as features reach the Mac. It names as well an entry with no strings
left, and a `why` that names a source file the repository does not have. It
cannot tell whether a `why` is still true: read the entry when its feature
changes.

It is a report for whoever maintains the Mac app, and never a reason to hold
up a change to the GTK app: it exits 0 whatever it finds.

    scripts/mac-parity.py            print what the list does not cover
    scripts/mac-parity.py --missing  print the known gaps, file by file

Run scripts/update-po.sh first: the check reads the template it writes.
"""

import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEMPLATE = ROOT / "po" / "penguin-mail.pot"
LEDGER = ROOT / "macos" / "parity.toml"
KINDS = ("linux_only", "mac_has", "missing")


def unquote(lines):
    return "".join(
        bytes(m, "utf-8").decode("unicode_escape").encode("latin-1").decode("utf-8")
        for m in re.findall(r'^"(.*)"$', "\n".join(lines), re.M)
    )


def entries():
    """Each msgid with the files that use it."""
    for block in TEMPLATE.read_text().split("\n\n"):
        lines = block.split("\n")
        refs = [
            ref.rsplit(":", 1)[0]
            for line in lines
            if line.startswith("#:")
            for ref in line[2:].split()
        ]
        start = next((i for i, l in enumerate(lines) if l.startswith("msgid ")), None)
        if start is None or not refs:
            continue
        end = next(
            i for i in range(start + 1, len(lines)) if not lines[i].startswith('"')
        )
        msgid = unquote([lines[start][len("msgid ") :]] + lines[start + 1 : end])
        if msgid:
            yield msgid, sorted(set(refs))


NAMED = re.compile(r"[\w-]+\.(?:swift|rs|md)\b")
SHARED = ("client/src", "sync/src", "domain/src", "ffi/src", "macos/Sources")
LITERAL = re.compile(r'"((?:[^"\\]|\\.)*)"', re.S)
ESCAPE = re.compile(r'\\(?:\n\s*|u\{([0-9a-fA-F]+)\}|(.))', re.S)
SIMPLE = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", '"': '"', "'": "'", "\\": "\\"}


def unescape(body):
    def one(m):
        if m.group(1):
            return chr(int(m.group(1), 16))
        if m.group(2) is None:
            return ""  # a line continuation
        return SIMPLE.get(m.group(2), m.group(2))

    return ESCAPE.sub(one, body)


def shared_literals():
    """Every string literal in the code the Mac app runs."""
    found = set()
    for top in SHARED:
        for path in (ROOT / top).rglob("*"):
            if path.suffix in (".rs", ".swift") and path.is_file():
                for m in LITERAL.finditer(path.read_text(errors="replace")):
                    found.add(unescape(m.group(1)))
    return found


def gtk_only_strings():
    """What only the GTK app says, by the file that says it."""
    shared = shared_literals()
    gtk_only = defaultdict(set)
    for msgid, files in entries():
        if msgid in shared:
            continue
        for f in files:
            if f.startswith("app/"):
                gtk_only[f].add(msgid)
    return gtk_only


def main():
    ledger = tomllib.loads(LEDGER.read_text())["files"]
    gtk_only = gtk_only_strings()

    if "--missing" in sys.argv:
        for path, entry in sorted(ledger.items()):
            missing = entry.get("missing")
            if missing:
                print(f"{path}: {entry.get('why', '')}")
                for words in ["every string"] if missing == "*" else missing:
                    print(f"    {words}")
        return

    problems = []
    names = {
        path.name
        for top in ("app", "client", "sync", "domain", "ffi", "macos/Sources", "docs")
        for path in (ROOT / top).rglob("*")
        if path.suffix in (".swift", ".rs", ".md")
    }
    for path, words in sorted(gtk_only.items()):
        entry = ledger.get(path, {})
        if any(entry.get(kind) == "*" for kind in KINDS):
            continue
        listed = set().union(*(set(entry.get(kind) or []) for kind in KINDS if entry.get(kind) != "*"))
        for msgid in sorted(words - listed):
            problems.append(f"{path}: only the GTK app says {msgid!r}")
    for path, entry in sorted(ledger.items()):
        if not (ROOT / path).exists():
            problems.append(f"{path}: listed in macos/parity.toml but gone")
            continue
        if not any(entry.get(kind) for kind in KINDS):
            problems.append(f"{path}: its entry lists no strings, so it covers nothing")
        for name in sorted(set(NAMED.findall(entry.get("why", ""))) - names):
            problems.append(f"{path}: why names {name}, which is gone")
        for kind in KINDS:
            listed = entry.get(kind)
            if not listed or listed == "*":
                continue
            for msgid in listed:
                if msgid not in gtk_only.get(path, set()):
                    problems.append(
                        f"{path}: {kind} lists {msgid!r}, which is no longer GTK-only there"
                    )
    for line in problems:
        print(line)
    if problems:
        print(
            f"\n{len(problems)} lines for the Mac app's maintainer. Port each feature, or say "
            "in macos/parity.toml why the Mac does without it (linux_only), has it in "
            "its own words (mac_has), or still lacks it (missing). Remove an entry once "
            "it no longer applies. A change to the GTK app does not have to."
        )
    else:
        print("macos/parity.toml covers every string only the GTK app shows.")


if __name__ == "__main__":
    main()
