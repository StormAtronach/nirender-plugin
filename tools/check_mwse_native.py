"""Checks the plugin's copy of MWSE's native ABI against the header of MWSE.

    python tools/check_mwse_native.py [--header PATH | --mwse DIR | --mwse-commit SHA] [--mge DIR]
    python tools/check_mwse_native.py --self-test

1. Each `NATIVE_*` constant of `src/mwse_native.rs` has the same value in the header, as a
   `#define MWSE_NATIVE_*` number or a status of `MwseNativeStatus` (the header name is the Rust
   name with `MWSE_`). A constant that the header does not have fails.
2. MGE XE's copy of the header (`d3d8/cpp/mwse/MWSENativeApi.h` of the render-link worktree),
   line ends aside:
   - each `typedef struct <Name> {` ... `} <Name>;` block and each `typedef enum` block of the
     copy is in MWSE's header with the same name and the same text, as a whole. So a field that
     the copy lacks or that MWSE inserted fails: the later fields would have other offsets.
   - each line outside the blocks is in MWSE's header outside its blocks, in the same order. So
     a changed number, a changed signature and a line that MWSE does not have fail.

A number, a line or a whole block that only MWSE's header has passes: MWSE added it, and a tree
that does not use it yet must not fail (W780: a new request of MWSE blocked the commits of every
tree without it).

The header is `MWSE/MWSENativeApi.h` of the MWSE commit that the test installs run (`mwse_tree.resolve`, W497), else of
the sibling checkout with a FALLBACK line. The exit code is 0 when all checks pass.
"""
import argparse
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import REPO, sibling  # noqa: E402
import mwse_tree  # noqa: E402

CHECK = "mwse native"
HEADER = "MWSE/MWSENativeApi.h"
RUST = os.path.join(REPO, "src", "mwse_native.rs")
DEFAULT_MGE = sibling("MGE-XE-G7-render-link")
COPY_IN_MGE = os.path.join("d3d8", "cpp", "mwse", "MWSENativeApi.h")


BLOCK_START = re.compile(r"^typedef (?:struct|enum) (\w+) \{$")


def split_blocks(text):
    """The lines of the text `text` outside its typedef struct and enum blocks, and the blocks as {name: their text}."""
    lines = text.split("\n")
    outside, blocks = [], {}
    index = 0
    while index < len(lines):
        start = BLOCK_START.match(lines[index])
        if not start:
            outside.append(lines[index])
            index += 1
            continue
        name = start.group(1)
        end = index
        while end < len(lines) - 1 and lines[end] != "} %s;" % name:
            end += 1
        blocks[name] = "\n".join(lines[index : end + 1])
        index = end + 1
    return outside, blocks


def first_line_not_in(copy_lines, header_lines):
    """The first of the lines `copy_lines` that `header_lines` does not have after the lines before it, or None when
    each is in `header_lines` in the same order (MWSE's lines are the copy's with lines added)."""
    remaining = iter(header_lines)
    for line in copy_lines:
        # `any` takes lines of the header until the match, so the next line of the copy is looked for after it.
        if not any(line == header_line for header_line in remaining):
            return line
    return None


def copy_differences(copy, header):
    """A line for each difference of the copy's text `copy` from MWSE's header text `header` (both with LF)."""
    copy_outside, copy_blocks = split_blocks(copy)
    header_outside, header_blocks = split_blocks(header)
    differences = []
    for name, block in copy_blocks.items():
        if name not in header_blocks:
            differences.append("MWSE's header has no block %s" % name)
        elif header_blocks[name] != block:
            differences.append("its block %s is not the same as MWSE's" % name)
    missing = first_line_not_in(copy_outside, header_outside)
    if missing is not None:
        differences.append("MWSE's header does not have its line %r" % missing)
    return differences


def compare(header, rust, copies):
    """The count of the numbers of the header text `header`, and a line for each difference from the Rust text `rust`
    and from the files `copies` (each as {path: bytes, or None when there is none})."""
    # The text can have CRLF line ends: the patterns end at "$" of a line.
    text = header.replace("\r\n", "\n")
    rust_consts = {m.group(1): int(m.group(2), 0) for m in re.finditer(r"pub const (NATIVE_\w+): u32 = (\w+);", rust)}
    problems = []

    names = re.findall(r"^#define MWSE_(NATIVE_\w+) (0x[0-9A-Fa-f]+|\d+)u$", text, re.M)
    names += re.findall(r"^\s*MWSE_(NATIVE_\w+) = (\d+),$", text, re.M)
    if not names:
        # A pattern that finds nothing judges nothing (W527, W524 F-G-20 C23).
        problems.append("the header gives no MWSE_NATIVE_ number: the check judged none")
    header_consts = {name: int(value, 0) for name, value in names}
    for name, value in rust_consts.items():
        if name not in header_consts:
            problems.append("%s of mwse_native.rs has no MWSE_%s in the header" % (name, name))
        elif header_consts[name] != value:
            problems.append("MWSE_%s is %d in the header and %d in mwse_native.rs" % (name, header_consts[name], value))

    for path, data in copies.items():
        if data is None:
            problems.append("no copy at %s" % path)
            continue
        for difference in copy_differences(data.replace(b"\r\n", b"\n").decode("ascii"), text):
            problems.append("%s differs from the header of MWSE: %s" % (path, difference))
    return len(names), problems


def self_test():
    rust = "pub const NATIVE_A: u32 = 2;\npub const NATIVE_B: u32 = 7;\n"
    # The plant of W497: the old header (MWSE -9) against a copy of the new one (-23, the request 7 of W489).
    old = "#define MWSE_NATIVE_A 2u\r\n"
    new = "#define MWSE_NATIVE_A 2u\r\n#define MWSE_NATIVE_B 7u\r\n"
    copy = {"copy.h": new.encode("ascii")}
    # Equal: the header of the copy passes, line ends aside.
    assert compare(new, rust, copy) == (2, []), "the header of the copy passes, line ends aside"
    assert compare(new, rust, {"copy.h": new.replace("\r\n", "\n").encode("ascii")}) == (2, []), "LF against CRLF passes"
    # MGE has a number that MWSE lacks: the copy and the Rust constants of the new header against the old one fail.
    line_b = "copy.h differs from the header of MWSE: MWSE's header does not have its line '#define MWSE_NATIVE_B 7u'"
    assert compare(old, rust, copy) == (1, ["NATIVE_B of mwse_native.rs has no MWSE_NATIVE_B in the header", line_b]), "the old header fails"
    # MWSE adds a number (W780): the copy and the Rust constants of the old header against the new one pass. The null:
    # before W780 this gave "MWSE_NATIVE_B has no constant NATIVE_B in mwse_native.rs" and "copy.h differs".
    assert compare(new, "pub const NATIVE_A: u32 = 2;\n", {"copy.h": old.encode("ascii")}) == (2, []), "an added number passes"
    # A changed number fails, in the Rust constants and in the copy.
    assert compare(new, rust.replace("7;", "8;"), copy)[1] == ["MWSE_NATIVE_B is 7 in the header and 8 in mwse_native.rs"]
    changed = {"copy.h": new.replace("7u", "8u").encode("ascii")}
    assert compare(new, rust, changed)[1] == [line_b.replace("7u", "8u")], "a changed number of the copy fails"
    # The lines of the copy in another order fail: MWSE's header is the copy with lines added, in the same order.
    swapped = {"copy.h": "#define MWSE_NATIVE_B 7u\r\n#define MWSE_NATIVE_A 2u\r\n".encode("ascii")}
    assert compare(new, rust, swapped)[1] == ["copy.h differs from the header of MWSE: MWSE's header does not have its line '#define MWSE_NATIVE_A 2u'"]
    assert compare(new, rust, {"none.h": None})[1] == ["no copy at none.h"]
    # The blocks (verdict 1085 C1): a struct is compared as a whole, since a field more or less moves the later fields.
    struct = "typedef struct S {\r\n\tuint32_t a;\r\n\tuint32_t b;\r\n\tuint32_t c;\r\n} S;\r\n"
    with_struct = new + struct
    block_s = "copy.h differs from the header of MWSE: its block S is not the same as MWSE's"
    assert compare(with_struct, rust, {"copy.h": with_struct.encode("ascii")}) == (2, []), "the same struct passes"
    lacks_middle = with_struct.replace("\tuint32_t b;\r\n", "")
    assert compare(with_struct, rust, {"copy.h": lacks_middle.encode("ascii")})[1] == [block_s], "a copy without a middle field fails"
    inserted = with_struct.replace("\tuint32_t b;\r\n", "\tuint32_t x;\r\n\tuint32_t b;\r\n")
    assert compare(inserted, rust, {"copy.h": with_struct.encode("ascii")})[1] == [block_s], "a field that MWSE inserted fails"
    assert compare(with_struct, rust, copy) == (2, []), "a whole block that only MWSE has passes"
    assert compare(new, rust, {"copy.h": with_struct.encode("ascii")})[1] == ["copy.h differs from the header of MWSE: MWSE's header has no block S"]
    # W527 (W524 F-G-20 C23): a header with no number fails. The null: before W527 it gave (0, []), "mwse native ok: 0
    # numbers", a pass.
    reworded = new.replace("#define MWSE_", "#define MWSE_X_")
    assert compare(reworded, "", {"copy.h": reworded.encode("ascii")}) == (0, ["the header gives no MWSE_NATIVE_ number: the check judged none"])
    print("mwse native self-test: ok")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--header", help="a header file to read in place of MWSE's")
    source.add_argument("--mwse", help="an MWSE tree on disk to read in place of the installs' commit")
    source.add_argument("--mwse-commit", help="an MWSE commit to read in place of the installs' commit")
    parser.add_argument("--mge", default=DEFAULT_MGE, help="the MGE XE tree whose copy of the header is checked (the render-link sibling without this)")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()

    if args.header:
        label = "the file %s" % args.header
        header = open(args.header, "rb").read()
    else:
        tree, fallback = mwse_tree.resolve(CHECK, folder=args.mwse, commit=args.mwse_commit)
        if fallback:
            print(fallback)
        label = tree.label
        header = tree.read(HEADER)
    copy = os.path.join(args.mge, COPY_IN_MGE)
    copies = {copy: open(copy, "rb").read() if os.path.exists(copy) else None}
    count, problems = compare(header.decode("ascii"), open(RUST, encoding="utf-8").read(), copies)

    for problem in problems:
        print("FAIL: " + problem)
    if not problems:
        print("mwse native ok: %d numbers; MWSE: %s" % (count, label))
    else:
        print("mwse native: MWSE: %s" % label)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
