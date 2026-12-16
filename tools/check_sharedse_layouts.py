"""The IDA types of src/gen/layouts.rs against MWSE's own layouts (SharedSE NI*.h, MWSE TES3*.h).

MWSE states its layouts in two ways that a script can read: `static_assert(sizeof(X) == N)`
and an offset on a field (a `// 0xNN` comment, or a name `unknown_0xNN`). For each struct
that gen.py puts into the layouts, the size and each such field offset are compared with the
IDA export (tools/out/structs.json): a size that differs, or a field offset where no IDA
member starts. A difference means that one of the two types is wrong; IDA's disassembly
decides.

The headers are those of the MWSE commit that the test installs run (`mwse_tree.resolve`, W497), else of the sibling
checkout with a FALLBACK line.

Usage: python tools/check_sharedse_layouts.py [--all] [--mwse DIR | --mwse-commit SHA] [--export PATH]   (--all: every
struct MWSE asserts, not only those of the layouts; --export: the IDA export to read, named in the output with its md5
and time)
"""
import argparse
import hashlib
import json
import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "ports"))
from gen import LAYOUT_RE, OUT, flatten  # noqa: E402
import mwse_tree  # noqa: E402

CHECK = "sharedse layouts"
# Differences that were looked at in IDA and do not change an offset either side reads, with
# the reason. A struct here is still compared; its differences are listed as known.
KNOWN = {
    "NI::Texture::RendererData": "IDA ends the base at 0xC and puts +0xC (field_C) in NiDX8TextureData; MWSE puts it "
    "in the base (unknown_0xC). The derived types agree (renderer at 0x10, size 0x50). The engine stores the texture "
    "at +8 and the next renderer data at +4 (NiDX8TextureData::ctor_args, 0x6B6D0F); MWSE names +4 `texture` and "
    "never reads it (2026-10-24).",
}
# Structs that MWSE allocates larger than the engine does: MWSE patches the engine's allocation and keeps fields of its
# own past the engine's end. The engine's fields are compared with IDA as in any other struct. A field from IDA's end
# up to MWSE's size is MWSE's own and has no IDA member. A field at or past MWSE's size, or a size assert with another
# size, fails. Each entry names the MWSE file and the address of the patch. The patched size applies only to an MWSE
# tree whose file has that address: in a tree with no patch, the engine allocates its own size, so the struct is
# compared with IDA's size, and a field past the engine's end fails.
MWSE_SIZES = {
    "TES3::WeatherController": {
        "size": 0x5EC,
        "patch": ("MWSE/TES3WeatherController.cpp", "0x417EF6"),
        "why": "MWSE's custom weathers (PR #662, W815): arrayWeathers, 255 pointers at 0x1F0, the engine's end, so "
        "0x1F0 + 255 x 4 = 0x5EC. TES3WeatherController.cpp patches the allocation size in TES3Game::initGame at "
        "0x417EF6 (writeValueEnforced, 0x1F0 to sizeof(WeatherController)), before the one call of the ctor 0x439F60 "
        "(2026-12-16).",
    },
}

SIZE = re.compile(r"static_assert\s*\(\s*sizeof\s*\(\s*([\w:]+)\s*\)\s*==\s*(0x[0-9A-Fa-f]+|\d+)")
STRUCT = re.compile(r"^\s*struct\s+(\w+)\b[^;]*\{")
FIELD_COMMENT = re.compile(r"^\s*[^/]*?\b(\w+)\s*(?:\[[^\]]*\])?\s*;\s*//\s*(0x[0-9A-Fa-f]+)\b")
FIELD_NAME = re.compile(r"^\s*[^/(]*?\bunknown_(0x[0-9A-Fa-f]+)\b\s*(?:\[[^\]]*\])?\s*;")


def headers(tree):
    """(path with "/", namespace) of the NI*.h of SharedSE and the TES3*.h of MWSE in the MWSE source `tree`."""
    for folder, prefix, namespace in (("SharedSE", "NI", "NI"), ("MWSE", "TES3", "TES3")):
        for name in tree.names(folder):
            if name.startswith(prefix) and name.endswith(".h"):
                yield "%s/%s" % (folder, name), namespace


def parse(text, namespace):
    """Sizes and field offsets of the structs of one header text, by their MWSE name (NS::A::B)."""
    sizes, fields = {}, {}
    stack, depth = [], 0
    for number, line in enumerate(text.replace("\r\n", "\n").splitlines(True), 1):
        match = STRUCT.match(line)
        if match:
            stack.append((match.group(1), depth))
        current = "::".join([namespace] + [s[0] for s in stack]) if stack else None
        if current:
            code = line.split("//")[0]
            if "(" not in code:  # a field, not a method
                found = FIELD_COMMENT.match(line)
                if found:
                    fields.setdefault(current, []).append((int(found.group(2), 16), found.group(1), number))
                found = FIELD_NAME.match(line)
                if found:
                    fields.setdefault(current, []).append((int(found.group(1), 16), "unknown_" + found.group(1), number))
        for match in SIZE.finditer(line.split("//")[0]):  # a commented-out assert asserts nothing
            name = match.group(1)
            if not name.startswith(namespace + "::"):
                name = "::".join([namespace] + [s[0] for s in stack[:-0 or None]][:0] + [name]) if "::" not in name else namespace + "::" + name
            sizes[name] = (int(match.group(2), 0), number)
        depth += line.count("{") - line.count("}")
        while stack and depth <= stack[-1][1]:
            stack.pop()
    return sizes, fields


def ida_name(mwse_name, structs):
    namespace, *parts = mwse_name.split("::")
    head, rest = parts[0], parts[1:]
    # NI::X is NiX in the database (else X); TES3::X is X (else TES3X), never an Ni type.
    candidates = ("Ni" + head, head) if namespace == "NI" else (head, "TES3" + head)
    for candidate in candidates:
        full = "::".join([candidate] + rest)
        if full in structs:
            return full
    return None


def export_line(path):
    """The line that names the IDA export a run read: its path, its md5 and the time it was written."""
    with open(path, "rb") as file:
        digest = hashlib.md5(file.read()).hexdigest()
    written = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(os.path.getmtime(path)))
    return "sharedse layouts: the IDA export %s, md5 %s, written %s" % (path, digest, written)


def self_test():
    """The compare on a header of one struct. W527 (W524 F-G-8): headers in which nothing is compared fail. The null:
    before W527 such a run printed "0 structs compared" and passed."""
    structs = {"NiProperty": {"size": 0x10, "union": False, "members": [{"name": "flags", "offset": 8, "size": 4, "type": "int"}]}}
    header = "struct Property {\n    int flags; // 0x8\n};\nstatic_assert(sizeof(Property) == 0x10, \"size\");\n"
    assert compare([("SharedSE/NIProperty.h", "NI", header)], structs, False) == ([], 1, 1, 1)
    problems = compare([("SharedSE/NIProperty.h", "NI", header.replace("0x10,", "0x14,"))], structs, False)[0]
    assert len(problems) == 1 and "MWSE size 0x14, IDA NiProperty 0x10" in problems[0], problems
    # The plant: the headers are there, and no struct of them is found (a changed form, or no header read).
    unread = header.replace("// 0x8", "").replace("static_assert", "static_check")
    for texts in ([("SharedSE/NIProperty.h", "NI", unread)], []):
        problems, compared = compare(texts, structs, False)[:2]
        assert compared == 0 and len(problems) == 1 and "the check judged none" in problems[0], problems
    # MWSE_SIZES: with the patch, MWSE's own field from the engine's end to MWSE's patched size passes (the null: before
    # W815 it was "past the end"); a field at the patched size and a size assert of the engine's size fail. Without the
    # patch, the field past the engine's end fails. A commented-out size assert is not read.
    patch = b"se::memory::writeValueEnforced<DWORD>(0x417EF6 + 0x1, 0x1F0, sizeof(WeatherController));"
    patched = patched_sizes(lambda path: patch)
    assert patched == {"TES3::WeatherController": 0x5EC}, patched

    def missing(path):
        raise FileNotFoundError(path)
    assert patched_sizes(lambda path: b"no patch here") == {} and patched_sizes(missing) == {}
    assert patched_sizes(lambda path: b"// 0x417EF6 is the size push") == {}
    assert patched_sizes(lambda path: b"// " + patch) == {}, "a patch in a comment is no patch"
    engine = {"WeatherController": {"size": 0x1F0, "union": False, "members": [{"name": "isSunOccluded", "offset": 0x1EC, "size": 1, "type": "bool"}]}}
    weathers = "struct WeatherController {\n    bool isSunOccluded; // 0x1EC\n    Weather* arrayWeathers[255]; // 0x1F0\n};\n"
    header = "MWSE/TES3WeatherController.h"
    assert compare([(header, "TES3", weathers)], engine, True, patched) == ([], 1, 0, 2)
    problems = compare([(header, "TES3", weathers)], engine, True, {})[0]
    assert len(problems) == 1 and "arrayWeathers at 0x1f0: past the end of WeatherController (0x1f0)" in problems[0], problems
    past = weathers.replace("};", "    int next; // 0x5EC\n};")
    problems = compare([(header, "TES3", past)], engine, True, patched)[0]
    assert len(problems) == 1 and "next at 0x5ec: past the end of MWSE's patched size of WeatherController (0x5ec)" in problems[0], problems
    engine_size = weathers + "static_assert(sizeof(WeatherController) == 0x1F0, \"size\");\n"
    problems = compare([(header, "TES3", engine_size)], engine, True, patched)[0]
    assert len(problems) == 1 and "MWSE size 0x1f0, MWSE's patched size of WeatherController 0x5ec" in problems[0], problems
    commented = weathers + "//static_assert(sizeof(WeatherController) == 0x1F0, \"size\");\n"
    assert compare([(header, "TES3", commented)], engine, True, patched) == ([], 1, 0, 2)
    print("sharedse layouts self-test: ok")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return 0
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--all", action="store_true", help="every struct MWSE asserts, not only those of the layouts")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--mwse", help="an MWSE tree on disk to read in place of the installs' commit")
    source.add_argument("--mwse-commit", help="an MWSE commit to read in place of the installs' commit")
    parser.add_argument("--export", default=os.path.join(OUT, "structs.json"),
                        help="the IDA export to read (default: this tree's tools/out/structs.json; checks.py names the main "
                        "checkout's, as the export is a fact of the IDA database and not of a tree)")
    args = parser.parse_args()
    tree, fallback = mwse_tree.resolve(CHECK, folder=args.mwse, commit=args.mwse_commit)
    if fallback:
        print(fallback)
    print(export_line(args.export))
    structs = json.load(open(args.export))
    texts = [(rel, namespace, tree.read(rel).decode("utf-8", "replace")) for rel, namespace in headers(tree)]
    patched = patched_sizes(tree.read)
    for name in sorted(patched):
        print("sharedse layouts: %s has MWSE's patched size 0x%x (MWSE_SIZES)" % (name, patched[name]))
    problems, compared, sizes_compared, fields_compared = compare(texts, structs, args.all, patched)
    known = [p for p in problems if any((" %s:" % name) in p or (" %s::" % name) in p for name in KNOWN)]
    new = [p for p in problems if p not in known]
    for problem in new:
        print("sharedse layouts: " + problem)
    print("sharedse layouts: %d structs compared (%d sizes, %d field offsets), %d differences, %d known (KNOWN); MWSE: %s" % (
        compared, sizes_compared, fields_compared, len(new), len(known), tree.label))
    return 1 if new else 0


def patched_sizes(read):
    """MWSE's patched size of each MWSE_SIZES struct whose patch file, read with `read` (a path in the MWSE tree to
    bytes), has the patch's address, by the struct's MWSE name."""
    sizes = {}
    for name, entry in MWSE_SIZES.items():
        path, address = entry["patch"]
        try:
            text = read(path).decode("utf-8", "replace")
        except FileNotFoundError:
            continue
        code = "\n".join(line.split("//")[0] for line in text.splitlines())
        if re.search(r"writeValueEnforced<\w+>\(\s*" + re.escape(address) + r"\b", code, re.IGNORECASE):
            sizes[name] = entry["size"]
    return sizes


def compare(texts, structs, everything, patched=None):
    """(problems, structs compared, sizes compared, field offsets compared) of the headers `texts` ((path, namespace,
    text) each) against the IDA export `structs`, with MWSE's patched sizes `patched` (patched_sizes) in place of IDA's
    size. No struct compared is a problem: a check that judged nothing does not pass (W527, W524 F-G-8)."""
    patched = patched or {}
    problems, compared, sizes_compared, fields_compared = [], 0, 0, 0
    for rel, namespace, text in texts:
        sizes, fields = parse(text, namespace)
        for name in sorted(set(sizes) | set(fields)):
            ida = ida_name(name, structs)
            if not ida or not (everything or LAYOUT_RE.search(ida)):
                continue
            compared += 1
            sizes_compared += name in sizes
            fields_compared += len(fields.get(name, []))
            engine_end = structs[ida]["size"]
            end = patched.get(name, engine_end)
            end_name = "MWSE's patched size of %s" % ida if name in patched else ida
            if name in sizes and sizes[name][0] != end:
                size_name = end_name if name in patched else "IDA %s" % ida
                problems.append("%s:%d %s: MWSE size 0x%x, %s 0x%x" % (rel, sizes[name][1], name, sizes[name][0], size_name, end))
            starts = {offset for _, offset, _, _ in flatten(structs, ida)}
            for offset, field, number in fields.get(name, []):
                if offset >= end:
                    problems.append("%s:%d %s::%s at 0x%x: past the end of %s (0x%x)" % (rel, number, name, field, offset, end_name, end))
                elif offset >= engine_end:
                    continue  # MWSE's own field, between the engine's end and MWSE's patched size
                elif offset not in starts and not field.startswith("unknown_"):
                    # A placeholder inside a wider IDA member is less detail, not a contradiction.
                    problems.append("%s:%d %s::%s at 0x%x: no IDA member of %s starts there" % (rel, number, name, field, offset, ida))
    if not compared:
        problems.append("no struct of the headers (%d files) was compared with the IDA export: the check judged none" % len(texts))
    return problems, compared, sizes_compared, fields_compared


if __name__ == "__main__":
    sys.exit(main())
