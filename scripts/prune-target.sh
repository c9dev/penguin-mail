#!/usr/bin/env bash
# Deletes what cargo and rustc leave in target/ and never read again: old
# copies of build units, the incremental caches that went with them and,
# on macOS, the object files of earlier compiles.
#   scripts/prune-target.sh              delete all three
#   scripts/prune-target.sh --objects    delete only the object files
#   scripts/prune-target.sh --dry-run    say what it would delete
#   scripts/prune-target.sh DIR          prune DIR rather than target/
#
# Cargo names each unit (a library, a test binary, a build script) by a
# hash of what went into it. A change to a Cargo.toml or Cargo.lock moves
# the hash of every workspace crate downstream, and the old copies stay:
# about 10 GiB a time for this workspace. Run this after a commit, a pull
# or a checkout that changes a manifest or the lock file.
#
# It first asks cargo which units the gate's two builds use, `cargo test
# --workspace --no-run` and `cargo clippy --workspace --all-targets`,
# which builds whatever of them is missing. Those stay, and so does the
# newest copy of any unit they do not use, such as one only
# `cargo test -p X --features Y` builds. Units are told apart by package,
# target, features, profile, source path and whether clippy built them.
# Older copies go, with every unit built against one that goes. A copy
# another command used is rebuilt the next time that command runs.
# Only the folder those builds use loses units, and none does when one
# of them fails. It reads cargo's build-dir layout
# (build/<package>/<hash>/); an older cargo's target/ has no such
# folders and is left alone.
#
# A macOS debug build leaves its debug information in the object files
# rustc wrote, and each linked binary lists the ones it reads. Every
# compile of a crate writes a new set beside the old and nothing deletes
# the old, so a day of edits leaves tens of GiB. The objects no binary
# lists go, which rebuilds nothing and keeps every backtrace's lines.
# --objects does only this and runs no cargo: run it every day or so.
set -euo pipefail

cd "$(dirname "$0")/.."
dry_run=0
objects_only=0
target=${CARGO_TARGET_DIR:-target}
for arg in "$@"; do
    case $arg in
        --dry-run) dry_run=1 ;;
        --objects) objects_only=1 ;;
        -h|--help) sed -n '2,34p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "prune-target.sh: unknown option $arg" >&2; exit 2 ;;
        *) target=$arg ;;
    esac
done
[[ -d $target ]] || { echo "prune-target.sh: no folder $target" >&2; exit 1; }

# Deleting a unit a running build is about to link would break that build.
# Cargo's own locks, taken below, keep builds out of each folder while it
# is pruned; this refuses to start while any cargo runs at all.
if pgrep -x cargo >/dev/null; then
    echo "prune-target.sh: cargo is running; run this when it is done" >&2
    exit 1
fi

used=$(mktemp)
trap 'rm -f "$used"' EXIT
export CARGO_TARGET_DIR=$target
if [[ $objects_only == 0 ]]; then
    # Neither the time a unit was built nor the time it was last read says
    # which copy the tree uses now: a checkout back to an older branch uses
    # copies built before the ones it left, and the file systems here
    # update access times at most once a day. Cargo knows, and reports
    # every unit a build uses, fresh ones included. The flags are the
    # gate's own, since clippy rebuilds a unit whose arguments changed.
    # A build that stops early reports only part of what it uses, so a
    # failed one leaves every unit and cache where it is.
    if ! cargo test --workspace --no-run --message-format=json >"$used"; then
        echo "note: the tests did not build; only objects go this time" >&2
        objects_only=1
    elif ! cargo clippy --workspace --all-targets --message-format=json -- -D warnings >>"$used"; then
        echo "note: clippy failed; only objects go this time" >&2
        objects_only=1
    fi
fi

python3 - "$target" "$dry_run" "$used" "$objects_only" <<'EOF'
import collections, concurrent.futures, fcntl, json, os, shutil, subprocess, sys

target, dry_run = sys.argv[1], sys.argv[2] == "1"
objects_only = sys.argv[4] == "1"


UPLIFTED = {"bin": "bin-", "example": "example-", "dylib": "lib-",
            "cdylib": "lib-", "staticlib": "lib-"}


def unit_of(path):
    """The unit folder holding `path`, .../build/<package>/<hash>/out/<file>."""
    parts = path.split(os.sep)
    for i in range(len(parts) - 3, 0, -1):
        if parts[i] == "build" and parts[i + 3] == "out":
            return os.sep.join(parts[:i + 3])
    return None


def used_units(messages):
    """The unit folders cargo reported in `messages`, and the units it
    named only by their copy in the profile folder, as (package, target)."""
    units, uplifted = set(), set()
    with open(messages) as f:
        for line in f:
            try:
                m = json.loads(line)
            except ValueError:
                continue
            files = m.get("filenames") or []
            files += [m[k] for k in ("executable", "out_dir") if m.get(k)]
            found = {unit_of(os.path.realpath(f)) for f in files}
            units |= found - {None}
            if None in found and m.get("target"):
                # path+file:///…/app#mailrs@1.1.1, or …/mailrs#1.1.1 when
                # the folder carries the package's name.
                url, _, fragment = m["package_id"].partition("#")
                package = fragment.split("@")[0] if "@" in fragment else url.rstrip("/").rsplit("/", 1)[-1]
                for kind in m["target"].get("kind", []):
                    if kind in UPLIFTED:
                        uplifted.add((package, UPLIFTED[kind] + m["target"]["name"].replace("-", "_")))
    return units, uplifted


reported, uplifted = used_units(sys.argv[3])


def size(paths):
    """The space deleting `paths` gives back. rustc hard-links objects
    between a unit and its incremental cache, so a file counts once, and
    only when every link to it goes."""
    links = {}
    for path in paths:
        walked = os.walk(path) if os.path.isdir(path) else [("", [], [path])]
        for root, _, files in walked:
            for name in files:
                try:
                    st = os.lstat(os.path.join(root, name))
                except OSError:
                    continue
                seen = links.setdefault((st.st_dev, st.st_ino), [st.st_blocks * 512, st.st_nlink, 0])
                seen[2] += 1
    return sum(blocks for blocks, nlink, found in links.values() if found >= nlink)


def amount(n):
    return f"{n / 2**30:.1f} GiB" if n >= 2**30 else f"{n / 2**20:.0f} MiB"


def profile_dirs(top):
    """Each folder cargo builds one profile into, which holds its locks."""
    depth = top.rstrip(os.sep).count(os.sep)
    for root, dirs, files in os.walk(top):
        if ".cargo-build-lock" in files and "build" in dirs:
            yield root
            dirs[:] = []
        elif root.count(os.sep) - depth >= 3:
            dirs[:] = []


def lock(profile):
    """Takes cargo's locks on `profile`, or gives None while cargo holds one."""
    held = []
    for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
        path = os.path.join(profile, name)
        if not os.path.exists(path):
            continue
        fd = os.open(path, os.O_RDONLY)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            os.close(fd)
            for other in held:
                os.close(other)
            return None
        held.append(fd)
    return held


class Unit:
    def __init__(self, path, package):
        self.path = path
        self.package = package
        self.key = None
        self.hashes = set()  # what dependents record as this unit's fingerprint
        self.deps = set()
        self.built = 0.0
        self.names = set()  # the crate names its incremental caches carry


PREFIXES = ("test-integration-test-", "test-lib-", "test-bin-", "test-bench-",
            "test-example-", "bench-", "example-", "lib-", "bin-",
            "run-build-script-", "build-script-")


def read(unit):
    fingerprint = os.path.join(unit.path, "fingerprint")
    try:
        names = sorted(os.listdir(fingerprint))
    except OSError:
        return False
    key, clippy = [], b""
    for name in names:
        path = os.path.join(fingerprint, name)
        try:
            unit.built = max(unit.built, os.stat(path).st_mtime)
            if name.endswith(".json"):
                with open(path) as f:
                    j = json.load(f)
                # The rustc version and the dependencies' hashes are left
                # out: a new toolchain or a manifest change moves them, and
                # what they leave behind is the garbage. The path stays in,
                # since it holds a registry crate's version, and two
                # versions of one crate can both be in use.
                key.append((name, j.get("features"), j.get("profile"), j.get("path"),
                            j.get("compile_kind"), str(j.get("rustflags"))))
                unit.deps |= {d[-1].to_bytes(8, "little").hex() for d in j.get("deps", [])}
                stem = name[:-5]
                for prefix in PREFIXES:
                    if stem.startswith(prefix):
                        unit.names.add(stem[len(prefix):].replace("-", "_"))
                        break
            elif name.startswith("dep-"):
                # Clippy and `cargo check` build the same unit with the same
                # profile; clippy's dep-info names its arguments.
                with open(path, "rb") as f:
                    data = f.read()
                at = data.find(b"CLIPPY_ARGS")
                if at >= 0:
                    clippy = data[at:at + 200].split(b"CLIPPY_CONF_DIR")[0]
            elif not name.startswith(("output-", "invoked")):
                with open(path) as f:
                    unit.hashes.add(f.read().strip())
        except (OSError, ValueError):
            continue
    if not key:
        return False
    unit.key = (unit.package, clippy, tuple(key))
    return True


def plan(profile):
    build = os.path.realpath(os.path.join(profile, "build"))
    units = []
    for package in os.listdir(build):
        package_dir = os.path.join(build, package)
        if not os.path.isdir(package_dir):
            continue
        for hash_ in os.listdir(package_dir):
            unit = Unit(os.path.join(package_dir, hash_), package)
            # Cargo leaves an empty folder behind for some units; it costs
            # nothing and is left alone.
            if read(unit):
                units.append(unit)

    by_hash = {h: u for u in units for h in u.hashes}
    used = {u.path for u in units if u.path in reported}
    # Cargo names a binary by its copy in the profile folder, a hard link
    # to one unit's output, and a fresh build leaves the link where it
    # was, on a copy the tree may no longer use. Where cargo reported no
    # copy of a unit, the one in use is the copy whose dependencies all
    # are.
    for unit in units:
        if unit.path in used or not unit.deps:
            continue
        if not any((unit.package, f"{kind}{name}") in uplifted
                   for kind in set(UPLIFTED.values()) for name in unit.names):
            continue
        deps = [by_hash.get(d) for d in unit.deps]
        if all(d is not None and d.path in used for d in deps):
            used.add(unit.path)

    # Where the gate's builds use a copy, every other copy of that unit
    # goes; where they use none, the newest copy stays.
    in_use = {u.key for u in units if u.path in used}
    newest = {}
    for unit in units:
        if unit.key not in newest or unit.built > newest[unit.key].built:
            newest[unit.key] = unit
    dropped = {id(u) for u in units
               if u.path not in used and (u.key in in_use or newest[u.key] is not u)}
    # A unit built against a copy that goes is stale too, though nothing
    # newer shares its key: a test binary whose file was renamed, or a
    # variant no command builds any more.
    changed = True
    while changed:
        changed = False
        for unit in units:
            if id(unit) in dropped or unit.path in used:
                continue
            if any(id(by_hash[d]) in dropped for d in unit.deps if d in by_hash):
                dropped.add(id(unit))
                changed = True
    drop = [u.path for u in units if id(u) in dropped]

    # rustc names an incremental cache after the crate and a hash of its
    # own, which no file here ties to a unit. A crate has several live
    # units, each with a cache of its own: built and checked, with and
    # without a feature, as a library and as its own unit tests. Keep as
    # many of the newest caches as the crate has live units, two at
    # least, and none for a crate with no units left, such as a test file
    # merged into another.
    live = collections.Counter()
    for unit in units:
        if id(unit) not in dropped:
            for name in unit.names:
                live[name] += 1
    caches = collections.defaultdict(list)
    incremental = os.path.join(profile, "incremental")
    if os.path.isdir(incremental):
        for name in os.listdir(incremental):
            path = os.path.join(incremental, name)
            if os.path.isdir(path) and "-" in name:
                caches[name.rsplit("-", 1)[0]].append(path)
    stale = []
    for crate, paths in caches.items():
        paths.sort(key=os.path.getmtime, reverse=True)
        stale += paths[max(2, live[crate]) if live[crate] else 0:]
    return units, drop, sum(map(len, caches.values())), stale


MACHO = (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe", b"\xca\xfe\xba\xbe")
NM = "/usr/bin/nm"


def debug_map(binary):
    """The object files `binary` reads its debug information from, or None
    when nm cannot tell. A library's objects come from inside its .rlib,
    as `lib.rlib(member.o)`, and are left out: only loose ones can go."""
    try:
        run = subprocess.run([NM, "-pa", binary], capture_output=True, text=True, errors="replace")
    except OSError:
        return None
    if run.returncode != 0:
        return None
    return {os.path.realpath(line.split(" OSO ", 1)[1])
            for line in run.stdout.splitlines()
            if " OSO " in line and not line.endswith(")")}


def old_objects(profile, dropped):
    """The objects rustc wrote into a unit's out/ that no binary lists.
    Only rustc's own .rcgu.o files count; a build script's objects in
    its out/ stay, whatever links them. If nm cannot read one binary,
    every object stays."""
    if sys.platform != "darwin" or not os.path.exists(NM):
        return 0, []
    build = os.path.realpath(os.path.join(profile, "build"))
    outs = {}
    for package in os.listdir(build):
        package_dir = os.path.join(build, package)
        if not os.path.isdir(package_dir):
            continue
        for hash_ in os.listdir(package_dir):
            unit = os.path.join(package_dir, hash_)
            out = os.path.join(unit, "out")
            if unit in dropped or not os.path.isdir(out):
                continue
            names = os.listdir(out)
            objects = [n for n in names if n.endswith(".rcgu.o")]
            binaries = []
            for name in names:
                if name.endswith((".o", ".rlib", ".rmeta", ".d", ".a")):
                    continue
                try:
                    with open(os.path.join(out, name), "rb") as f:
                        if f.read(4) in MACHO:
                            binaries.append(os.path.join(out, name))
                except OSError:
                    continue
            outs[out] = (objects, binaries)
    binaries = [b for _, found in outs.values() for b in found]
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        maps = dict(zip(binaries, pool.map(debug_map, binaries)))
    listed = set().union(*(m for m in maps.values() if m))
    if any(m is None for m in maps.values()):
        # A binary nm could not read may list objects anywhere.
        return len(binaries), []
    old = []
    for out, (objects, found) in outs.items():
        old += [p for p in (os.path.join(out, n) for n in objects)
                if os.path.realpath(p) not in listed]
    return len(binaries), old


def remove(path):
    if os.path.isdir(path):
        shutil.rmtree(path, ignore_errors=True)
    else:
        try:
            os.remove(path)
        except OSError:
            pass


freed = 0
for profile in sorted(profile_dirs(target)):
    held = lock(profile)
    if held is None:
        print(f"{profile}: cargo is building there; left alone")
        continue
    try:
        units = []
        if not objects_only:
            units, drop, cache_count, stale = plan(profile)
        # The gate builds only into target/debug. Elsewhere, such as the
        # folders scripts/build-native-mac.sh and scripts/clippy-linux.sh
        # build into, cargo reported nothing in use and every copy would
        # look old.
        if not any(u.path in reported for u in units):
            units, drop, stale = [], [], []
        linked, objects = old_objects(profile, set(drop))
        size_here = size(drop + stale + objects)
        freed += size_here
        if not units:
            print(f"{profile}: {len(objects)} objects no binary of {linked} lists, {amount(size_here)}")
        else:
            print(f"{profile}: {len(drop)} of {len(units)} units, {len(stale)} of "
                  f"{cache_count} incremental caches and {len(objects)} objects "
                  f"are old, {amount(size_here)}")
        if not dry_run:
            for path in drop + stale + objects:
                remove(path)
    finally:
        for fd in held:
            os.close(fd)

print(f"{'would free' if dry_run else 'freed'} {amount(freed)}")
EOF
