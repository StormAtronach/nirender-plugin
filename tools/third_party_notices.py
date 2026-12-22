"""Writes the third-party notices of the crates inside the shipped programs.

    python -I tools/third_party_notices.py --out FILE [--mge DIR] [--root NAME ...]
    python -I tools/third_party_notices.py --self-test

`cargo metadata` of the MGE XE workspace, for the Windows target (its lock file is the one
that numidium.exe and MGEXEgui.exe are built with; the host crate's own lock serves only the
test program nirender-host.exe, which is not shipped), names the manifest folder of each
crate in the registry or in a git checkout. Only the normal dependencies count: a crate that
serves the build or the tests only (a build dependency, a dev dependency) is not in a program.
The license files beside the manifest (LICENSE*, COPYING*, NOTICE*, UNLICENSE, and the font
licenses in a `fonts` folder) go into the file, each distinct text once, and each crate
names its texts. A crate from a git source names the repository and the commit that the lock
pins, and its own repository URL when that differs (the egui fork pin, D1172). A crate
without a license file gets the standard text of its license id with its authors (CC0-1.0:
the text alone, as it has no copyright line), or the Apache-2.0 text of another crate; a crate with neither stops the run and names itself. The
output is sorted and carries no date. The roots are `mgeHost64`
(numidium.exe) and `MGEXEgui` by default; `d3d8` and `dinput8` have a subset of the same
crates.

`release.py` runs it and puts the file into the archive as THIRD-PARTY-NOTICES.txt.

The sources that are no crate are fixed entries (`shader_sources`): the WGSL of
block_compression, which numidium.exe holds as text (the submodule
third_party/block_compression of this repository, W755), and the WGSL port of Khronos PBR
Neutral, the tone curve `khronos_pbr_neutral` (the folder third_party/khronos_pbr_neutral of
the MGE XE repository, W765), and the three.js and Filament sources
of the tone curve `agx` (the folders third_party/agx_threejs and third_party/agx_filament of
the MGE XE repository, W766). Their license files go into the file the same way; an entry
without a license file stops the run.
"""
import argparse
import hashlib
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
MGE = os.path.join(os.path.dirname(PLUGIN), "MGE-XE-G7-render-link")
TARGET = "x86_64-pc-windows-msvc"
LICENSE_NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "OFL", "UFL")

# The standard texts of the licenses that crates without a license file use, with the
# place of the authors.
MIT = """MIT License

Copyright (c) {authors}

Permission is hereby granted, free of charge, to any person obtaining a copy of this
software and associated documentation files (the "Software"), to deal in the Software
without restriction, including without limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
"""
ZLIB = """zlib License

Copyright (c) {authors}

This software is provided 'as-is', without any express or implied warranty. In no event
will the authors be held liable for any damages arising from the use of this software.

Permission is granted to anyone to use this software for any purpose, including commercial
applications, and to alter it and redistribute it freely, subject to the following
restrictions:

1. The origin of this software must not be misrepresented; you must not claim that you
   wrote the original software. If you use this software in a product, an acknowledgment
   in the product documentation would be appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be misrepresented
   as being the original software.
3. This notice may not be removed or altered from any source distribution.
"""
BSL = """Boost Software License - Version 1.0 - August 17th, 2003

Copyright (c) {authors}

Permission is hereby granted, free of charge, to any person or organization obtaining a
copy of the software and accompanying documentation covered by this license (the
"Software") to use, reproduce, display, distribute, execute, and transmit the Software,
and to prepare derivative works of the Software, and to permit third-parties to whom the
Software is furnished to do so, all subject to the following:

The copyright notices in the Software and this entire statement, including the above
license grant, this restriction and the following disclaimer, must be included in all
copies of the Software, in whole or in part, and all derivative works of the Software,
unless such copies or derivative works are solely in the form of machine-executable
object code generated by a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT SHALL THE COPYRIGHT HOLDERS OR ANYONE
DISTRIBUTING THE SOFTWARE BE LIABLE FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN
CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR
THE USE OR OTHER DEALINGS IN THE SOFTWARE.
"""
# CC0-1.0 has no copyright line, so its text is the same for each crate. The text is
# https://creativecommons.org/publicdomain/zero/1.0/legalcode.txt (hexf-parse, W711).
CC0 = """Creative Commons Legal Code

CC0 1.0 Universal

    CREATIVE COMMONS CORPORATION IS NOT A LAW FIRM AND DOES NOT PROVIDE
    LEGAL SERVICES. DISTRIBUTION OF THIS DOCUMENT DOES NOT CREATE AN
    ATTORNEY-CLIENT RELATIONSHIP. CREATIVE COMMONS PROVIDES THIS
    INFORMATION ON AN "AS-IS" BASIS. CREATIVE COMMONS MAKES NO WARRANTIES
    REGARDING THE USE OF THIS DOCUMENT OR THE INFORMATION OR WORKS
    PROVIDED HEREUNDER, AND DISCLAIMS LIABILITY FOR DAMAGES RESULTING FROM
    THE USE OF THIS DOCUMENT OR THE INFORMATION OR WORKS PROVIDED
    HEREUNDER.

Statement of Purpose

The laws of most jurisdictions throughout the world automatically confer
exclusive Copyright and Related Rights (defined below) upon the creator
and subsequent owner(s) (each and all, an "owner") of an original work of
authorship and/or a database (each, a "Work").

Certain owners wish to permanently relinquish those rights to a Work for
the purpose of contributing to a commons of creative, cultural and
scientific works ("Commons") that the public can reliably and without fear
of later claims of infringement build upon, modify, incorporate in other
works, reuse and redistribute as freely as possible in any form whatsoever
and for any purposes, including without limitation commercial purposes.
These owners may contribute to the Commons to promote the ideal of a free
culture and the further production of creative, cultural and scientific
works, or to gain reputation or greater distribution for their Work in
part through the use and efforts of others.

For these and/or other purposes and motivations, and without any
expectation of additional consideration or compensation, the person
associating CC0 with a Work (the "Affirmer"), to the extent that he or she
is an owner of Copyright and Related Rights in the Work, voluntarily
elects to apply CC0 to the Work and publicly distribute the Work under its
terms, with knowledge of his or her Copyright and Related Rights in the
Work and the meaning and intended legal effect of CC0 on those rights.

1. Copyright and Related Rights. A Work made available under CC0 may be
protected by copyright and related or neighboring rights ("Copyright and
Related Rights"). Copyright and Related Rights include, but are not
limited to, the following:

  i. the right to reproduce, adapt, distribute, perform, display,
     communicate, and translate a Work;
 ii. moral rights retained by the original author(s) and/or performer(s);
iii. publicity and privacy rights pertaining to a person's image or
     likeness depicted in a Work;
 iv. rights protecting against unfair competition in regards to a Work,
     subject to the limitations in paragraph 4(a), below;
  v. rights protecting the extraction, dissemination, use and reuse of data
     in a Work;
 vi. database rights (such as those arising under Directive 96/9/EC of the
     European Parliament and of the Council of 11 March 1996 on the legal
     protection of databases, and under any national implementation
     thereof, including any amended or successor version of such
     directive); and
vii. other similar, equivalent or corresponding rights throughout the
     world based on applicable law or treaty, and any national
     implementations thereof.

2. Waiver. To the greatest extent permitted by, but not in contravention
of, applicable law, Affirmer hereby overtly, fully, permanently,
irrevocably and unconditionally waives, abandons, and surrenders all of
Affirmer's Copyright and Related Rights and associated claims and causes
of action, whether now known or unknown (including existing as well as
future claims and causes of action), in the Work (i) in all territories
worldwide, (ii) for the maximum duration provided by applicable law or
treaty (including future time extensions), (iii) in any current or future
medium and for any number of copies, and (iv) for any purpose whatsoever,
including without limitation commercial, advertising or promotional
purposes (the "Waiver"). Affirmer makes the Waiver for the benefit of each
member of the public at large and to the detriment of Affirmer's heirs and
successors, fully intending that such Waiver shall not be subject to
revocation, rescission, cancellation, termination, or any other legal or
equitable action to disrupt the quiet enjoyment of the Work by the public
as contemplated by Affirmer's express Statement of Purpose.

3. Public License Fallback. Should any part of the Waiver for any reason
be judged legally invalid or ineffective under applicable law, then the
Waiver shall be preserved to the maximum extent permitted taking into
account Affirmer's express Statement of Purpose. In addition, to the
extent the Waiver is so judged Affirmer hereby grants to each affected
person a royalty-free, non transferable, non sublicensable, non exclusive,
irrevocable and unconditional license to exercise Affirmer's Copyright and
Related Rights in the Work (i) in all territories worldwide, (ii) for the
maximum duration provided by applicable law or treaty (including future
time extensions), (iii) in any current or future medium and for any number
of copies, and (iv) for any purpose whatsoever, including without
limitation commercial, advertising or promotional purposes (the
"License"). The License shall be deemed effective as of the date CC0 was
applied by Affirmer to the Work. Should any part of the License for any
reason be judged legally invalid or ineffective under applicable law, such
partial invalidity or ineffectiveness shall not invalidate the remainder
of the License, and in such case Affirmer hereby affirms that he or she
will not (i) exercise any of his or her remaining Copyright and Related
Rights in the Work or (ii) assert any associated claims and causes of
action with respect to the Work, in either case contrary to Affirmer's
express Statement of Purpose.

4. Limitations and Disclaimers.

 a. No trademark or patent rights held by Affirmer are waived, abandoned,
    surrendered, licensed or otherwise affected by this document.
 b. Affirmer offers the Work as-is and makes no representations or
    warranties of any kind concerning the Work, express, implied,
    statutory or otherwise, including without limitation warranties of
    title, merchantability, fitness for a particular purpose, non
    infringement, or the absence of latent or other defects, accuracy, or
    the present or absence of errors, whether or not discoverable, all to
    the greatest extent permissible under applicable law.
 c. Affirmer disclaims responsibility for clearing rights of other persons
    that may apply to the Work or any use thereof, including without
    limitation any person's Copyright and Related Rights in the Work.
    Further, Affirmer disclaims responsibility for obtaining any necessary
    consents, permissions or other rights required for any use of the
    Work.
 d. Affirmer understands and acknowledges that Creative Commons is not a
    party to this document and has no duty or obligation with respect to
    this CC0 or use of the Work.
"""
STANDARD = {"MIT": MIT, "Zlib": ZLIB, "BSL-1.0": BSL, "CC0-1.0": CC0}
BLOCK_COMPRESSION = os.path.join("third_party", "block_compression")
KHRONOS_PBR_NEUTRAL = os.path.join("third_party", "khronos_pbr_neutral")
AGX_THREEJS = os.path.join("third_party", "agx_threejs")
AGX_FILAMENT = os.path.join("third_party", "agx_filament")


def shader_sources(plugin=PLUGIN, mge=MGE):
    """The fixed entries: the sources inside the programs that are no crate, each with the folder of its license file
    and its commit. The tree of `plugin` pins block_compression; the port of Khronos PBR Neutral and the two sources
    of the tone curve agx in the MGE XE tree `mge` name their commits in their READMEs."""
    pin = subprocess.run(["git", "-C", plugin, "ls-files", "-s", "--", BLOCK_COMPRESSION.replace("\\", "/")],
                         capture_output=True, text=True).stdout.split()
    return [{
        "name": "block_compression (WGSL shaders, MIT)",
        "version": "commit %s" % (pin[1][:8] if len(pin) > 1 else "not pinned"),
        "license": "MIT",
        "authors": "Nils Hasenbanck, Intel Corporation",
        "from": "https://github.com/hasenbanck/block_compression",
        "folder": os.path.join(plugin, BLOCK_COMPRESSION),
        "in": "numidium.exe: the encoder of the mip levels that the helper makes",
    }, {
        "name": "Khronos PBR Neutral (WGSL port, Apache-2.0)",
        "version": "commit 180b1a7b",
        "license": "Apache-2.0",
        "authors": "Copyright 2024 The Khronos Group, Inc.",
        "from": "https://github.com/KhronosGroup/ToneMapping",
        "folder": os.path.join(mge, KHRONOS_PBR_NEUTRAL),
        "in": "numidium.exe: the tone curve khronos_pbr_neutral",
    }, {
        "name": "three.js AgX tone mapping (WGSL port, MIT)",
        "version": "commit 7b690028",
        "license": "MIT",
        "authors": "three.js authors",
        "from": "https://github.com/mrdoob/three.js",
        "folder": os.path.join(mge, AGX_THREEJS),
        "in": "numidium.exe: the tone curve agx (the matrices and the order of the steps)",
    }, {
        "name": "Filament AgX tone mapper (WGSL port, Apache-2.0)",
        "version": "commit 0880ea05",
        "license": "Apache-2.0",
        "authors": "Copyright (C) 2021 The Android Open Source Project",
        "from": "https://github.com/google/filament",
        "folder": os.path.join(mge, AGX_FILAMENT),
        "in": "numidium.exe: the tone curve agx (the polynomial of the curve)",
    }]


def metadata(mge):
    cargo = os.path.join(os.path.expanduser("~"), ".cargo", "bin", "cargo.exe")
    command = [cargo if os.path.isfile(cargo) else "cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]
    result = subprocess.run(command, cwd=mge, capture_output=True, text=True, encoding="utf-8")
    if result.returncode != 0:
        raise SystemExit("cargo metadata failed in %s:\n%s" % (mge, result.stderr))
    return json.loads(result.stdout)


def built_crates(mge, roots):
    """The (name, version) of the crates in the normal build of the roots, from `cargo tree -e normal`. The metadata
    merges the features of the tests' crates into the shipped ones, so it alone also names crates that only a test
    build has (W786). One call for all the roots, as xtask builds them: a feature that one program turns on is then
    on in the other too."""
    cargo = os.path.join(os.path.expanduser("~"), ".cargo", "bin", "cargo.exe")
    command = [cargo if os.path.isfile(cargo) else "cargo", "tree", "--locked", "-e", "normal", "--target", TARGET, "--prefix", "none", "--no-dedupe", "-f", "{p}"]
    for root in roots:
        command += ["-p", root]
    result = subprocess.run(command, cwd=mge, capture_output=True, text=True, encoding="utf-8")
    if result.returncode != 0:
        raise SystemExit("cargo tree failed in %s:\n%s" % (mge, result.stderr))
    return tree_crates(result.stdout)


def tree_crates(text):
    """The (name, version) of each line of `cargo tree --prefix none -f {p}`: "name v1.2.3", then a source."""
    found = set()
    for line in text.splitlines():
        if line.strip():
            name, version = line.split()[:2]
            if not version.startswith("v"):
                raise SystemExit("a line of cargo tree has no version: %r" % line)
            found.add((name, version[1:]))
    return found


def reachable(meta, roots, built=None):
    """The packages that the programs of the roots are built from: the normal dependencies,
    followed from the roots; workspace members left out. With `built` (`built_crates`), only those."""
    by_id = {p["id"]: p for p in meta["packages"]}
    normal = {}
    for node in meta["resolve"]["nodes"]:
        normal[node["id"]] = [d["pkg"] for d in node["deps"] if any(kind["kind"] is None for kind in d["dep_kinds"])]
    starts = [p["id"] for p in meta["packages"] if p["name"] in roots and p["source"] is None]
    missing = set(roots) - {by_id[s]["name"] for s in starts}
    if missing:
        raise SystemExit("no workspace member named %s" % ", ".join(sorted(missing)))
    seen = set()
    stack = list(starts)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        stack.extend(normal.get(pid, []))
    crates = [by_id[pid] for pid in seen if by_id[pid]["source"]]
    if built is not None:
        crates = [p for p in crates if (p["name"], p["version"]) in built]
    return sorted(crates, key=lambda p: (p["name"].lower(), p["version"]))


def license_files(folder):
    """The license files of a crate: beside its manifest, and in a `fonts` folder."""
    found = []
    for sub in ("", "fonts"):
        place = os.path.join(folder, sub)
        if not os.path.isdir(place):
            continue
        for name in sorted(os.listdir(place)):
            upper = name.upper()
            if upper.startswith(LICENSE_NAMES) or upper.endswith("LICENSE.TXT") or upper.endswith("LICENSE.MD"):
                path = os.path.join(place, name)
                if os.path.isfile(path):
                    found.append(path)
    return found


def read_text(path):
    data = open(path, "rb").read()
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = data.decode("latin-1")
    return text.replace("\r\n", "\n").strip() + "\n"


def license_ids(expression):
    return [t.strip("() ") for t in expression.replace(" OR ", "|").replace(" AND ", "|").replace("/", "|").split("|")]


def plain_url(url):
    """A repository URL without a last slash and a last ".git", so that two spellings of one repository compare equal."""
    url = url.rstrip("/")
    return url[:-len(".git")] if url.endswith(".git") else url


def source_of(package):
    """Where the crate's code came from. A crate from a git source names the repository and the commit that the lock
    file pins, as the build took the code from there; when the crate's own `repository` is another URL (a fork of
    it, or a folder of it), that URL follows in brackets. Another crate names its `repository`, else its source."""
    source = package["source"]
    if not source.startswith("git+"):
        return package.get("repository") or source
    url = plain_url(source[len("git+"):].split("#", 1)[0].split("?", 1)[0])
    commit = source.split("#", 1)[1] if "#" in source else ""
    where = "%s at commit %s" % (url, commit) if commit else url
    named = package.get("repository")
    if named and plain_url(named) != url:
        where += " (the crate names %s)" % named
    return where


def notices(meta, roots, fixed=(), built=None):
    """The text of the notices file: the crates of `roots`, then the fixed entries `fixed` (`shader_sources`)."""
    packages = reachable(meta, roots, built)
    texts = {}  # the hash of a text: (its number, the text)

    def number_of(text):
        key = hashlib.sha256(text.encode("utf-8")).hexdigest()
        if key not in texts:
            texts[key] = (len(texts) + 1, text)
        return texts[key][0]

    # Each crate: the numbers of its texts and what they are.
    rows = {}
    apache = None
    for p in packages:
        files = license_files(os.path.dirname(p["manifest_path"]))
        rows[p["id"]] = ([number_of(read_text(path)) for path in files], [os.path.basename(path) for path in files])
        for path in files:
            if apache is None and os.path.basename(path).upper().startswith("LICENSE-APACHE"):
                apache = (read_text(path), p["name"])
    # A crate without a license file: the standard text of one license it offers, or the
    # Apache-2.0 text of another crate. A crate that offers neither stops the run.
    unknown = []
    for p in packages:
        numbers, names = rows[p["id"]]
        if names:
            continue
        expression = p.get("license") or ""
        authors = ", ".join(p.get("authors") or []) or "the authors of " + p["name"]
        ids = license_ids(expression)
        chosen = next((i for i in ids if i in STANDARD), None)
        if chosen:
            numbers.append(number_of(STANDARD[chosen].format(authors=authors)))
            names.append("the standard %s text" % chosen)
        elif "Apache-2.0" in ids and apache:
            numbers.append(number_of(apache[0]))
            names.append("the Apache-2.0 text of %s" % apache[1])
        else:
            unknown.append("%s %s (%s, %s)" % (p["name"], p["version"], expression or "no license named", os.path.dirname(p["manifest_path"])))
    if unknown:
        raise SystemExit("no license file and no standard text for: " + "; ".join(unknown))
    # The fixed entries: their own license files only.
    fixed_rows = []
    for entry in fixed:
        files = license_files(entry["folder"])
        if not files:
            raise SystemExit("no license file for %s in %s: a submodule that is not checked out, or an MGE XE tree "
                             "from before the entry" % (entry["name"], entry["folder"]))
        fixed_rows.append((entry, [number_of(read_text(path)) for path in files], [os.path.basename(path) for path in files]))
    out = []
    out.append("THIRD-PARTY NOTICES\n")
    out.append("The programs of this archive built from Rust (numidium.exe, MGEXEgui.exe, d3d8.dll, dinput8.dll)")
    out.append("are built from the crates below, under the licenses named: the normal dependencies of the")
    out.append("programs %s in the lock file of MGE XE G7, for Windows. A program uses a subset of them," % " and ".join(roots))
    out.append("and a crate that only serves the compile (a macro) leaves no code in a program.")
    out.append("Each crate names its license texts by number; the texts are after the list, each once.")
    out.append("Written by tools/third_party_notices.py of nirender-plugin from `cargo metadata`.\n")
    out.append("%d crates, %d distinct license texts.\n" % (len(packages), len(texts)))
    out.append("THE CRATES\n")
    for p in packages:
        numbers, names = rows[p["id"]]
        where = source_of(p)
        out.append("%s %s\n  license: %s\n  authors: %s\n  from: %s\n  texts: %s (%s)" % (
            p["name"], p["version"], p.get("license") or "not named in the crate", ", ".join(p.get("authors") or []) or "not named",
            where, ", ".join(str(n) for n in numbers), ", ".join(names)))
    if fixed_rows:
        out.append("\nOTHER SOURCES (no crate)\n")
        for entry, numbers, names in fixed_rows:
            out.append("%s %s\n  license: %s\n  authors: %s\n  from: %s\n  in: %s\n  texts: %s (%s)" % (
                entry["name"], entry["version"], entry["license"], entry["authors"], entry["from"], entry["in"],
                ", ".join(str(n) for n in numbers), ", ".join(names)))
    out.append("\nTHE LICENSE TEXTS\n")
    for number, text in sorted(texts.values()):
        out.append("=" * 78)
        out.append("TEXT %d" % number)
        out.append("=" * 78 + "\n")
        out.append(text)
    return "\n".join(out)


def self_test():
    """A fixture in a temporary folder: a crate with two license files, one with none and the
    standard MIT text, one with none and the Apache-2.0 text of the first, a dev dependency
    and a build dependency that must not appear, and one with no file and no standard text,
    which must stop the run."""
    import tempfile

    def package(name, license, authors, files):
        folder = os.path.join(root, name)
        os.makedirs(folder)
        for file_name, text in files.items():
            with open(os.path.join(folder, file_name), "w", encoding="utf-8") as out:
                out.write(text)
        return {"id": name, "name": name, "version": "1.0.0", "source": None if name == "app" else "registry+x", "license": license, "authors": authors, "repository": None, "manifest_path": os.path.join(folder, "Cargo.toml")}

    def dep(name, kind=None):
        return {"pkg": name, "dep_kinds": [{"kind": kind, "target": None}]}

    with tempfile.TemporaryDirectory() as root:
        meta = {"packages": [
            package("app", None, [], {}),
            package("two-files", "MIT OR Apache-2.0", ["A. Author"], {"LICENSE-MIT": "the mit text of two-files\n", "LICENSE-APACHE": "the apache text\n"}),
            package("no-file", "MIT", ["B. Author"], {}),
            package("apache-only", "Apache-2.0", ["C. Author"], {}),
            package("for-tests", "MIT", [], {}),
            package("for-build", "MIT", [], {}),
        ], "resolve": {"nodes": [
            {"id": "app", "deps": [dep("two-files"), dep("no-file"), dep("apache-only"), dep("for-tests", "dev"), dep("for-build", "build")]},
            {"id": "two-files", "deps": []},
            {"id": "no-file", "deps": []},
            {"id": "apache-only", "deps": []},
            {"id": "for-tests", "deps": []},
            {"id": "for-build", "deps": []},
        ]}}
        text = notices(meta, ["app"])
        assert "3 crates, 3 distinct license texts." in text, text
        assert "for-tests" not in text and "for-build" not in text, text
        assert "apache-only 1.0.0\n  license: Apache-2.0\n  authors: C. Author\n  from: registry+x\n  texts: 1 (the Apache-2.0 text of two-files)" in text, text
        assert "no-file 1.0.0\n  license: MIT\n  authors: B. Author\n  from: registry+x\n  texts: 3 (the standard MIT text)" in text, text
        assert "two-files 1.0.0\n  license: MIT OR Apache-2.0\n  authors: A. Author\n  from: registry+x\n  texts: 1, 2 (LICENSE-APACHE, LICENSE-MIT)" in text, text
        assert "Copyright (c) B. Author" in text and "the mit text of two-files" in text, text
        assert text == notices(meta, ["app"]), "the output is not deterministic"
        # W786: a crate that only the merged features of a test build bring in is not in the tree of the normal build.
        built = tree_crates("app v1.0.0 (C:\\x\\app)\ntwo-files v1.0.0\nno-file v1.0.0 (https://x.org/y#abc)\ntwo-files v1.0.0\n")
        assert built == {("app", "1.0.0"), ("two-files", "1.0.0"), ("no-file", "1.0.0")}, built
        less = notices(meta, ["app"], built=built)
        assert "2 crates, " in less and "apache-only" not in less, less

        # A git crate names the repository and the commit of its source; the crate's own other URL follows.
        fork = "git+https://github.com/M0Rf30/egui?rev=919318047be52750242306255afcc20126c56cd9#919318047be52750242306255afcc20126c56cd9"
        egui = {"source": fork, "repository": "https://github.com/emilk/egui"}
        assert source_of(egui) == ("https://github.com/M0Rf30/egui at commit 919318047be52750242306255afcc20126c56cd9"
                                   " (the crate names https://github.com/emilk/egui)"), source_of(egui)
        tes3 = {"source": "git+https://github.com/Greatness7/tes3.git#bf6aa1af", "repository": "https://github.com/Greatness7/tes3/"}
        assert source_of(tes3) == "https://github.com/Greatness7/tes3 at commit bf6aa1af", source_of(tes3)
        assert source_of({"source": "git+https://x.org/y.git#abc", "repository": None}) == "https://x.org/y at commit abc"
        assert source_of({"source": "registry+x", "repository": "https://r"}) == "https://r"
        assert source_of({"source": "registry+x", "repository": None}) == "registry+x"
        meta["packages"].append(package("odd", "EUPL-1.2", [], {}))
        meta["resolve"]["nodes"][0]["deps"].append(dep("odd"))
        meta["resolve"]["nodes"].append({"id": "odd", "deps": []})
        try:
            notices(meta, ["app"])
        except SystemExit as stop:
            assert "odd 1.0.0 (EUPL-1.2" in str(stop), stop
        else:
            raise AssertionError("a crate without a license file and without a standard text did not stop the run")
        meta["packages"].pop(), meta["resolve"]["nodes"][0]["deps"].pop(), meta["resolve"]["nodes"].pop()

        # A CC0-1.0 crate without a license file (hexf-parse, W711) gets the standard CC0 text, which names no author.
        meta["packages"].append(package("public", "CC0-1.0", ["E. Author"], {}))
        meta["resolve"]["nodes"][0]["deps"].append(dep("public"))
        meta["resolve"]["nodes"].append({"id": "public", "deps": []})
        text = notices(meta, ["app"])
        assert "4 crates, 4 distinct license texts." in text, text
        assert "public 1.0.0\n  license: CC0-1.0\n  authors: E. Author\n  from: registry+x\n  texts: 4 (the standard CC0-1.0 text)" in text, text
        assert "CC0 1.0 Universal" in text and "Copyright (c) E. Author" not in text, text
        meta["packages"].pop(), meta["resolve"]["nodes"][0]["deps"].pop(), meta["resolve"]["nodes"].pop()

        # A fixed entry (W755): its LICENSE is a text of its own, after the crates; an entry whose LICENSE has the text
        # of a crate shares that number. The null: the same meta without the entries has 3 texts.
        shaders = os.path.join(root, "shaders")
        os.makedirs(shaders)
        with open(os.path.join(shaders, "LICENSE"), "w", encoding="utf-8") as out:
            out.write("the mit text of the shaders\n")
        entry = {"name": "shaders (WGSL, MIT)", "version": "commit 975d5fa1", "license": "MIT", "authors": "D. Author",
                 "from": "https://example.org/shaders", "folder": shaders, "in": "numidium.exe"}
        same = dict(entry, name="same text", folder=os.path.join(root, "two-files"))
        text = notices(meta, ["app"], [entry])
        assert "3 crates, 4 distinct license texts." in text, text
        assert ("OTHER SOURCES (no crate)\n\nshaders (WGSL, MIT) commit 975d5fa1\n  license: MIT\n  authors: D. Author\n"
                "  from: https://example.org/shaders\n  in: numidium.exe\n  texts: 4 (LICENSE)") in text, text
        assert "the mit text of the shaders" in text, text
        assert "3 crates, 3 distinct license texts." in notices(meta, ["app"]), "the null"
        assert "texts: 1, 2 (LICENSE-APACHE, LICENSE-MIT)" in notices(meta, ["app"], [same]).split("OTHER SOURCES")[1]
        # An entry without a license file (the submodule not checked out) stops the run.
        try:
            notices(meta, ["app"], [dict(entry, folder=os.path.join(root, "no-file"))])
        except SystemExit as stop:
            assert "no license file for shaders (WGSL, MIT)" in str(stop), stop
        else:
            raise AssertionError("an entry without a license file did not stop the run")
        # The real entry names the pin of this tree's index.
        real = shader_sources()[0]
        assert real["folder"].endswith(BLOCK_COMPRESSION) and real["version"].startswith("commit "), real
        # The port of Khronos PBR Neutral is in the MGE XE tree that the run names.
        khronos = shader_sources(mge=root)[1]
        assert khronos["folder"] == os.path.join(root, KHRONOS_PBR_NEUTRAL), khronos
        # The two sources of the tone curve agx are in the same tree.
        agx = [entry["folder"] for entry in shader_sources(mge=root)[2:]]
        assert agx == [os.path.join(root, AGX_THREEJS), os.path.join(root, AGX_FILAMENT)], agx
    print("third_party_notices self-test: ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", help="the file to write")
    ap.add_argument("--mge", default=MGE, help="the MGE XE repository")
    ap.add_argument("--root", action="append", default=[], help="a workspace member whose crates count (default: mgeHost64 and MGEXEgui)")
    ap.add_argument("--self-test", action="store_true", help="the fixture test, no cargo")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.out:
        ap.error("--out is required")
    roots = args.root or ["mgeHost64", "MGEXEgui"]
    text = notices(metadata(args.mge), roots, shader_sources(mge=args.mge), built_crates(args.mge, roots))
    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "w", encoding="utf-8", newline="\n") as out:
        out.write(text)
    print("%s: %d bytes" % (args.out, len(text.encode("utf-8"))))
    return 0


if __name__ == "__main__":
    sys.exit(main())
