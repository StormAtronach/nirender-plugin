"""Checks the render link contract.

    python tools/check_contract.py            # the header against the plugin
    python tools/check_contract.py --mge DIR  # also against MGE XE's d3d8.dll in DIR
    python tools/check_contract.py --self-test

1. Each `#define` number of the header has the same value in `src/link.rs`, or in the top-level
   constants of `src/stream_records.rs` (the numbers that the stream's records carry: their one
   home, which the helper's crate shares), which link.rs re-exports (`pub use
   crate::stream_records::*`).
2. Each struct size of the header has the same value in `src/link.rs`.
3. Each function of MGE XE's d3d8.dll that the header declares (all but the host's own
   MGE_RenderLinkConnect) is looked up by its name in the plugin's `src` (GetProcAddress with
   b"NAME\0" or c"NAME"): the plugin uses each call of the contract.
4. With --mge: each of those functions is an export of `d3d8/cpp/exports.def` there, and
   each `extern "C"` declaration or definition of it in `d3d8/cpp` has the header's return
   type and parameter types (the names may differ). No `NAME(...)` of it there, in any form
   (without `__cdecl`, in an `extern "C" { }` block, with `__declspec(dllexport)`), has an
   exception specification (`noexcept`, `throw(...)`) after its closing parenthesis, which the
   C header cannot have. A file of d3d8.dll that sees both
   declarations stops at a difference (C2382 on 2026-10-27, after the merge of step 3); d3d8's
   build reads the header from the main nirender-plugin checkout, so a build of a branch can
   miss it, and this check needs no compile.
5. With --mge: each export of the plugin that d3d8.dll looks up by its name there
   (`GetProcAddress` with a name that starts with `nirender_`, in `d3d8/cpp`) is a
   `#[no_mangle] extern "C" fn` of that name in the plugin's `src`. The cast of the lookup (a
   `__cdecl` function pointer type, or its typedef in the same file) and the Rust function have
   the same number of parameters, and each parameter and the return value are of the same class
   (`C_CLASSES`, `RUST_CLASSES`: a 32-bit integer of a sign, a pointer, or nothing). A lookup
   whose cast this check cannot read, a type with no class, or no lookup at all fails.

The exit code is 0 when all checks pass.
"""
import argparse
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import REPO  # noqa: E402

HEADER = os.path.join(REPO, "contract", "mge_render_link.h")
RUST = os.path.join(REPO, "src", "link.rs")
RECORDS = os.path.join(REPO, "src", "stream_records.rs")
# The line of link.rs that makes the constants of RECORDS constants of the link.
RECORDS_USE = "pub use crate::stream_records::*;"


def link_text():
    """The text of link.rs and of stream_records.rs, whose top-level constants link.rs re-exports."""
    return open(RUST, encoding="utf-8").read() + "\n" + open(RECORDS, encoding="utf-8").read()

# Header prefixes, longest first. The Rust name is the header name without its prefix.
PREFIXES = ("MGE_RENDER_LINK_", "MGE_LINK_")


def rust_name(name):
    for prefix in PREFIXES:
        if name.startswith(prefix):
            return name[len(prefix):]
    return name


def camel(name):
    """`MgeLinkSceneV1` and `MgeRenderLinkHostV1` to `SceneV1` and `HostV1`."""
    return re.sub(r"^Mge(Render)?Link", "", name)


MGE = os.path.join(os.path.dirname(REPO), "MGE-XE-G7-render-link")
# The one export of the host, which the plugin does not look up: it is the host.
HOST_EXPORTS = {"MGE_RenderLinkConnect"}


def declared_functions(text):
    """The functions of MGE XE's d3d8.dll that the header declares."""
    names = re.findall(r"^[^/#\n]*?\b__cdecl\s+(MGE_\w+)\s*\(", text, re.M)
    return sorted(set(names) - HOST_EXPORTS)


SIGNATURE = r"(?:^|\n)[ \t]*%s([\w \t\*]+?)\s*__cdecl\s+(%s)\s*\(([^)]*)\)\s*(noexcept|throw\s*\(\s*\))?"


def normal_type(text):
    """A type as one spelling: single spaces, none around `*`."""
    text = re.sub(r"\s+", " ", text.strip())
    return re.sub(r"\s*\*\s*", "*", text)


def parameter_types(parameters):
    """The types of a parameter list, without the names."""
    types = []
    for parameter in [p.strip() for p in parameters.split(",") if p.strip()]:
        if parameter != "void":
            # The last word is the name, unless the parameter is only a type ending in `*`.
            parameter = re.sub(r"(?<=[\w\*\]\s])\s*\b[A-Za-z_]\w*\s*(\[[^\]]*\])?$", lambda m: "*" if m.group(1) else "", parameter) or parameter
        types.append(normal_type(parameter))
    return types


def signatures(text, names, extern_c):
    """{name: [(return type, parameter types, exception specification)]} of the functions of
    `names` that `text` declares or defines (with `extern "C"` first when `extern_c`)."""
    found = {}
    prefix = r'extern\s+"C"\s+' if extern_c else ""
    for match in re.finditer(SIGNATURE % (prefix, "|".join(re.escape(n) for n in names)), text):
        returned, name, parameters, exception = match.groups()
        found.setdefault(name, []).append((normal_type(returned), parameter_types(parameters), exception))
    return found


def without_comments(text):
    """`text` with each comment as spaces, its line ends kept: the positions and the line
    numbers stay those of the file."""
    def blank(match):
        return re.sub(r"[^\n]", " ", match.group(0))
    return re.sub(r"//[^\n]*|/\*.*?\*/", blank, text, flags=re.S)


def exception_specifications(text, names):
    """[(line, name, specification)] for each `NAME(...)` of `names` in `text` that an exception
    specification follows, whatever comes before the name."""
    code = without_comments(text)
    found = []
    for match in re.finditer(r"\b(%s)\s*\(" % "|".join(re.escape(n) for n in names), code):
        depth, at = 0, match.end() - 1
        while at < len(code):
            if code[at] == "(":
                depth += 1
            elif code[at] == ")":
                depth -= 1
                if depth == 0:
                    break
            at += 1
        after = re.match(r"\s*(noexcept\b(?:\s*\([^)]*\))?|throw\s*\([^)]*\))", code[at + 1:])
        if after:
            found.append((code.count("\n", 0, match.start()) + 1, match.group(1), re.sub(r"\s+", "", after.group(1))))
    return found


def declaration_problems(header, cpp_files, names):
    """The differences between the header's declaration of each function and d3d8's."""
    problems = []
    contract = signatures(header, names, False)
    for path, text in cpp_files:
        for line, name, specification in exception_specifications(text, names):
            problems.append("%s:%d: %s is declared %s, and the contract (a C header) is not: a file that sees both stops (C2382)" % (path, line, name, specification))
        for name, found in signatures(text, names, True).items():
            want = contract.get(name)
            if not want:
                continue
            returned, parameters, _ = want[0]
            for got_returned, got_parameters, _ in found:
                if (got_returned, got_parameters) != (returned, parameters):
                    problems.append("%s: %s is %s(%s), and the contract has %s(%s)" % (path, name, got_returned, ", ".join(got_parameters), returned, ", ".join(parameters)))
    return problems


def cpp_files(mge):
    found = []
    for root, _, files in os.walk(os.path.join(mge, "d3d8", "cpp")):
        for name in files:
            if name.endswith((".h", ".hpp", ".cpp")):
                path = os.path.join(root, name)
                found.append((os.path.relpath(path, mge).replace("\\", "/"), open(path, encoding="utf-8", errors="replace").read()))
    return found


def looked_up(name, sources):
    """True when a Rust text of `sources` looks the function up by its name."""
    return any('b"%s\\0"' % name in text or 'c"%s"' % name in text for text in sources)


def exported_names(definition):
    """The names that a .def file exports: `NAME` or `NAME=INTERNAL` lines after EXPORTS."""
    names, inside = set(), False
    for line in definition.splitlines():
        line = line.split(";")[0].strip()
        if line.upper() == "EXPORTS":
            inside = True
        elif inside and line:
            names.add(line.split("=")[0].split()[0])
    return names


# The exports of the plugin that d3d8.dll looks up by name start with this.
PLUGIN_EXPORT_PREFIX = "nirender_"
# The class of each C type of a lookup and of each Rust type of an export, as the call passes
# it on x86: a type of the same class on both sides passes the same way. A type ending in `*`
# (C), a raw pointer (Rust), and usize are a pointer.
C_CLASSES = {"UINT": "u32", "uint32_t": "u32", "DWORD": "u32", "unsigned int": "u32", "int": "i32", "INT": "i32", "int32_t": "i32", "void": "void"}
RUST_CLASSES = {"u32": "u32", "i32": "i32", "usize": "pointer", "isize": "pointer", "()": "void"}
# The cast in front of a lookup: a typedef's name, or a function pointer type of its own.
CAST_NAME = r"\(\s*(\w+)\s*\)\s*$"
CAST_TYPE = r"\(\s*([\w \t\*]+?)\s*\(\s*__cdecl\s*\*\s*\)\s*\(([^()]*)\)\s*\)\s*$"
TYPEDEF = r"typedef\s+([\w \t\*]+?)\s*\(\s*__cdecl\s*\*\s*(\w+)\s*\)\s*\(([^()]*)\)\s*;"
LOOKUP = r'GetProcAddress\s*\(\s*\w+\s*,\s*"(%s\w+)"\s*\)' % PLUGIN_EXPORT_PREFIX
EXPORT = r'#\[(?:unsafe\()?no_mangle\)?\]\s*pub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+(\w+)\s*\(([^)]*)\)\s*(?:->\s*([^{]+?))?\s*\{'


def c_class(text):
    text = normal_type(text)
    return "pointer" if text.endswith("*") else C_CLASSES.get(text)


def rust_class(text):
    text = re.sub(r"\s+", " ", text.strip())
    return "pointer" if text.startswith(("*const ", "*mut ")) else RUST_CLASSES.get(text)


def plugin_exports(sources):
    """{name: (return type, parameter types)} of each `#[no_mangle] extern "C" fn` of the Rust
    texts `sources`; the return type of a function without one is `()`."""
    exports = {}
    for text in sources:
        for name, parameters, returned in re.findall(EXPORT, text):
            types = [p.split(":", 1)[1].strip() for p in parameters.split(",") if p.strip()]
            exports[name] = (returned.strip() or "()", types)
    return exports


def export_problems(cpp, sources):
    """The number of the plugin's exports that d3d8's C++ files `cpp` look up by name, and the
    problems: a lookup whose cast cannot be read, a name that the plugin's Rust texts `sources`
    do not export, and a type of another class than the export's."""
    exports = plugin_exports(sources)
    count, problems = 0, []
    for path, text in cpp:
        code = without_comments(text)
        typedefs = {name: (returned, parameters) for returned, name, parameters in re.findall(TYPEDEF, code)}
        for match in re.finditer(LOOKUP, code):
            count += 1
            name, line = match.group(1), code.count("\n", 0, match.start()) + 1
            where = "%s:%d" % (path, line)
            before = code[max(0, match.start() - 300):match.start()]
            typed, named = re.search(CAST_TYPE, before), re.search(CAST_NAME, before)
            cast = typed.groups() if typed else typedefs.get(named.group(1)) if named else None
            if not cast:
                problems.append("%s: the lookup of %s has no cast to a __cdecl function pointer type that this check reads" % (where, name))
                continue
            if name not in exports:
                problems.append("%s: d3d8 looks up %s, and no file of src exports it (#[no_mangle] extern \"C\" fn)" % (where, name))
                continue
            c_types = [cast[0]] + [t for t in parameter_types(cast[1]) if t != "void"]
            rust_types = [exports[name][0]] + exports[name][1]
            unknown = [t for t in c_types if c_class(t) is None] + [t for t in rust_types if rust_class(t) is None]
            if unknown:
                problems.append("%s: %s has a type with no class in this check: %s" % (where, name, ", ".join(unknown)))
            elif [c_class(t) for t in c_types] != [rust_class(t) for t in rust_types]:
                problems.append("%s: %s is %s(%s) in d3d8 and fn(%s) -> %s in the plugin" % (where, name, normal_type(cast[0]), ", ".join(c_types[1:]), ", ".join(rust_types[1:]), rust_types[0]))
    if count == 0:
        problems.append("d3d8/cpp looks up no export of the plugin (GetProcAddress with a name that starts with %s): this check finds nothing" % PLUGIN_EXPORT_PREFIX)
    return count, problems


def rust_sources():
    texts = []
    for root, _, files in os.walk(os.path.join(REPO, "src")):
        texts += [open(os.path.join(root, name), encoding="utf-8").read() for name in files if name.endswith(".rs")]
    return texts


def self_test():
    header = "// void __cdecl MGE_Old(void);\n#define X 1u\nvoid __cdecl MGE_StreamSceneBegin(const MgeLinkSceneV1* scene);\n" \
             "const MgeRenderLinkHostV1* __cdecl MGE_RenderLinkConnect(uint32_t clientVersion);\nvoid __cdecl MGE_LogLine(const char* text);\n" \
             "    void (__cdecl* sceneEnd)(void);\n"
    assert declared_functions(header) == ["MGE_LogLine", "MGE_StreamSceneBegin"], declared_functions(header)
    rust = ['let f = GetProcAddress(module, b"MGE_LogLine\\0".as_ptr());', 'GetProcAddress(m, c"MGE_StreamSceneBegin".as_ptr())']
    assert looked_up("MGE_LogLine", rust) and looked_up("MGE_StreamSceneBegin", rust)
    assert not looked_up("MGE_Log", rust)
    definition = "LIBRARY d3d8\nEXPORTS\nDirect3DCreate8=FakeDirect3DCreate\nMGE_LogLine\n; a note\nNirenderD3D8=MgeRendererWgpuActive\n"
    assert exported_names(definition) == {"Direct3DCreate8", "MGE_LogLine", "NirenderD3D8"}, exported_names(definition)
    # The declarations of d3d8.dll against the contract's.
    contract = "void __cdecl MGE_LogLine(const char* text);\nvoid __cdecl MGE_StreamSceneBegin(const MgeLinkSceneV1* scene);\n"
    names = ["MGE_LogLine", "MGE_StreamSceneBegin"]
    good = [("log.h", 'extern "C" void __cdecl MGE_LogLine(const char* line);\n'),
            ("main.cpp", 'extern "C" void __cdecl MGE_StreamSceneBegin(const MgeLinkSceneV1 *packet) {\n')]
    assert declaration_problems(contract, good, names) == [], declaration_problems(contract, good, names)
    noexcept = [("log.h", 'extern "C" void __cdecl MGE_LogLine(const char* text) noexcept;\n')]
    assert len(declaration_problems(contract, noexcept, names)) == 1 and "C2382" in declaration_problems(contract, noexcept, names)[0]
    # The three forms that the signature pattern does not see: an exception specification in
    # each is still found, with its line.
    for form in ('extern "C" void MGE_LogLine(const char* text) noexcept;\n',
                 'extern "C" {\nvoid __cdecl MGE_LogLine(const char* text) throw();\n}\n',
                 'extern "C" __declspec(dllexport) void __cdecl MGE_LogLine(const char* text) noexcept(true) {\n'):
        problems = declaration_problems(contract, [("form.h", form)], names)
        assert len(problems) == 1 and "C2382" in problems[0], (form, problems)
    assert exception_specifications('extern "C" {\nvoid __cdecl MGE_LogLine(const char* text) throw();\n}\n', names) == [(2, "MGE_LogLine", "throw()")]
    # A call, a comment, and a nested parenthesis are no declaration with a specification.
    assert exception_specifications('MGE_LogLine(text); // MGE_LogLine(x) noexcept\n/* MGE_LogLine(y) noexcept */\nMGE_LogLine((a));\n', names) == []
    other = [("log.cpp", 'extern "C" int __cdecl MGE_LogLine(const wchar_t* text) {\n')]
    assert len(declaration_problems(contract, other, names)) == 1
    assert parameter_types("const char* text") == ["const char*"] and parameter_types("void") == ["void"]
    assert parameter_types("uint32_t clientVersion") == ["uint32_t"] and parameter_types("double origin[3]") == ["double*"]
    # The plugin's exports that d3d8.dll looks up: a typedef cast, a cast of its own, and a lookup
    # in a comment, which does not count.
    lookups = ("typedef void* (__cdecl * CreateProc) (UINT);\n"
               "CreateProc create = (CreateProc)GetProcAddress(plugin, \"nirender_direct3d_create8\");\n"
               "get = (UINT (__cdecl *)(UINT, void*, UINT*))GetProcAddress(plugin, \"nirender_view_options_get\");\n"
               "typedef const char* (__cdecl * BuildIdProc) ();\n"
               "BuildIdProc id = (BuildIdProc)GetProcAddress(plugin, \"nirender_build_id\");\n"
               "// (CreateProc)GetProcAddress(plugin, \"nirender_old\");\n")
    exports = ["#[no_mangle]\npub unsafe extern \"C\" fn nirender_direct3d_create8(_sdk_version: u32) -> usize {\n",
               "#[no_mangle]\npub unsafe extern \"C\" fn nirender_view_options_get(kind: u32, key: usize, parts: *mut u32) -> u32 {\n",
               "#[no_mangle]\npub extern \"C\" fn nirender_build_id() -> *const u8 {\n"]
    assert export_problems([("main.cpp", lookups)], exports) == (3, []), export_problems([("main.cpp", lookups)], exports)
    # The nulls: an export of another name, a parameter of another class, a cast that is not
    # read, and no lookup at all.
    renamed = [exports[0].replace("create8", "create9")] + exports[1:]
    count, problems = export_problems([("main.cpp", lookups)], renamed)
    assert count == 3 and len(problems) == 1 and "main.cpp:2: d3d8 looks up nirender_direct3d_create8" in problems[0], problems
    retyped = exports[:1] + [exports[1].replace("key: usize", "key: u32")] + exports[2:]
    problems = export_problems([("main.cpp", lookups)], retyped)[1]
    assert len(problems) == 1 and "nirender_view_options_get is UINT(UINT, void*, UINT*) in d3d8" in problems[0], problems
    unread = lookups.replace("(CreateProc)GetProcAddress", "reinterpret_cast<CreateProc>(GetProcAddress", 1)
    problems = export_problems([("main.cpp", unread)], exports)[1]
    assert len(problems) == 1 and "the lookup of nirender_direct3d_create8 has no cast" in problems[0], problems
    assert export_problems([("main.cpp", "")], exports)[0] == 0 and "finds nothing" in export_problems([("main.cpp", "")], exports)[1][0]
    # W527 (W524 F-G-20 C22): a header in which the patterns find nothing fails. The null: before W527 the check printed
    # "contract ok: 0 constants, 0 structs, 0 functions" and passed. The real header passes with a count of each.
    sources = rust_sources()
    real, rust = open(HEADER, "rb").read().decode("ascii"), link_text()
    problems, defines, sizes, functions = header_problems(real, rust, sources)
    assert problems == [] and defines and sizes and functions, problems
    problems = header_problems(real.replace("#define MGE_", "#define  MGE_").replace("static_assert", "static_check"), rust, sources)[0]
    assert len(problems) == 2 and "no constant" in problems[0] and "no struct size" in problems[1], problems
    assert len(header_problems("", rust, sources)[0]) == 3
    # The constants of stream_records.rs count only while link.rs re-exports them; a constant of a
    # module of it (indented, a tag or a flag of a record) is no constant of the link.
    problems = header_problems(real, rust.replace(RECORDS_USE, ""), sources)[0]
    assert problems and "does not re-export" in problems[0], problems
    nested = RECORDS_USE + "\npub mod tag {\n    pub const SHAPE: u32 = 20;\n}\n"
    assert header_problems("#define MGE_LINK_SHAPE 20u\n", nested, [])[0][0] == "MGE_LINK_SHAPE has no constant SHAPE in link.rs"
    print("check_contract self-test: ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--mge", nargs="?", const=MGE, help="also check the exports of MGE XE's d3d8.dll in this folder (default: the render-link worktree)")
    ap.add_argument("--self-test", action="store_true", help="the tests of the parsing")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    text = open(HEADER, "rb").read().decode("ascii")
    sources = rust_sources()
    problems, defines, header_sizes, functions = header_problems(text, link_text(), sources)
    if args.mge:
        definition = os.path.join(args.mge, "d3d8", "cpp", "exports.def")
        exported = exported_names(open(definition, encoding="utf-8").read())
        for name in functions:
            if name not in exported:
                problems.append("%s is declared in the header and not exported in %s" % (name, definition))
        cpp = cpp_files(args.mge)
        problems += declaration_problems(text, cpp, functions)
        lookups, lookup_problems = export_problems(cpp, sources)
        problems += lookup_problems

    for problem in problems:
        print("FAIL: " + problem)
    if not problems:
        mge = " (and exported by d3d8.dll); %d exports of the plugin that d3d8.dll looks up" % lookups if args.mge else ""
        print("contract ok: %d constants, %d structs, %d functions%s" % (len(defines), len(header_sizes), len(functions), mge))
    return 1 if problems else 0


def header_problems(text, rust, sources):
    """(problems, defines, header sizes, functions) of the header text `text` against link.rs with stream_records.rs
    (`rust`, `link_text`) and the plugin's sources. A kind of which the header gives none is a problem: a pattern that
    finds nothing judges nothing (W527, W524 F-G-20 C22). Only the top-level constants count: those of a module of
    stream_records.rs (a tag, a flag of a record) are indented."""
    problems = []
    if "pub mod tag {" in rust and RECORDS_USE not in rust:
        problems.append("link.rs does not re-export src/stream_records.rs (%s): its constants are no constants of the link" % RECORDS_USE)
    rust_consts = {m.group(1): int(m.group(2), 0) for m in re.finditer(r"^pub const (\w+): u32 = (0x[0-9A-Fa-f_]+|[0-9_]+);", rust, re.M)}
    defines = re.findall(r"^#define (MGE_\w+) (0x[0-9A-Fa-f]+|\d+)u$", text, re.M)
    for name, value in defines:
        short = rust_name(name)
        if short not in rust_consts:
            problems.append("%s has no constant %s in link.rs" % (name, short))
        elif rust_consts[short] != int(value, 0):
            problems.append("%s is %s in the header and %d in link.rs" % (name, value, rust_consts[short]))

    header_sizes = dict(re.findall(r"static_assert\(sizeof\((\w+)\) == (\d+)", text))
    header_sizes.pop("void", None)
    rust_sizes = dict(re.findall(r"assert!\(size_of::<(\w+)>\(\) == (\d+)\);", rust))
    for name, size in header_sizes.items():
        short = camel(name)
        if rust_sizes.get(short) != size:
            problems.append("%s is %s bytes in the header and %s in link.rs" % (name, size, rust_sizes.get(short)))

    functions = declared_functions(text)
    for name in functions:
        if not looked_up(name, sources):
            problems.append("%s is declared in the header, and no file of src looks it up by its name" % name)
    for kind, found in (("constant (#define MGE_... u)", defines), ("struct size (static_assert(sizeof(...)))", header_sizes),
                        ("declared function", functions)):
        if not found:
            problems.append("the header gives no %s: the check judged none" % kind)
    return problems, defines, header_sizes, functions


if __name__ == "__main__":
    sys.exit(main())
