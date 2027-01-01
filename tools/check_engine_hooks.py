"""The hooks of the engine belong to MWSE: this check fails on a new place that writes engine code from our side.

    python -I tools/check_engine_hooks.py              # the plugin (src)
    python -I tools/check_engine_hooks.py --mge DIR    # the 32-bit DLLs of an MGE XE tree (d3d8, dinput8)
    python -I tools/check_engine_hooks.py --self-test

A hook is an event, an override or a request of MWSE's native ABI (`MWSENativeApi.h`, `src/mwse_native.rs`,
`d3d8/cpp/mwse/mwsenative.h`). A new one goes into MWSE first. The engine functions that the plugin replaces with Rust
(the ports) are the exception, and `src/hook.rs` with the loop of `src/install.rs` puts them in.

The code pages and the virtual tables of the game are write-protected, so each patch calls one of the names of WRITERS.
The check counts those names in each source file, without the comments, and compares the counts with ALLOWED. An allowed
count that the code no longer has fails too, so that the list does not keep room for a new patch. The check does not see
a patch that reaches the page protection by another name.

The exit code is 1 on a finding, and when no source file is found."""
import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
# The calls that put a detour or bytes into the game, and the Windows functions below them.
WRITERS = re.compile(
    r"\b(hook::install_raw|hook::install|install_raw|win::patch|VirtualProtect(?:Ex)?|NtProtectVirtualMemory"
    r"|WriteProcessMemory|DetourAttach|MH_CreateHook)\s*\("
)
COMMENT = re.compile(r"//[^\n]*|/\*.*?\*/", re.DOTALL)
# {file: (count, reason)}
ALLOWED = {
    "src/hook.rs": (5, "the detour of a port: install, install_raw and its two tests, and the jump"),
    "src/install.rs": (1, "the loop that installs the ports"),
    "src/win.rs": (3, "`patch`, and the declaration of VirtualProtect"),
    "src/alloc.rs": (2, "the allocator of the test rig, only in a build with the feature `rig`"),
    "src/freed_fill.rs": (1, "a test instrument, only with NIRENDER_FILL_FREED=1"),
}
PLUGIN_FOLDERS = (("src", ("*.rs",)),)
MGE_FOLDERS = (("d3d8", ("*.cpp", "*.h", "*.rs")), ("dinput8", ("*.cpp", "*.h", "*.rs")))


def count(text):
    """The number of calls of WRITERS in the source text `text`."""
    return len(WRITERS.findall(COMMENT.sub(" ", text)))


def sources(root, folders):
    """{path in `root`: text} of the source files of `folders`."""
    found = {}
    for folder, patterns in folders:
        for pattern in patterns:
            for path in sorted((Path(root) / folder).rglob(pattern)):
                found[path.relative_to(root).as_posix()] = path.read_text(encoding="utf-8", errors="replace")
    return found


def problems(files, allowed):
    """A line for each file of `files` whose count is not its count in `allowed`."""
    if not files:
        return ["no source file was found: the check judged none"]
    found = []
    for name in sorted(set(files) | set(allowed)):
        have = count(files.get(name, ""))
        wanted, reason = allowed.get(name, (0, ""))
        if have > wanted:
            found.append("%s: %d calls that write engine code, %d allowed: a hook of the engine goes into MWSE" % (name, have, wanted))
        elif have < wanted:
            found.append("%s: %d calls that write engine code, and ALLOWED has %d (%s): lower the number there" % (name, have, wanted, reason))
    return found


def self_test():
    allowed = {"src/hook.rs": (1, "the ports")}
    port = {"src/hook.rs": "unsafe fn f() { win::patch(ea, &jump); }"}
    assert problems(port, allowed) == [], "the allowed place passes"
    for planted in (
        "hook::install_raw(0x6CC510, &HEAD, &[], detour, 0, Cleanup::Callee)",
        "crate::win::patch(0x6BFC4B, &bytes)",
        "VirtualProtect(address, 4, PAGE_EXECUTE_READWRITE, &old);",
        "::VirtualProtectEx (process, address, 4, flags, &old);",
    ):
        found = problems({**port, "src/new.rs": planted}, allowed)
        assert len(found) == 1 and found[0].startswith("src/new.rs: 1 calls"), (planted, found)
    assert problems({**port, "src/new.rs": "// win::patch(a, b)\n/* VirtualProtect(a)\n */ mwse_native::claim(1, f)"}, allowed) == []
    assert len(problems({"src/hook.rs": ""}, allowed)) == 1, "an allowed call that is gone fails"
    assert len(problems({"src/hook.rs": port["src/hook.rs"] * 2}, allowed)) == 1, "a second call in an allowed file fails"
    assert len(problems({}, allowed)) == 1, "no file fails"
    print("check_engine_hooks: self-test passed")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--mge", metavar="DIR", help="an MGE XE tree: its 32-bit DLLs in place of the plugin (the last --mge counts)")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if args.mge:
        tree, files, allowed = Path(args.mge), sources(args.mge, MGE_FOLDERS), {}
    else:
        tree, files, allowed = REPO, sources(REPO, PLUGIN_FOLDERS), ALLOWED
    found = problems(files, allowed)
    for problem in found:
        print("engine hooks: %s" % problem)
    if found:
        return 1
    print("engine hooks: %d files of %s, no hook of the engine outside MWSE and the ports" % (len(files), tree))
    return 0


if __name__ == "__main__":
    sys.exit(main())
