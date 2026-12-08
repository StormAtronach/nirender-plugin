"""Checks the player docs (README.md, docs/INSTALL.md, docs/TROUBLESHOOTING.md) and DEVELOPERS.md
against the code.

    python tools/check_readme.py
    python tools/check_readme.py --mge     # MGE XE's switches against its RENDERER.md
    python tools/check_readme.py --mge --mge-dir DIR    # the same for another MGE XE tree

0. Each of the four documents is there and is not empty.
1. Every switch (`NIRENDER_*`, `MGE_XE_*`) that the code names in quotes (the plugin, the host
   crate, the d3d8 crate, the tools and the Lua mod) is in one of the four documents: the
   quoted name is the read, whatever reads it (`env::var`, the helper's `is`, `os.getenv`, a
   tool's environment).
2. Every switch that one of the four documents names in back-quotes is still named by the code.
3. Every path that one of the four documents names in back-quotes and that looks like a file or
   a folder of the repo exists.
4. Every script `tools/*.py` has a row in tools/README.md (its name in back-quotes).
5. Every relative link of the three player docs goes to one of the three player docs, and its
   anchor, if it has one, is a heading of that file. The release archive ships the three files
   in one folder with the same relative paths, so such a link works on GitHub and in the
   archive; a relative link to any other file breaks in the archive. A link to another place is
   an absolute URL.

With `--mge`: checks 1 and 2 for MGE XE's code (`mgeHost64/src`, `d3d8/src` of the
MGE-XE-G7-render-link worktree next to this repo) against its RENDERER.md. A switch that the C++
of `d3d8/cpp` names counts as read for check 2 (a RENDERER.md row of a switch that d3d8.dll
reads is not "named but not read"); check 1 does not yet ask a row for each C++ read: the trees
of 2026-10-27 lack the rows of MGE_XE_STALL_LOG and NIRENDER_HOST_EXE. A switch that this repo's
host crate (`host/src`) reads counts as read for check 2 too: the helper includes the crate, so
RENDERER.md can name a switch of the crate (`MGE_XE_GPU_TIME`). Check 1 asks no row for it.

The exit code is 0 when all checks pass.
"""
import os
import re
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import REPO  # noqa: E402

README = os.path.join(REPO, "README.md")
INSTALL = os.path.join(REPO, "docs", "INSTALL.md")
TROUBLESHOOTING = os.path.join(REPO, "docs", "TROUBLESHOOTING.md")
DEVELOPERS = os.path.join(REPO, "DEVELOPERS.md")
# The player docs: release.py ships them in the archive's `nirender docs` folder.
PLAYER_DOCS = (README, INSTALL, TROUBLESHOOTING)
MGE = os.path.join(os.path.dirname(REPO), "MGE-XE-G7-render-link")
# A switch the code reads: its name in quotes.
READS = re.compile(r"[\"'](NIRENDER_[A-Z0-9_]+|MGE_XE_[A-Z0-9_]+)[\"']")
NAME = re.compile(r"\b(?:NIRENDER|MGE_XE)_[A-Z0-9_]+\b")
# A switch a document names: in back-quotes, alone or with its value.
NAMED = re.compile(r"`((?:NIRENDER|MGE_XE)_[A-Z0-9_]+)[=`]")
PATH = re.compile(r"`([A-Za-z0-9_./-]+/[A-Za-z0-9_./-]*|[A-Za-z0-9_-]+\.(?:md|py|rs|lua|toml|h|nircap))`")
# README names a file of a run, a build or a player's game folder, not of the repo.
NOT_IN_REPO = ("results/", "target/", "tools/out", "MWSE/", "Data Files", "nirender-<", "<", "mgeXE.toml", "mgeXE-last-start.toml")
# A Markdown link `[text](target)`; an autolink `<https://...>` has no parentheses and is not one.
LINK = re.compile(r"\[[^\]]*\]\(([^)\s]+)\)")
FENCE = re.compile(r"^\s*```")
HEADING = re.compile(r"^#{1,6}\s+(.*?)\s*#*\s*$")


def slug(heading):
    """The anchor that GitHub makes of a heading: lower case, the back-quotes and the other marks
    gone, each space a hyphen."""
    text = heading.strip().lower().replace("`", "")
    text = re.sub(r"[^\w\- ]", "", text)
    return text.replace(" ", "-")


def anchors(text):
    """The anchors of the headings of a Markdown text, outside code blocks."""
    found, in_code = set(), False
    for line in text.splitlines():
        if FENCE.match(line):
            in_code = not in_code
        elif not in_code and (heading := HEADING.match(line)):
            found.add(slug(heading.group(1)))
    return found


def links(text):
    """The link targets of a Markdown text, outside code blocks."""
    found, in_code = [], False
    for line in text.splitlines():
        if FENCE.match(line):
            in_code = not in_code
        elif not in_code:
            found += LINK.findall(line)
    return found


def link_problems(documents):
    """Check 5 over the player docs: a relative link goes to one of them, and its anchor is a
    heading there. `documents` maps the full path of each player doc to its text."""
    known = {os.path.normcase(os.path.normpath(path)): anchors(text) for path, text in documents.items()}
    problems = []
    for path, text in documents.items():
        name = os.path.relpath(path, REPO).replace("\\", "/")
        for target in links(text):
            if re.match(r"^[a-z][a-z0-9+.-]*:", target, re.IGNORECASE):
                continue
            file, _, anchor = target.partition("#")
            goal = path if not file else os.path.join(os.path.dirname(path), file)
            goal = os.path.normcase(os.path.normpath(goal))
            if goal not in known:
                problems.append(f"{name} links to `{target}`, which is not one of the player docs")
            elif anchor and anchor not in known[goal]:
                problems.append(f"{name} links to `{target}`, whose anchor is no heading of that file")
    return problems


def self_test():
    assert slug("The first start: the details") == "the-first-start-the-details"
    assert slug("In `mgeXE.toml`, below [runtime]") == "in-mgexetoml-below-runtime"
    assert slug("Install with Mod Organizer 2, without Root Builder") == "install-with-mod-organizer-2-without-root-builder"
    text = "# A b\n```\n# not\n[x](../no.md)\n```\n## C: d\n[y](#a-b) [z](https://e.org/f) [w](b.md#c-d)\n"
    assert anchors(text) == {"a-b", "c-d"}
    assert links(text) == ["#a-b", "https://e.org/f", "b.md#c-d"]
    a, b = os.path.join(REPO, "a.md"), os.path.join(REPO, "docs", "b.md")
    docs = {a: "# A\n[1](docs/b.md#c) [2](docs/b.md#gone) [3](DEVELOPERS.md) [4](https://x.org)", b: "## C\n[5](../a.md#a)"}
    assert link_problems(docs) == [
        "a.md links to `docs/b.md#gone`, whose anchor is no heading of that file",
        "a.md links to `DEVELOPERS.md`, which is not one of the player docs",
    ], link_problems(docs)
    # A switch that only the host crate reads: RENDERER.md can name it (check 2), and check 1
    # asks no row for a crate switch that RENDERER.md does not name. The names are made of parts,
    # so that this file does not read them for check 1 of the plain run.
    own, crate, unnamed = ("MGE_XE_" + part for part in ("OWN", "CRATE", "UNNAMED"))
    with tempfile.TemporaryDirectory() as mge:
        os.makedirs(os.path.join(mge, "mgeHost64", "src"))
        with open(os.path.join(mge, "mgeHost64", "src", "a.rs"), "w", encoding="utf-8") as code:
            code.write(f'switches::on("{own}")\n')
        renderer = os.path.join(mge, "RENDERER.md")
        with open(renderer, "w", encoding="utf-8") as doc:
            doc.write(f"- `{own}=1`: a switch of MGE XE.\n- `{crate}=1`: a switch of the crate.\n")
        folders = ("mgeHost64/src",)
        problems, _ = switches(mge, folders, (renderer,))
        assert problems == [f"RENDERER.md names `{crate}`, which no code reads"], problems
        problems, _ = switches(mge, folders, (renderer,), read_elsewhere={crate: "x", unnamed: "y"})
        assert problems == [], problems


def code_files(repo, folders):
    for folder in folders:
        for root, _, names in os.walk(os.path.join(repo, folder)):
            for name in names:
                if name.endswith((".rs", ".py", ".lua", ".cpp", ".h")):
                    yield os.path.join(root, name)


def reads_in(repo, folders):
    """The switches that the code of `folders` names in quotes, with the first file of each."""
    read = {}
    for path in code_files(repo, folders):
        text = open(path, encoding="utf-8", errors="replace").read()
        for name in READS.findall(text):
            read.setdefault(name, os.path.relpath(path, repo).replace("\\", "/"))
    return read


def switches(repo, folders, documents, also_read=(), read_elsewhere=()):
    """Checks 1 and 2 over `documents` together: the problems, and the switches read. A switch is
    documented when one of the documents names it. The code of `also_read` and the names of
    `read_elsewhere` (the switches of another repo's code) count as read for check 2 only."""
    texts = {os.path.basename(document): open(document, encoding="utf-8").read() for document in documents}
    documented = {name for text in texts.values() for name in NAME.findall(text)}
    read = reads_in(repo, folders)
    known = set(read) | set(reads_in(repo, also_read)) | set(read_elsewhere)
    names_of_documents = " or ".join(texts)
    problems = [f"{name} is read in {where} and not in {names_of_documents}" for name, where in sorted(read.items()) if name not in documented]
    for doc, text in texts.items():
        problems += [f"{doc} names `{name}`, which no code reads" for name in sorted(set(NAMED.findall(text))) if name not in known]
    return problems, read


def main():
    if "--mge" in sys.argv[1:]:
        # `--mge-dir DIR`: another MGE XE tree than the render-link sibling (a worktree's hook).
        arguments = sys.argv[1:]
        mge = arguments[arguments.index("--mge-dir") + 1] if "--mge-dir" in arguments else MGE
        crate_reads = reads_in(REPO, ("host/src",))
        problems, read = switches(mge, ("mgeHost64/src", "d3d8/src"), (os.path.join(mge, "RENDERER.md"),),
                                  also_read=("d3d8/cpp",), read_elsewhere=crate_reads)
        for problem in problems:
            print(problem)
        print(f"{len(read)} switches read in MGE XE's code, {len(problems)} problems")
        return 1 if problems else 0
    self_test()
    documents = PLAYER_DOCS + (DEVELOPERS,)
    missing = [document for document in documents if not os.path.isfile(document) or not open(document, encoding="utf-8").read().strip()]
    if missing:
        for document in missing:
            print(f"{os.path.relpath(document, REPO)} is missing or empty")
        return 1
    problems, read = switches(REPO, ("src", "host/src", "d3d8/src", "tools", "mod"), documents)
    problems += link_problems({document: open(document, encoding="utf-8").read() for document in PLAYER_DOCS})
    for document in documents:
        text = open(document, encoding="utf-8").read()
        for path in PATH.findall(text):
            if path.startswith(NOT_IN_REPO) or "<" in path:
                continue
            if not os.path.exists(os.path.join(REPO, path)):
                problems.append(f"{os.path.basename(document)} names `{path}`, which does not exist")
    tools = os.path.join(REPO, "tools")
    listed = open(os.path.join(tools, "README.md"), encoding="utf-8").read()
    for name in sorted(os.listdir(tools)):
        if name.endswith(".py") and f"`{name}`" not in listed:
            problems.append(f"tools/{name} has no row in tools/README.md")
    for problem in problems:
        print(problem)
    print(f"{len(read)} switches read in the code, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
