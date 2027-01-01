"""Makes a test build release on GitHub, and removes the releases before it.

    python tools/release.py --notes <file.md> [--max-perf] [--mge DIR] [--repo OWNER/NAME]
        [--keep-old] [--no-build | --repack] [--dry-run] [--add SOURCE=PATH ...] [--add-dir SOURCE=PATH ...]
        [--source NAME=URL@COMMIT ...] (--set <sealed set> | --no-mwse) (--true-water <commit> | --no-true-water)
        (--sign-key <the release key's .pub> | --no-sign) [--ssh-keygen EXE]
    python -I tools/release.py --self-test    # the tests of the pure parts, no git, no cargo

The steps:

1. The version is the one of Cargo.toml of this repository. A release with that version
   must not be there. The work of the two repositories must be committed and pushed: the
   tag of the release goes on the commit that the programs name. An untracked file
   under a path that the build reads or the archive takes (the source folders, the
   manifests, the assets: `PLUGIN_SOURCES`, `MGE_SOURCES`) stops the release with its name,
   since it would go into the binaries without being in the tag. The tool must run from the
   nirender-plugin that the build takes, the sibling of the MGE XE tree (xtask's
   `plugin_dir`, mgeHost64's path dependency); from a worktree it stops. A crate from a git
   repository that is not on `ALLOWED_GIT_REPOSITORIES` in a packaged Cargo.lock (`PACKAGED_LOCKS`:
   this repository's two and the MGE XE repository's) stops the release, with the package, its
   source and the way out (D1049). The exception is `ALLOWED_GIT_PACKAGES`: the 6 crates of the
   egui fork at one commit, which ship as a known issue (D1172: the owner, 2026-12-10, release 0.6.0).
2. `tools/checks.py all --strict` runs the content checks of both repositories (a check
   whose repository is not on this machine is a failure, not a skip); `tools/docs.py`
   checks the doc comments of the plugin, the host crate and the helper (no broken link).
   `tools/clippy_baseline.py --check` stops the release when a Clippy lint has more warnings
   than `tools/clippy.baseline` holds. Then `cargo test` runs in the plugin, in the host crate
   and for the helper (`-p mgeHost64` in the MGE XE repository), each with the toolchain its
   tree pins (the version is printed); a failed test stops the release. `cargo xtask dist`
   in the MGE XE repository builds MGE XE and this plugin and packs the archive (`--max-perf`
   for the slow build of a final release). `--no-build` skips only the build and takes the
   archive that is in dist; the checks and the tests still run.
   `--repack` is for a change of what goes INTO the archive and not of the programs: a part of
   `--add-dir`, the file rules of this tool, the docs. It compiles nothing and runs no test. It
   takes the archive of `cargo xtask dist` in dist, reads the commits that its programs name, and
   stops when a path that a build can read changed since then (`NO_BUILD` has the paths that no
   build reads; every other path needs a build). The release then names the commits of the programs,
   also for its tags, and not the HEADs. The results of the docs, Clippy, the tests and the build
   come from `dist/checks-<tag>.txt` of that build; a release stops without them. All checks of the
   archive run again. So: keep the build tree with its `dist` until the release is out. On
   2027-01-01 two full builds of 0.9.1 (W916) changed only which files the archive holds.
   Each check of this step and of step 3 is a release check: its numbers come from its
   summary line and are judged by a fixed pass rule (`checks_numbers`, `docs_numbers`,
   `clippy_numbers`, `test_numbers`, `core_files_numbers`, `gate_numbers`; W604). A check
   whose output has no summary line fails, so a check that printed nothing cannot pass;
   `checks.py` must also have run and passed the MGE XE handshake and the self-tests of
   release.py, build_set.py and sets.py by name. Each check, its command, its numbers, its
   rule and its verdict (PASS, FAIL, NOT RUN, RECORD) go to `dist/checks-<tag>.txt`, written
   again after each check, so that a stop leaves the checks up to it; a FAIL stops the release.
   The file goes up with the release in the verify zip (below), and not in the archive (the
   archive's SHA-256 must not depend on it), and its count of each verdict goes into the
   notes in place of the token `{checks}`.
3. The build ids of the binaries of the archive (akulakhan.dll, numidium.exe, d3d8.dll) must
   name the HEADs of the two trees, with no "-dirty" (the check "the build ids of the
   archive", `common.parts_problems`): the tag, MANIFEST.txt and the notes name the HEADs,
   and with `--no-build` the archive in dist can be of older commits. With `--repack` they must
   name the commits of the earlier build, which the release then names. The tool prints those
   build ids for the notes. The archive goes up as
   `MGE-XE-G7-v<MGE XE>-nirender-v<plugin>.7z`, as a pre-release with the text of `--notes`.
   The MGE XE repository then gets the tag `nirender-v<plugin>` on the commit the archive
   was built from, pushed with the release (step 1 stops when that tag is there already).
   Two parts come from outside the two repositories, and the tool makes them itself (W328, the
   owner's D1372 point 8), before the build:
   - `--set <sealed set>`: the MWSE.dll with the native ABI that the plugin needs, from a set
     of build_set.py (after the E: gate and `sets.verify`), at `MWSE.dll`. Its line of
     `Numidium Licenses.txt` names the set's MWSE commit, which must be on a branch of origin (a dry run
     only prints that stop, as the other checks of step 1).
   - `--true-water <commit>`: True Water from `water-volumes-plugin` beside the main checkout at the
     commit (on a branch of origin): the tracked files of its folder `Water Volumes` below
     `Data Files`, and `watervolumes.dll` from a CMake build (preset win32-release) in a detached
     worktree below `target/release-true-water`. The build reads the main checkout's
     `deps/mwse-upstream`, which must be at the commit's pin with its lua51.lib. The slot hook
     does not see that build, so the tool asks the slot tool first and refuses the build when
     it refuses or does not load (verdict 1206 R1). The worktree goes after the build, also
     after a failure. Its line of `Numidium Licenses.txt` names the commit.
   A release names each one, or leaves it out on purpose with `--no-mwse` or
   `--no-true-water`. Two parts with the same path in the archive stop the release.
   Each `--add SOURCE=PATH` puts a file into it first, at PATH
   from the archive's root (the Morrowind folder).
   Each `--add-dir SOURCE=PATH` puts every file of the folder SOURCE into it, at PATH (`.`
   for the root) and their paths under SOURCE: for example a mod laid out as the game
   folder. One argument for a folder: 157 `--add` did
   not fit on the command line of Windows (v0.2.15).
   Of our own parts the archive has only what a player needs (`functional_additions`, `extra_files`):
   no docs and no shader packs. MWSE goes in as upstream ships it (the owner, 2027-01-01): all of its
   `misc/package`, and CSSE.dll. Only its updater stays out, since it replaces our MWSE.dll. The check
   "only what the game needs" stops a release with another file beside Data Files.
   One text goes in, `Numidium Licenses.txt`, since the licenses ask for it: each part of the
   archive with its license and its source repository at its commit, the GNU General Public
   License, version 2, the license texts of the added parts, and the notices of the crates inside
   the programs (`tools/third_party_notices.py`, from the MGE XE lock file). The
   MGE XE and nirender commits come from the two repositories, the MWSE and True Water
   commits from `--set` and `--true-water`; each `--source NAME=URL@COMMIT`
   names a part whose files come from `--add` or `--add-dir`.
   A release stops when it has fewer `--source` than `--add` and `--add-dir` arguments:
   that file is the written offer of the source of the GPL binaries in the archive, and no
   later step would catch a part without one. It is made before the build, so that a problem
   with it costs no build.
   Then the gate: the archive is unpacked into `target/release-gate` of the MGE XE repository
   and `tools/validate_retained.py baseline` replays the captures of the baseline on the
   helper in it, the one that ships. A failed gate stops the release, and so does a gate
   whose adapter word is not SAME: OTHER (the accepted pictures were made on another adapter
   or driver than this machine's), UNKNOWN (the helper printed no adapter, or the pictures
   name none) or no word. The pictures are the evidence of one GPU and one driver, so the
   baseline is accepted again on the release machine first (`validate_retained.py baseline --accept`).
   The adapter of its pictures (the GPU, the backend and the driver) and its result lines go
   into the notes in place of the token `{gate}` of their Tested block; the filled notes are
   written to `dist/notes-<tag>.md` and published. The notes follow
   `tools/notes-template.md`: their Tested block must hold the token (or, with `--no-gate`,
   the gate's result line marked "run by hand") and the run folder of the live checks through the mwse-mcp
   bridge (`YYYYmmdd-HHMMSS-label` under `results`), written by hand; a release stops at
   the start without them. `--no-gate` skips the gate.
   Before the gate, the tool writes `MANIFEST.txt` for the verify zip: the commits of the two repositories (as
   the binaries name them), the compiler, and the SHA-256, the size and the path of each of its
   files. The archive is then unpacked again, and its files must be those of MANIFEST.txt with
   their sizes and SHA-256, none missing and none extra (the check "MANIFEST.txt against the
   archive"). Then the SHA-256 of
   the archive itself goes into `<archive>.sha256` (the format of `sha256sum`) and into the
   notes in place of the token `{sha256}`, so that a player can check a download.
   Then the signatures (W604 part D, the owner's D662): with `--sign-key <the release key's
   .pub>`, the Windows ssh-agent signs the archive and MANIFEST.txt (`ssh-keygen -Y sign -n
   nirender-release`, Windows' own OpenSSH by its path, `--ssh-keygen`; SSH_AUTH_SOCK out of
   its environment, so that it asks the Windows agent), and each signature is checked against
   `tools/release-signers` (the check "the signatures"). The token `{signature}` of the notes gets the key's fingerprint, its line
   of release-signers and the command that checks a download. The tool reads no private key.
   Before the build it stops when the .pub is not one ed25519 key, when release-signers does not
   name that key for the principal nirender-release, or when the agent does not hold it
   (`ssh-add -L`): so ssh-keygen never asks for a passphrase. A release names `--sign-key` or
   `--no-sign` (a test build; the notes say "not signed"). A dry run signs nothing and asks no
   agent. What is published names the key by its fingerprint only (D316).
   The files that check a download go up as one asset beside the archive, the verify zip
   `<archive's name>-verify.zip` (W658, the owner's D724): the `.sha256`, MANIFEST.txt, the checks file, and
   with a signature `<archive>.sig`, `MANIFEST.txt.sig` and release-signers.
4. All other releases of the repository are deleted, so that a tester finds one build only.
   Their tags stay. `--keep-old` leaves the releases.

`--dry-run` does the steps up to the packed archive and publishes and deletes nothing; the
checks of step 1 then only print what would stop a release. A test of the archive's contents.

The tool starts no game.
"""
import argparse
import base64
import binascii
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
MGE = os.path.join(os.path.dirname(PLUGIN), "MGE-XE-G7-render-link")
sys.path.insert(0, HERE)
from common import REPO, SHORTEST_ID, TEST_RESULT, local, main_checkout, part_ids, parts_problems  # noqa: E402
from validate_retained import ADAPTER_LINE, ADAPTER_OTHER, ADAPTER_SAME, ADAPTER_UNKNOWN, adapter_note  # noqa: E402


# The environment of every program the tool starts: the shell's, without RUSTUP_TOOLCHAIN, so
# that each tree builds with the toolchain its rust-toolchain.toml pins (the tests, the Clippy
# baseline, the docs check and `cargo xtask dist` alike).
ENVIRONMENT = {key: value for key, value in os.environ.items() if key != "RUSTUP_TOOLCHAIN"}


def run(command, cwd=None, capture=False, env=None):
    result = subprocess.run(command, cwd=cwd, capture_output=capture, text=True, env=env or ENVIRONMENT)
    if result.returncode != 0:
        raise SystemExit("failed (%d): %s%s" % (result.returncode, " ".join(command), "\n" + result.stderr if capture else ""))
    return result.stdout if capture else ""


def version_of(manifest):
    text = open(manifest, encoding="utf-8").read()
    return re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE).group(1)


def stop(text, dry_run):
    """Stops a release; a dry run only prints it."""
    if not dry_run:
        raise SystemExit(text)
    print("dry run, a release would stop here: " + text)


# The one text file of the archive: the sources of its parts, and the licenses that must go with them.
LICENSES_FILE = "Numidium Licenses.txt"
# The files that the archive may have beside Data Files: our programs with the list in mge3, and the files of MWSE.
ROOT_FILES = {"d3d8.dll", "dinput8.dll", "MGEXEgui.exe", "numidium.exe", "mge3/MGE XE Default Statics Classifiers.toml", LICENSES_FILE,
              "MWSE.dll", "lua51.dll", "libcrypto-1_1.dll", "libssl-1_1.dll", "CSSE.dll", "Morrowind.pdb", "mwedit/customfunctions.dat"}
# The files of MWSE's own package. All of them stay, also the texts: the game did not start without one of them
# (core/csse/environment.lua, 2027-01-01), and a player of the official MWSE has them too.
MWSE_PACKAGE = re.compile(r"^(data files/mwse/((core|lib|config|\.vscode)/|mods/readme\.txt$)|data files/(textures|meshes)/mwse/|mwedit/)", re.IGNORECASE)
# What another added folder can hold and no player needs: the texts for people.
NOT_FUNCTIONAL = re.compile(r"(^|/)(readme[^/]*|[^/]*\.md|[^/]*copying-gpl[^/]*)$", re.IGNORECASE)
LICENSE_TEXT = re.compile(r"(^|/)[^/]*licen[sc]e[^/]*$", re.IGNORECASE)
# The paths of each repository that the build reads or the archive takes: an untracked file
# under one of them would go into the binaries or the archive without being in the tag.
PLUGIN_SOURCES = ("src/", "host/", "d3d8/", "mod/", "contract/", "build.rs", "build_support/", "third_party/", ".cargo/", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE")
MGE_SOURCES = ("d3d8/", "dinput8/", "mgeHost64/", "mge-config/", "MGEXEgui/", "distantland/", "xtask/", "assets/", "build_support/", "third_party/", ".cargo/", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "license.txt")
# The paths of both repositories that no build of the programs reads. `--repack` needs a build for every other path, so
# that a path which nobody put on a list costs a build and never ships an old program.
NO_BUILD = re.compile(r"^(docs/|tools/|\.github/|[^/]+\.md$)")

# The Cargo.lock files that a release packages: (the repository, the lock's path in it).
PACKAGED_LOCKS = (("nirender-plugin", "Cargo.lock"), ("nirender-plugin", "host/Cargo.lock"), ("render-link", "Cargo.lock"))
# The git repositories whose crates the releases already ship (the wgpu 31 page, section 11.1; D1049). A crate from
# any other git repository stops a release: the egui fork M0Rf30/egui and emilk/egui are not on the list. A
# repository goes on the list only by a change here, with the Reviewer's read.
ALLOWED_GIT_REPOSITORIES = (
    "https://github.com/Greatness7/tes3",
    "https://github.com/Greatness7/minsphere",
    "https://github.com/Greatness7/tex-packer",
    "https://github.com/gwihlidal/meshopt-rs",
    "https://github.com/DGriffin91/obvhs",
)
# The single packages that ship from a repository off the list: (repository, commit, package name). The match is
# exact: another commit, another package of the repository or another repository still stops the release. The egui
# fork pin of W723 ships as a known issue (D1172, the owner, 2026-12-10, release 0.6.0: "The wgpu 31 versioning
# issues of the dependencies can go as known issues"; for this release it replaces D1082); the notes name it. Remove
# these lines when egui on crates.io supports wgpu 31 (the wgpu 31 page, section 11.1, "The way back").
EGUI_FORK = "https://github.com/M0Rf30/egui"
EGUI_FORK_COMMIT = "919318047be52750242306255afcc20126c56cd9"
ALLOWED_GIT_PACKAGES = tuple(
    (EGUI_FORK, EGUI_FORK_COMMIT, name) for name in ("ecolor", "egui", "egui-wgpu", "emath", "epaint", "epaint_default_fonts"))


def status_entries(porcelain_z):
    """The entries of a `git status --porcelain -z --untracked-files=all` output: (state, path),
    the path as git has it (no quotes: a name with a space or a special character is quoted in
    the output without `-z`, and a quoted name passed the untracked stop). A rename carries
    its old name as a second NUL-ended field, which is skipped."""
    fields = porcelain_z.split("\0")
    entries = []
    index = 0
    while index < len(fields) and fields[index]:
        field = fields[index]
        entries.append((field[:2], field[3:]))
        index += 2 if field[0] in "RC" else 1
    return entries


def untracked_in_sources(entries, sources):
    """The untracked files of the status entries that are under one of the source paths (a
    folder ends with a slash; a file is named whole)."""
    untracked = [path for state, path in entries if state == "??"]
    return [path for path in untracked if any(path.startswith(source) if source.endswith("/") else path == source for source in sources)]


def plugin_of_the_build(mge):
    """The nirender-plugin that a build of `mge` takes: `cargo xtask dist` builds the sibling
    `nirender-plugin` of the MGE XE tree (xtask's `plugin_dir`), and mgeHost64 compiles the
    host crate from `../../nirender-plugin/host` (its Cargo.toml). A release must run from
    that checkout, or the archive holds another checkout's plugin while MANIFEST.txt and the
    tag name this one."""
    return os.path.realpath(os.path.join(os.path.dirname(os.path.realpath(mge)), "nirender-plugin"))


def clean_and_pushed(repo, sources, dry_run):
    """Stops when the repository has work that is not committed or not pushed, or an
    untracked file under a path the build or the archive takes."""
    status = status_entries(run(["git", "-C", repo, "status", "--porcelain", "-z", "--untracked-files=all"], capture=True))
    if any(state != "??" for state, _ in status):
        stop("%s has changes that are not committed" % repo, dry_run)
    untracked = untracked_in_sources(status, sources)
    if untracked:
        stop("%s has untracked files under the paths the build takes; add them or move them away: %s" % (repo, ", ".join(untracked)), dry_run)
    run(["git", "-C", repo, "fetch", "--quiet"])
    counted = subprocess.run(["git", "-C", repo, "rev-list", "--count", "@{upstream}..HEAD"], capture_output=True, text=True)
    if counted.returncode != 0:
        # A branch without an upstream (a new branch of a worktree) is not pushed either.
        stop("%s: the branch has no upstream, so its commits are not pushed" % repo, dry_run)
    elif counted.stdout.strip() != "0":
        stop("%s has %s commits that are not pushed" % (repo, counted.stdout.strip()), dry_run)


def git_repository(source):
    """The repository of a Cargo.lock git source: without "git+", the query (?rev=...), the fragment (#<commit>)
    and a last ".git", so that a URL with and without ".git" is the same repository."""
    url = source[len("git+"):].split("#", 1)[0].split("?", 1)[0].rstrip("/")
    return url[:-len(".git")] if url.endswith(".git") else url


def git_commit(source):
    """The commit of a Cargo.lock git source: its fragment (#<commit>), which Cargo writes in full; "" without one."""
    return source.split("#", 1)[1] if "#" in source else ""


def lock_packages(lock_text):
    """(name, version, source) of each [[package]] of a Cargo.lock; the source is "" for a package of the workspace."""
    packages = []
    for block in lock_text.split("[[package]]")[1:]:
        fields = dict(re.findall(r'^(name|version|source) = "([^"]*)"$', block, re.MULTILINE))
        packages.append((fields.get("name", "?"), fields.get("version", "?"), fields.get("source", "")))
    return packages


def git_source_problems(lock_name, lock_text):
    """One line for each package of the lock whose git source is from a repository that is not on
    ALLOWED_GIT_REPOSITORIES (D1049) and is not one of ALLOWED_GIT_PACKAGES. The repository match is exact, not by
    prefix, and not by rev; a single package matches by its repository, its commit and its name."""
    problems = []
    for name, version, source in lock_packages(lock_text):
        if not source.startswith("git+"):
            continue
        repository = git_repository(source)
        if repository in ALLOWED_GIT_REPOSITORIES or (repository, git_commit(source), name) in ALLOWED_GIT_PACKAGES:
            continue
        problems.append(
            "%s: the package %s %s comes from the git source %s, whose repository is not on the allow list "
            "(ALLOWED_GIT_REPOSITORIES in tools/release.py) and that is not one of ALLOWED_GIT_PACKAGES; no release "
            "ships on it. The way out: the crate's release "
            "on crates.io, or a commit of a repository on the list (the wgpu 31 page, section 11.1, \"The way back\")"
            % (lock_name, name, version, source))
    return problems


def unit_tests(mge, record):
    """Runs `cargo test` in the plugin, in the host crate and for the helper in the MGE XE
    repository, one check of `record` each. Each tree builds with the toolchain its
    rust-toolchain.toml pins (rustup reads it from the working folder; the plugin and MGE XE
    pin the same dated nightly, the host crate has none and takes the plugin's), and the
    version is printed first. A failed test stops the release."""
    trees = [("the plugin", PLUGIN, []), ("the host crate", os.path.join(PLUGIN, "host"), []), ("the helper", mge, ["-p", "mgeHost64"])]
    for name, folder, extra in trees:
        compiler = compiler_version(folder)
        print("the tests of %s, with %s" % (name, compiler), flush=True)
        record.run("cargo test, %s (%s)" % (name, compiler), ["cargo", "test"] + extra, folder, test_numbers)


# The verdicts of a release check (`CheckRecord`): RECORD is a number kept with no rule.
PASS, FAIL, NOT_RUN, RECORD = "PASS", "FAIL", "NOT RUN", "RECORD"
CHECKS_TOKEN = "{checks}"


class CheckRecord:
    """The release checks of one release, each with its command, its numbers, its pass rule and
    its verdict, in `dist/checks-<tag>.txt`. The file is written again after each check, so it
    holds the checks up to a stop. A check whose output has no numbers fails: a check that
    printed nothing cannot pass."""

    def __init__(self, path, tag, dry_run, roots):
        self.path, self.tag, self.dry_run, self.rows = path, tag, dry_run, []
        # The repositories by their names, for the public text of a command (`command_text`).
        self.roots = roots

    def add(self, name, command, numbers, rule, verdict):
        """Keeps one check and writes the file; a FAIL stops the release (a dry run prints it)."""
        self.rows.append((name, command, numbers, rule, verdict))
        write_text(self.path, checks_text(self.tag, self.rows))
        print("release check %s: %s (%s)" % (name, verdict, numbers), flush=True)
        if verdict == FAIL:
            stop("the release check %s failed: %s; the rule: %s (%s)" % (name, numbers, rule, self.path), self.dry_run)

    def run(self, name, command, cwd, judge):
        """Runs `command`, prints its output as it comes, and judges the output with `judge`
        (output, exit code) -> (numbers, rule, passed). Returns the output."""
        code, output = run_teed(command, cwd)
        numbers, rule, passed = judge(output, code)
        self.add(name, command_text(command, self.roots), numbers, rule, PASS if passed else FAIL)
        return output

    def summary(self):
        """The line of the notes (`{checks}`)."""
        return checks_summary(self.rows, os.path.basename(self.path))


def command_text(command, roots):
    """The text of `command` for the public checks file (D316: no user name, no local path): a
    program by its name ("python", "cargo"), a path inside a repository of `roots` ({name:
    folder}) relative to it, the folder of a repository by its name in angle brackets, any
    other absolute path by its file name."""
    def shown(argument, first):
        if not os.path.isabs(argument):
            return argument
        if first:
            return re.sub(r"\.exe$", "", os.path.basename(argument), flags=re.IGNORECASE).lower()
        full = os.path.normcase(os.path.realpath(argument))
        for name, root in roots.items():
            root = os.path.normcase(os.path.realpath(root))
            if full == root:
                return "<%s>" % name
            if full.startswith(root + os.sep):
                return os.path.relpath(full, root).replace("\\", "/")
        return os.path.basename(argument)
    return " ".join(shown(argument, index == 0) for index, argument in enumerate(command))


def run_teed(command, cwd=None):
    """Runs `command`, prints its output (stderr joined) as it comes, and returns its exit code
    and the output."""
    process = subprocess.Popen(command, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                               encoding="utf-8", errors="replace", env=ENVIRONMENT)
    lines = []
    for line in process.stdout:
        print(line, end="", flush=True)
        lines.append(line)
    return process.wait(), "".join(lines)


def checks_text(tag, rows):
    """The text of the checks file."""
    lines = ["THE RELEASE CHECKS OF %s" % tag, "",
             "Each check: its verdict (PASS, FAIL, NOT RUN, or RECORD for numbers with no rule), its command, its numbers",
             "and its pass rule. A check whose output has no numbers fails.", ""]
    for name, command, numbers, rule, verdict in rows:
        lines += ["== %s: %s" % (name, verdict), "command: %s" % command, "numbers: %s" % numbers, "rule: %s" % rule, ""]
    return "\n".join(lines)


def checks_summary(rows, name):
    """One line for the notes: the count of each verdict, the checks that did not run, the file."""
    counts = [(verdict, sum(1 for row in rows if row[4] == verdict)) for verdict in (PASS, FAIL, NOT_RUN)]
    text = ", ".join("%d %s" % (count, {PASS: "passed", FAIL: "FAILED", NOT_RUN: "not run"}[verdict]) for verdict, count in counts if count)
    not_run = [row[0] for row in rows if row[4] == NOT_RUN]
    if not_run:
        text += " (%s)" % "; ".join("%s: %s" % (row[0], row[2]) for row in rows if row[4] == NOT_RUN)
    return "the release checks: %s; their numbers and rules: %s" % (text or "none", name)


NO_NUMBERS = "no numbers: the output has no summary line"

# The names of `checks.py all` that a release needs by name: the version handshake against
# render-link and the self-tests of the release tools (the Architect's answer A5 to W604).
REQUIRED_CHECKS = ("mge handshake", "release", "build sets", "sets")
CHECKS_SUMMARY = re.compile(r"^checks \(\w+\): (\d+) passed.*$", re.MULTILINE)


def checks_numbers(output, code, listed):
    """Judges the output of `checks.py all --strict` by its summary line: (numbers, rule,
    passed). `listed` are the names of its list `all`."""
    rule = "failed = 0, not run = 0, skipped = 0, passed > 0, and these ran and passed: %s; exit 0" % ", ".join(REQUIRED_CHECKS)
    match = CHECKS_SUMMARY.search(output)
    if not match:
        return NO_NUMBERS, rule, False
    line = match.group(0)

    def named(pattern):
        found = re.search(pattern, line)
        return [name.strip() for name in found.group(1).split(",")] if found else []
    skipped = named(r"\d+ skipped \(not on this machine: ([^)]*)\)")
    not_run = named(r"\d+ NOT RUN \(--strict; not on this machine: ([^)]*)\)")
    failed = named(r"\d+ FAILED: ([^.]*)\.")
    passed = int(match.group(1))
    missing = [name for name in REQUIRED_CHECKS if name not in listed or name in skipped + not_run + failed]
    numbers = "passed %d, skipped %d, not run %d, failed %d" % (passed, len(skipped), len(not_run), len(failed))
    for label, names in (("skipped", skipped), ("not run", not_run), ("failed", failed), ("required and not passed", missing)):
        if names:
            numbers += "; %s: %s" % (label, ", ".join(names))
    return numbers, rule, code == 0 and passed > 0 and not (skipped or not_run or failed or missing)


DOCS_LINE = re.compile(r"^(.+?): exit (\d+), (\d+) warnings in our code, (\d+) other$", re.MULTILINE)


def docs_numbers(output, code):
    """Judges the output of `docs.py`: one line for each crate."""
    rule = "three crates (the plugin, the host crate, the helper), each exit 0 and 0 warnings in our code; exit 0"
    crates = DOCS_LINE.findall(output)
    if not crates:
        return NO_NUMBERS, rule, False
    numbers = "; ".join("%s: exit %s, %s warnings in our code, %s other" % crate for crate in crates)
    return numbers, rule, code == 0 and len(crates) == 3 and all(exit == "0" and ours == "0" for _, exit, ours, _ in crates)


CLIPPY_LINE = re.compile(r"^clippy: (\d+) warnings; (?:(\d+) lints above the baseline|none above the baseline)", re.MULTILINE)


def clippy_numbers(output, code, baseline_commit):
    """Judges the output of `clippy_baseline.py --check`; the last commit of the baseline file is
    a record, so that a stale baseline shows."""
    rule = "0 lints above tools/clippy.baseline; exit 0"
    match = CLIPPY_LINE.search(output)
    if not match:
        return NO_NUMBERS, rule, False
    above = int(match.group(2) or 0)
    numbers = "%s warnings, %d lints above the baseline; tools/clippy.baseline last changed in %s" % (match.group(1), above, baseline_commit)
    return numbers, rule, code == 0 and above == 0


TEST_IGNORED = re.compile(r"^test result: \w+\. \d+ passed; \d+ failed; (\d+) ignored", re.MULTILINE)


def test_numbers(output, code):
    """Judges the output of `cargo test`: the sums of its "test result" lines."""
    rule = "failed = 0, passed > 0; exit 0"
    results = TEST_RESULT.findall(output)
    if not results:
        return NO_NUMBERS, rule, False
    passed, failed = sum(int(p) for p, _ in results), sum(int(f) for _, f in results)
    ignored = sum(int(i) for i in TEST_IGNORED.findall(output))
    numbers = "passed %d, failed %d, ignored %d, in %d test binaries" % (passed, failed, ignored, len(results))
    return numbers, rule, code == 0 and failed == 0 and passed > 0


# The line of `cargo xtask dist` after its release check of the core files (render-link W609 9b).
CORE_FILES_LINE = re.compile(r"^The core files of the release: (\d+) with the build line of (.+?), equal to the repo's; numidium\.exe has the id$", re.MULTILINE)


def core_files_numbers(output, code, in_repo):
    """Judges the output of `cargo xtask dist` by its line of the core files: `in_repo` is the
    count of `assets/Data Files/shaders/core/*.wgsl` of the MGE XE tree."""
    rule = "the core files checked = the repo's core files (%d), > 0; exit 0" % in_repo
    match = CORE_FILES_LINE.search(output)
    if not match:
        return NO_NUMBERS, rule, False
    count = int(match.group(1))
    return "%d core files with the build line of %s" % (count, match.group(2)), rule, code == 0 and count == in_repo and count > 0


def gate_numbers(output, code):
    """Judges the output of the gate: in the result line of each stage, M > 0, and the equal
    pictures and the pictures within one brightness step (W704, the owner's D871) make that
    line's own M; and each adapter word is SAME. A line with no number of pictures within one
    step needs N = M. Returns (numbers, rule, passed, the result lines, the adapters)."""
    rule = ("in each stage, M > 0 and each of the M pictures is equal to its accepted one or within one brightness step "
            "(at most 1 of 255 in each color channel); each adapter word %s; exit 0" % ADAPTER_SAME)
    lines = GATE_RESULT.findall(output)
    adapters = adapters_of(output)
    counts = gate_counts(output)
    if not counts:
        return NO_NUMBERS if counts == [] else GATE_UNREADABLE, rule, False, lines, adapters
    words = sorted({word for word, _ in ADAPTER_LINE.findall(output)})
    numbers = "%s; adapter words: %s; %s" % (
        "; ".join("%d of %d%s" % (n, m, " (%d more within one brightness step)" % steps if steps else "") for n, m, steps in counts),
        ", ".join(words) or "none", " and ".join(adapters) or "no adapter")
    passed = code == 0 and all(n + steps == m and m > 0 for n, m, steps in counts) and adapter_problem(output) is None
    return numbers, rule, passed, lines, adapters


def gate_counts(output):
    """(N, M, the pictures within one brightness step) of each result line of the gate, one for
    each stage; the third is 0 in a line that does not name it. None when a line with a part of
    a result cannot be read in full: the check must not pass on half a line."""
    counts = []
    for line in output.splitlines():
        if not GATE_PART.search(line):
            continue
        match = GATE_LINE.search(line)
        if not match or (match.group(3) is None and GATE_STEP_WORD.search(line)):
            return None
        counts.append(tuple(int(number or 0) for number in match.groups()))
    return counts


def adapters_of(output):
    """The adapters of the gate's SAME lines, without the words after them ("as the accepted
    pictures"): the GPU, the backend and the driver of the evidence."""
    return sorted({re.sub(r", as the accepted pictures$", "", text) for word, text in ADAPTER_LINE.findall(output) if word == ADAPTER_SAME})


def build_id_numbers(folder, plugin_commit, mge_commit):
    """Judges the build ids of the binaries of the unpacked archive against the commits that the tag,
    MANIFEST.txt and the notes name: the HEADs of the two trees, or those of the earlier build with `--repack`."""
    rule = "each binary names the commit of its repository that the release names, one for each repository, no -dirty"
    ids, _ = part_ids(folder)
    _, problems = parts_problems(folder, plugin_commit, mge_commit)
    numbers = "%s; the release: nirender-plugin %s, render-link %s" % (ids_text(ids) or "no build id", plugin_commit, mge_commit)
    if problems:
        numbers += "; " + "; ".join(problems)
    return numbers, rule, not problems


MANIFEST_LINE = re.compile(r"^([0-9a-f]{64})  (\d+)  (.+)$", re.MULTILINE)


def manifest_differences(manifest, entries):
    """The differences between the text of MANIFEST.txt and the files of an unpacked archive
    (`file_digests`), MANIFEST.txt itself out: each (path, what)."""
    listed = {path: (int(size), digest) for digest, size, path in MANIFEST_LINE.findall(manifest)}
    found = {path: (size, digest) for path, size, digest in entries if path != "MANIFEST.txt"}
    return ([(path, "not in the archive") for path in sorted(listed) if path not in found]
            + [(path, "not in MANIFEST.txt") for path in sorted(found) if path not in listed]
            + [(path, "another size or SHA-256") for path in sorted(listed) if path in found and listed[path] != found[path]])


def packed_archive(mge, max_perf):
    """The archive that `cargo xtask dist` left in dist, and the version of MGE XE in its name."""
    kind = "" if max_perf else "-test"
    dist = os.path.join(mge, "dist")
    packed = [name for name in (os.listdir(dist) if os.path.isdir(dist) else []) if re.fullmatch(r"MGE-XE-G7-v[0-9.]+%s\.7z" % re.escape(kind), name)]
    if len(packed) != 1:
        raise SystemExit("one archive of this kind must be in dist, found: %s" % (packed or "none"))
    return os.path.join(dist, packed[0]), re.match(r"MGE-XE-G7-v([0-9.]+)", packed[0]).group(1)


def ids_text(ids):
    """The build ids {program: commit} in one line."""
    return ", ".join("%s %s" % item for item in sorted(ids.items()))


def full_commit(repo, commit):
    """The full hash of `commit` in `repo`, or None. A build id can have hex digits of the bytes after it (`same_commit`),
    so the end goes digit by digit."""
    for length in range(len(commit), SHORTEST_ID - 1, -1):
        found = subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", commit[:length] + "^{commit}"], capture_output=True, text=True)
        if found.returncode == 0:
            return found.stdout.strip()
    return None


def paths_that_need_a_build(changed_z):
    """The paths of a `git diff --name-only -z` output that a build of the programs can read."""
    return [path for path in changed_z.split("\0") if path and not NO_BUILD.search(path)]


def earlier_build(mge, folder):
    """For `--repack`: the full commits (nirender-plugin, MGE XE) that the programs of the unpacked archive `folder` name.
    Stops, a dry run too, when they are not one clean build of an ancestor of each HEAD, or when a path that a build can
    read changed since: then the programs are old, and no archive of them is a release."""
    named, problems = parts_problems(folder)
    commits = []
    for label, repo, commit in (("nirender-plugin", PLUGIN, named[0]), ("render-link", mge, named[1])):
        full = full_commit(repo, commit) if commit and not commit.endswith("-dirty") else None
        commits.append(full)
        if not full:
            problems.append("the commit %s of the programs is not in %s" % (commit, label))
        elif subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", full, "HEAD"]).returncode != 0:
            problems.append("the commit %s of the programs is not in the history of the HEAD of %s" % (commit, label))
        else:
            # --no-renames: a file that moved out of a source folder counts with its old path too.
            changed = paths_that_need_a_build(run(["git", "-C", repo, "diff", "--name-only", "--no-renames", "-z", full, "HEAD"], capture=True))
            if changed:
                problems.append("%s changed since %s in %d paths that a build can read: %s" % (label, commit, len(changed), ", ".join(changed[:10])))
    if problems:
        raise SystemExit("--repack cannot use the programs in dist, make a build: %s" % "; ".join(problems))
    return tuple(commits)


# The checks of a build that `--repack` takes from the checks file of that build. A test's name goes on with its compiler.
BUILD_CHECKS = ("docs.py", "clippy_baseline.py --check", "cargo test, the plugin", "cargo test, the host crate", "cargo test, the helper", "cargo xtask dist")
# The checks whose numbers start with the build ids, and so say which build a checks file is of.
IDS_CHECK, REPACK_CHECK = "the build ids of the archive", "the programs of an earlier build"
CHECK_ROW = re.compile(r"^== (.+): (PASS|FAIL|NOT RUN|RECORD)\ncommand: (.*)\nnumbers: (.*)\nrule: (.*)$", re.MULTILINE)


def build_rows(text, ids):
    """The passed checks of BUILD_CHECKS in the checks file `text`, as rows of a `CheckRecord`, and the names of those
    that it does not have. A file of other programs than `ids` (`ids_text`) has none."""
    rows = [(name, command, numbers, rule, verdict) for name, verdict, command, numbers, rule in CHECK_ROW.findall(text) if verdict == PASS]
    if not any(row[0] in (IDS_CHECK, REPACK_CHECK) and row[2].split("; ")[0] == ids for row in rows):
        rows = []
    found = {check: row for check in BUILD_CHECKS for row in rows if row[0] == check or row[0].startswith(check + " (")}
    return [found[check] for check in BUILD_CHECKS if check in found], [check for check in BUILD_CHECKS if check not in found]


def compiler_version(folder):
    """The `rustc --version` of a tree: the toolchain its rust-toolchain.toml pins."""
    return run(["rustc", "--version"], cwd=folder, capture=True).strip()


GATE_TOKEN = "{gate}"
GATE_RESULT = re.compile(r"\d+ of \d+ pictures equal to the accepted ones(?: \(\d+ more within one brightness step\))?(?: in \S+)?")
# `gate_counts`: a line that has a part of a result, the full line, and the words of the number
# of pictures within one brightness step (W704), which the tool prints only when it is not 0.
GATE_PART = re.compile(r"pictures equal to the accepted ones|\bmore within\b")
GATE_LINE = re.compile(r"\b(\d+) of (\d+) pictures equal to the accepted ones(?: \(([1-9]\d*) more within one brightness step\))?(?: in .+)?$")
GATE_STEP_WORD = re.compile(r"\bmore\b|\bbrightness\b")
GATE_UNREADABLE = "no numbers: a result line cannot be read in full"
# A gate result written by hand into the notes (with `--no-gate`) carries this mark, so that
# it does not read like the tool's.
BY_HAND = "run by hand"


def unpack(mge, asset):
    """Unpacks the archive into `<mge>/target/release-gate` (made anew) and returns that
    folder: the files that ship, for the manifest and for the gate."""
    folder = os.path.join(mge, "target", "release-gate")
    if os.path.isdir(folder):
        shutil.rmtree(folder)
    run([seven_zip(), "x", "-y", "-o" + folder, asset], capture=True)
    assert os.path.isfile(os.path.join(folder, "numidium.exe")), "the archive has no numidium.exe at its root"
    return folder


def gate_command(folder):
    """The command of the gate on the unpacked archive `folder`. The archive has no manifest, so it goes as --archive
    (W545): replay.py refuses a folder that is not a set under --mge-build."""
    return [sys.executable, "-I", os.path.join(HERE, "validate_retained.py"), "baseline", "--archive", folder]


def gate(folder, record):
    """Replays the captures of the baseline on the helper in the unpacked archive
    (`validate_retained.py baseline --archive <folder>`: the helper that ships, not the one
    in bin), one check of `record`. Returns the result lines ("N of M pictures equal to the
    accepted ones in ...", with "(K more within one brightness step)" before the folder when
    K is not 0) and the adapters of the pictures; a failed gate stops the release."""
    print("the gate on the helper of %s" % folder, flush=True)
    command = gate_command(folder)
    code, output = run_teed(command, PLUGIN)
    numbers, rule, passed, lines, adapters = gate_numbers(output, code)
    record.add("the capture gate", command_text(command, record.roots), numbers, rule, PASS if passed else FAIL)
    # The pictures are the evidence of one GPU and one driver: on another adapter a pass says
    # nothing about this machine's build, and a fail is not a finding.
    problem = adapter_problem(output)
    if problem:
        stop(problem, record.dry_run)
    return lines, adapters


def adapter_problem(output):
    """Why the gate's result is not the release's evidence, from the fixed word of the adapter
    line of `validate_retained.py baseline` (`ADAPTER_LINE`): the pictures are the evidence of
    one GPU and one driver, so a release needs the word SAME. OTHER (another adapter or
    driver), UNKNOWN (no adapter printed, or none recorded) and no word at all are problems.
    None when every adapter line says SAME."""
    words = ADAPTER_LINE.findall(output)
    if not words:
        return "the gate printed no adapter word (%s, %s or %s), so the release cannot know the GPU of its pictures" % (ADAPTER_SAME, ADAPTER_OTHER, ADAPTER_UNKNOWN)
    for word, text in words:
        if word != ADAPTER_SAME:
            return ("the gate's adapter is %s (%s), and a release needs %s; accept the baseline again on this machine "
                    "(validate_retained.py baseline --accept) before the release" % (word, text, ADAPTER_SAME))
    return None


def gate_text(lines, adapters):
    """The gate's result for the notes: the adapter of its pictures (the GPU, the backend and
    the driver), then its result lines without the local folders they end with ("in <path>")."""
    return "the capture gate on %s: %s" % (" and ".join(adapters) or "an adapter it did not name",
                                          "; ".join(re.sub(r" in \S+$", "", line) for line in lines))


SHA_TOKEN = "{sha256}"


def fill_tokens(notes, values):
    """The notes with each token (`{gate}`, `{sha256}`, `{checks}`) replaced by its value."""
    for token, value in values.items():
        notes = notes.replace(token, value)
    return notes


def notes_problems(notes, gated):
    """What is missing from the notes: the Tested block's parts, the token `{sha256}` for the
    archive's checksum, the token `{checks}` for the line of the release checks, and the token
    `{signature}` for the line of the signature."""
    problems = tested_block_problems(notes, gated)
    if SHA_TOKEN not in notes:
        problems.append("no %s token for the archive's SHA-256" % SHA_TOKEN)
    if CHECKS_TOKEN not in notes:
        problems.append("no %s token for the line of the release checks" % CHECKS_TOKEN)
    if SIGNATURE_TOKEN not in notes:
        problems.append("no %s token for the line of the signature" % SIGNATURE_TOKEN)
    if not gated and GATE_TOKEN in notes:
        problems.append("the token %s with --no-gate: write the gate's result by hand" % GATE_TOKEN)
    return problems


# The signature of a release (W604 part D, the owner's D662): the owner's ed25519 key, held by the Windows ssh-agent,
# signs the archive and its MANIFEST.txt with `ssh-keygen -Y sign`; tools/release-signers (the allowed signers format
# of ssh-keygen) names that key for `ssh-keygen -Y verify`. The tool never reads a private key: it names the key by
# its public file, and the agent signs. What is published names the key by its fingerprint only (D316).
SIGN_PRINCIPAL = "nirender-release"
SIGN_NAMESPACE = "nirender-release"
SIGNERS = os.path.join(HERE, "release-signers")
# The fingerprint of the release key in release-signers, as `ssh-keygen -l` gives it (the owner's key of D662): a change
# of the file's key fails the self-test until this changes too.
RELEASE_KEY_FINGERPRINT = "SHA256:hVqY/r/0Tq0Ww7czvry8g8FpYUnMSyt60+HLlwE9Qpc"
SIGNATURE_TOKEN = "{signature}"
# The programs of Windows' OpenSSH, by their paths: Git's ssh-keygen is first on PATH and does not use the Windows
# agent [I]. Without SSH_AUTH_SOCK they ask the Windows agent's own pipe (`agent_environment`).
SSH_KEYGEN = os.path.join(os.environ.get("SystemRoot", r"C:\Windows"), "System32", "OpenSSH", "ssh-keygen.exe")
WINDOWS_AGENT = r"\\.\pipe\openssh-ssh-agent"


def agent_environment(environment):
    """The environment of the calls that use the agent (ssh-add -L, ssh-keygen -Y sign): `environment` without
    SSH_AUTH_SOCK, so that Windows' OpenSSH asks the Windows agent (WINDOWS_AGENT), not a socket that a Git Bash shell
    set (verdict 756 5.1)."""
    return {key: value for key, value in environment.items() if key != "SSH_AUTH_SOCK"}


def public_key(text):
    """The one ed25519 public key of the text of a .pub file, as (type, blob), or None."""
    lines = [line for line in text.splitlines() if line.strip()]
    if len(lines) != 1:
        return None
    fields = lines[0].split()
    if len(fields) < 2 or fields[0] != "ssh-ed25519":
        return None
    try:
        base64.b64decode(fields[1], validate=True)
    except (binascii.Error, ValueError):
        return None
    return fields[0], fields[1]


def fingerprint(key):
    """The SHA256 fingerprint of a (type, blob) key, as `ssh-keygen -l` prints it."""
    return "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(key[1])).digest()).decode("ascii").rstrip("=")


def signer_keys(text, principal=SIGN_PRINCIPAL):
    """The keys (type, blob) of `principal` in the text of an allowed signers file: each line is "<principals>
    [options] <type> <blob> [comment]", the principals split by commas; a line that starts with '#' is a comment."""
    keys = []
    for line in text.splitlines():
        fields = line.split()
        if not fields or fields[0].startswith("#") or principal not in fields[0].split(","):
            continue
        for index in range(1, len(fields) - 1):
            if fields[index].startswith("ssh-"):
                keys.append((fields[index], fields[index + 1]))
                break
    return keys


def signers_line(key):
    """The line of an allowed signers file that names `key` for the release's principal and namespace."""
    return '%s namespaces="%s" %s %s' % (SIGN_PRINCIPAL, SIGN_NAMESPACE, key[0], key[1])


def sign_options_problem(sign_key, no_sign):
    """The stop line for the signing options, or None: a release names its key or says it is not signed."""
    if sign_key and no_sign:
        return "--sign-key and --no-sign together: name one"
    if not sign_key and not no_sign:
        return "no --sign-key (the public file of the release key) and no --no-sign: a release is signed, or says that it is not"
    return None


def sign_key_problems(pub_text, signers_text):
    """The key of the public file's text and what stops a signed release before its build: the file is not one ed25519
    key, or release-signers does not name that key for the principal. The lines name keys by fingerprint only."""
    key = public_key(pub_text)
    if key is None:
        return None, ["--sign-key does not name one ed25519 public key (a .pub file)"]
    allowed = signer_keys(signers_text)
    if key not in allowed:
        return key, ["tools/release-signers does not name the release key %s for %s (it names %s)" % (
            fingerprint(key), SIGN_PRINCIPAL, ", ".join(fingerprint(other) for other in allowed) or "no key")]
    return key, []


def agent_problem(key, listing, code):
    """The stop line when the Windows agent does not hold `key`, or None. `listing` and `code` are the output and the
    exit code of `ssh-add -L` (exit 1: no keys; exit 2: no agent). The line names the agent and the fingerprint."""
    held = code == 0 and any(line.split()[1:2] == [key[1]] for line in listing.splitlines())
    if held:
        return None
    return "the Windows ssh-agent (%s) does not hold the release key %s; load it: ssh-add <the private key file>" % (
        WINDOWS_AGENT, fingerprint(key))


def ssh_add_of(ssh_keygen):
    """The ssh-add.exe beside an ssh-keygen.exe."""
    return os.path.join(os.path.dirname(ssh_keygen), "ssh-add.exe")


def sign_file(ssh_keygen, key_file, path, environment):
    """Signs `path` into `<path>.sig` with `ssh-keygen -Y sign`, its input closed so that it can ask for nothing. With
    a public key file the agent signs; the self-test passes a private key file. Returns the exit code and the text."""
    if os.path.exists(path + ".sig"):
        os.remove(path + ".sig")
    result = subprocess.run([ssh_keygen, "-Y", "sign", "-n", SIGN_NAMESPACE, "-f", key_file, path], stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, env=environment)
    return result.returncode, result.stdout + result.stderr


def without_path(text, key_file):
    """ssh-keygen's text on one line, with the key file's path (in either slash form) as "<the key file>" (D316)."""
    for form in {key_file, key_file.replace("\\", "/"), key_file.replace("/", "\\"), os.path.abspath(key_file)}:
        text = text.replace(form, "<the key file>")
    return " ".join(text.split())


def verify_command(ssh_keygen, signers, path, principal=SIGN_PRINCIPAL, namespace=SIGN_NAMESPACE):
    """The command that checks `<path>.sig` against `signers`; `path` itself is its input."""
    return [ssh_keygen, "-Y", "verify", "-f", signers, "-I", principal, "-n", namespace, "-s", path + ".sig"]


def verify_file(command, path):
    """Runs a verify command with `path` as its input. Returns the exit code and the text."""
    with open(path, "rb") as source:
        result = subprocess.run(command, stdin=source, capture_output=True, env=ENVIRONMENT)
    return result.returncode, (result.stdout + result.stderr).decode("utf-8", "replace")


def good_signature(code, text):
    """Whether a verify passed: exit 0 and ssh-keygen's line for the namespace and the principal."""
    return code == 0 and ('Good "%s" signature for %s' % (SIGN_NAMESPACE, SIGN_PRINCIPAL)) in text


def signature_numbers(key, results):
    """The numbers, the rule and the pass of the check "the signatures": `results` are (file name, exit code, text)."""
    numbers = "the key %s; %s" % (fingerprint(key), "; ".join(
        "%s: %s" % (name, "good" if good_signature(code, text) else "NOT GOOD (exit %d: %s)" % (code, " ".join(text.split())[:200]))
        for name, code, text in results))
    rule = 'each file: exit 0 and "Good "%s" signature for %s" against tools/release-signers' % (SIGN_NAMESPACE, SIGN_PRINCIPAL)
    return numbers, rule, bool(results) and all(good_signature(code, text) for _, code, text in results)


def player_command(archive_name):
    """The command of the notes that checks a download, with the signers file saved beside it as release-signers, for
    cmd and Git Bash (its input from the file with '<')."""
    return 'ssh-keygen -Y verify -f release-signers -I %s -n %s -s "%s.sig" < "%s"' % (SIGN_PRINCIPAL, SIGN_NAMESPACE, archive_name, archive_name)


def player_command_powershell(archive_name):
    """The same command for Windows PowerShell, which refuses '<' (verdict 757 4.1): cmd runs it."""
    return "cmd /c '%s'" % player_command(archive_name)


def agent_check(ssh_keygen, key, dry_run):
    """Stops when the Windows agent does not hold `key` (`ssh-add -L`, SSH_AUTH_SOCK out). Before the build, and again
    right before the signatures: a key that left the agent in between would make ssh-keygen load the private file
    beside the .pub and ask for its passphrase on the console (verdict 757 4.2)."""
    listed = subprocess.run([ssh_add_of(ssh_keygen), "-L"], stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            env=agent_environment(ENVIRONMENT))
    problem = agent_problem(key, listed.stdout, listed.returncode)
    if problem:
        stop(problem, dry_run)


def signature_text(key, repo, tag, archive_name, reason=None):
    """The line of the notes (`{signature}`): the key by its fingerprint, its line of release-signers, where that file
    is at the tag, and the command that checks the download; or `reason` for a release that is not signed."""
    if key is None:
        return "not signed (%s)" % (reason or "a test build")
    return ("signed with the release key `%s` (principal `%s`): `<archive>.sig` and `MANIFEST.txt.sig`. To check the "
            "download, unzip the verify zip beside it. Its file `release-signers` has the line `%s` (the same line is "
            "https://github.com/%s/blob/%s/tools/release-signers), then run in cmd or Git Bash `%s`, or in "
            "PowerShell `%s`" % (fingerprint(key), SIGN_PRINCIPAL, signers_line(key), repo, tag, player_command(archive_name),
                                 player_command_powershell(archive_name)))


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for block in iter(lambda: source.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def checksum_line(digest, name):
    """One line in the format of `sha256sum`, which checks it: `sha256sum -c <file>`."""
    return "%s  %s\n" % (digest, name)


def file_digests(folder):
    """Each file under `folder`: its path from the folder with slashes, its size and its
    SHA-256, sorted by path."""
    entries = []
    for root, _, names in os.walk(folder):
        for name in names:
            path = os.path.join(root, name)
            entries.append((os.path.relpath(path, folder).replace("\\", "/"), os.path.getsize(path), sha256_of(path)))
    return sorted(entries)


def manifest_text(archive, provenance, entries):
    """The text of MANIFEST.txt: the archive's name, where its parts come from (`provenance`:
    a line of text), then one line for each file: its SHA-256, its size in bytes and its
    path from the root of the archive."""
    lines = ["THE FILES OF " + archive, "", provenance, "", "Each file: its SHA-256, its size in bytes, its path from the root of the archive.", ""]
    lines += ["%s  %d  %s" % (digest, size, path) for path, size, digest in entries]
    return "\n".join(lines) + "\n"


def short_of(repo, commit):
    """The short hash of `commit` of `repo`."""
    return run(["git", "-C", repo, "rev-parse", "--short", commit], capture=True).strip()


def provenance(folder, mge, plugin_tag):
    """The commits that the binaries of the unpacked archive `folder` name (their build ids) and
    the compiler of the MGE XE tree, in one line. The release check of the build ids proved them
    the commits that the release names."""
    ids, _ = part_ids(folder)
    return "MGE XE G7 at %s; nirender at %s (the tag %s); built with %s." % (
        ids.get("numidium", "unknown"), ids.get("nirender", "unknown"), plugin_tag, compiler_version(mge))


def write_text(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        out.write(text)


def verify_zip_of(asset):
    """The path of the verify zip of an archive: beside it, with its name."""
    return os.path.splitext(asset)[0] + "-verify.zip"


def write_verify_zip(path, files):
    """Packs the files that check a download into one zip, each at its root by its name."""
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as out:
        for source in files:
            out.write(source, os.path.basename(source))


def add_to_archive(asset, additions, stage):
    """Puts each (source, path) of `additions` into the archive at `path` from its root: the
    files go into `stage`, a folder laid out as the archive, and 7-Zip adds its entries."""
    if os.path.isdir(stage):
        shutil.rmtree(stage)
    for source, path in additions:
        os.makedirs(os.path.dirname(os.path.join(stage, path)) or stage, exist_ok=True)
        shutil.copy2(source, os.path.join(stage, path))
    tops = sorted({path.split("/")[0] for _, path in additions})
    run([seven_zip(), "a", "-t7z", "-mx=9", asset] + tops, cwd=stage)
    for source, path in additions:
        print("added %s as %s" % (source, path))


RUN_FOLDER = re.compile(r"\b\d{8}-\d{6}-[A-Za-z0-9][A-Za-z0-9-]*")


def tested_block_problems(notes, gated):
    """What is missing from the Tested block of the notes (`tools/notes-template.md`): the
    heading, the gate's result (the token `{gate}` for the gate to fill, or its result line
    when `gated` is false and the gate ran by hand), and the run folder of the live checks
    (`YYYYmmdd-HHMMSS-label`, as `results` of this repository names them). Empty when all
    are there."""
    problems = []
    match = re.search(r"^#+ Tested\s*$", notes, re.MULTILINE)
    block = notes[match.end():] if match else ""
    if not match:
        problems.append("no 'Tested' heading")
    if gated and GATE_TOKEN not in block:
        problems.append("no %s token for the gate's result" % GATE_TOKEN)
    if not gated and not (GATE_RESULT.search(block) and BY_HAND in block):
        problems.append("no result line of the gate marked (%s): N of M pictures equal to the accepted ones [(K more within one brightness step)]" % BY_HAND)
    if not RUN_FOLDER.search(block):
        problems.append("no run folder of the live checks (YYYYmmdd-HHMMSS-label)")
    return problems


def render_link_tag(plugin_tag):
    """The tag of the MGE XE repository for a release: `nirender-v<plugin version>`, so that
    the commit of MGE XE that an archive was built from is named there too (its own tags,
    v<MGE XE version>, mark MGE XE's versions, not the releases)."""
    return "nirender-" + plugin_tag


def seven_zip():
    usual = r"C:\Program Files\7-Zip\7z.exe"
    return usual if os.path.isfile(usual) else "7z"


def sources_text(mge_url, mge_commit, plugin_url, plugin_tag, plugin_commit, sources):
    """The first part of LICENSES_FILE: each part of the archive, its license and its source at its
    commit. `sources` is a list of (name, url, commit) for the parts added from outside the
    two repositories."""
    lines = [
        "THE SOURCES OF THIS ARCHIVE",
        "",
        "Each part of the archive, its license, and its complete source at the commit it was",
        "built from. The license texts follow: the GNU General Public License, version 2, then",
        "those of other parts, then those of the crates inside the programs.",
        "",
        "MGE XE G7 (d3d8.dll, dinput8.dll, MGEXEgui.exe, the MGE XE part of numidium.exe, the",
        "shaders, textures, meshes, the esp and the MGE XE Options mod): GNU General Public",
        "License, version 2.",
        "  %s at %s" % (mge_url, mge_commit),
        "",
        "nirender (Data Files/MWSE/lib/akulakhan.dll, Data Files/MWSE/mods/nirender, the host",
        "crate of numidium.exe): GNU General Public License, version 2.",
        "  %s at %s (the tag %s)" % (plugin_url, plugin_commit, plugin_tag),
        "",
    ]
    for name, url, commit in sources:
        lines += ["%s: the license is in its repository, and below when it is another one." % name, "  %s at %s" % (url, commit), ""]
    lines += [
        "The crates inside numidium.exe, MGEXEgui.exe, d3d8.dll and dinput8.dll: see the",
        "third-party notices at the end.",
        "",
    ]
    return "\n".join(lines)


def functional_additions(additions):
    """The additions that a player needs, and the license texts among the others: `additions` without the files of
    NOT_FUNCTIONAL and without the license texts, which LICENSES_FILE takes in."""
    kept, licenses = [], []
    for source, path in additions:
        if MWSE_PACKAGE.search(path):
            kept.append((source, path))
        elif NOT_FUNCTIONAL.search(path):
            continue
        elif LICENSE_TEXT.search(path):
            licenses.append((source, path))
        else:
            # A file with a name of no list stays, and the check of the archive names it.
            kept.append((source, path))
    return kept, licenses


def license_additions(mge, plugin_url, plugin_tag, commits, sources, licenses, stage):
    """Writes LICENSES_FILE into `stage`: the sources, the GNU General Public License, the texts of `licenses` and the
    notices of the crates. `commits` are those of nirender-plugin and MGE XE. Returns it as a (source, path) pair in a list."""
    os.makedirs(stage, exist_ok=True)
    mge_url = run(["git", "-C", mge, "remote", "get-url", "origin"], capture=True).strip()
    plugin_commit, mge_commit = commits
    gpl = os.path.join(mge, "license.txt")
    assert os.path.isfile(gpl), "the MGE XE repository has no license.txt"
    notices = os.path.join(stage, "THIRD-PARTY-NOTICES.txt")
    run([sys.executable, "-I", os.path.join(HERE, "third_party_notices.py"), "--mge", mge, "--out", notices])
    parts = [sources_text(mge_url, mge_commit, plugin_url, plugin_tag, plugin_commit, sources)]
    for name, path in [("GNU GENERAL PUBLIC LICENSE, VERSION 2", gpl)] + [(path, source) for source, path in licenses] + [("THIRD-PARTY NOTICES", notices)]:
        with open(path, encoding="utf-8", errors="replace") as text:
            parts.append("%s\n%s\n\n%s" % ("=" * 80, name, text.read().strip() + "\n"))
    target = os.path.join(stage, LICENSES_FILE)
    write_text(target, "\n".join(parts))
    return [(target, LICENSES_FILE)]


def extra_files(paths):
    """The files of the archive that no player needs: what NOT_FUNCTIONAL names, and what is beside Data Files and not
    in ROOT_FILES."""
    return sorted(path for path in paths if not MWSE_PACKAGE.search(path)
                  and (NOT_FUNCTIONAL.search(path) or not path.startswith("Data Files/") and path not in ROOT_FILES))


def test_functional_additions():
    """Only what the game needs goes into the archive, and a license text goes into the one file for them."""
    mwse = ["MWSE.dll", "lua51.dll", "CSSE.dll", "Morrowind.pdb", "mwedit/customfunctions.dat", "Data Files/MWSE/.vscode/launch.json",
            "Data Files/MWSE/config/readme.txt", "Data Files/MWSE/mods/readme.txt", "Data Files/MWSE/core/meta/lib/tes3.lua",
            "Data Files/MWSE/core/core tests/main.lua", "Data Files/MWSE/core/csse/environment.lua", "Data Files/Textures/mwse/Pelagiad License.txt"]
    others = ["Water Volumes Readme.md", "Water Volumes COPYING-GPL-2.0.txt", "Water Volumes LICENSE.txt", "Data Files/MWSE/mods/waterVolumes/README.md", "notes.txt"]
    kept, licenses = functional_additions([("x", path) for path in mwse + others])
    assert [path for _, path in kept] == mwse + ["notes.txt"], kept
    assert [path for _, path in licenses] == ["Water Volumes LICENSE.txt"], licenses
    assert extra_files([path for _, path in kept] + [LICENSES_FILE, "numidium.exe"]) == ["notes.txt"]
    assert extra_files(["MANIFEST.txt", "Numidium docs/README.md", "Data Files/shaders/core/README.txt", "d3d8.dll"]) == [
        "Data Files/shaders/core/README.txt", "MANIFEST.txt", "Numidium docs/README.md"]


# The parts that the packing takes from outside the two repositories (the owner's D1372 point 8, W328): the MWSE.dll of
# a sealed set (--set), and True Water from water-volumes-plugin at a commit (--true-water). Each writes its own line
# of SOURCES.txt from its commit, so no --add and no --source by hand.
TRUE_WATER_NAME = "True Water"
# The repository beside the main checkout (as deploy_rest.MWSE_REPO), so that a run from a worktree finds it; the key
# "water_volumes_repo" of local.json changes it.
TRUE_WATER_REPO = local("water_volumes_repo", os.path.join(os.path.dirname(main_checkout() or REPO), "water-volumes-plugin"))
# The mod folder of the repository. Its folders are those of Data Files.
TRUE_WATER_MOD = "Water Volumes"
# The DLL that the CMake build writes into the mod folder (CMakeLists.txt, RUNTIME_OUTPUT_DIRECTORY_RELEASE); git does
# not track it.
TRUE_WATER_DLL = "MWSE/lib/watervolumes.dll"
TRUE_WATER_PRESET = "win32-release"
# The docs at the top of the mod folder go to the archive's root, with names that are unique in the game folder (as in
# v0.6.0): a bare README.md in Data Files would collide with other mods.
TRUE_WATER_DOCS = {"README.md": "Water Volumes Readme.md", "GUIDE-construction-set.md": "Water Volumes Construction Set Guide.md",
                   "LICENSE": "Water Volumes LICENSE.txt", "COPYING-GPL-2.0.txt": "Water Volumes COPYING-GPL-2.0.txt"}
# The MWSE tree that the build reads (its headers and the lua51.lib of its LuaJIT): the submodule of the main checkout.
# The detached worktree has no submodule, so the build names this one, and it must be at the commit's pin.
TRUE_WATER_MWSE = "deps/mwse-upstream"
TRUE_WATER_LUA51 = "deps/rubic0n/src/lua51.lib"
# The CMake of Visual Studio, when none is on the PATH.
VS_CMAKE = r"C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe"


def outside_part_problems(set_folder, no_mwse, true_water, no_true_water):
    """What is wrong with the options of the parts from outside the two repositories: each is named, or left out on
    purpose (--no-mwse, --no-true-water), and not both."""
    problems = []
    for name, given, left_out, option, without in (("the MWSE.dll", set_folder, no_mwse, "--set <sealed set>", "--no-mwse"),
                                                   (TRUE_WATER_NAME, true_water, no_true_water, "--true-water <commit>", "--no-true-water")):
        if given and left_out:
            problems.append("%s and %s together" % (option.split()[0], without))
        elif not given and not left_out:
            problems.append("name %s of the archive with %s, or give %s for an archive without it" % (name, option, without))
    return problems


def duplicate_paths(additions):
    """The archive paths that two additions name, in lower case (the game folder is not case-sensitive)."""
    seen, twice = set(), set()
    for _, path in additions:
        key = path.lower()
        (twice if key in seen else seen).add(key)
    return sorted(twice)


def on_origin(branches):
    """True when the output of `git branch -r --contains <commit>` names a branch of origin: SOURCES.txt offers the
    source at that commit, so it must be on GitHub."""
    return any(line.strip().startswith("origin/") for line in branches.splitlines())


def set_mwse(manifest):
    """(the MWSE commit, None) of a sealed set's manifest, or (None, the problem)."""
    commit = manifest.get("commits", {}).get("mwse", {}).get("commit")
    if "MWSE.dll" not in manifest.get("files", {}):
        return None, "the set %s has no MWSE.dll" % manifest.get("name")
    if not commit:
        return None, "the manifest of the set %s names no MWSE commit" % manifest.get("name")
    return commit, None


def true_water_paths(tracked):
    """(path in the mod folder, path in the archive) for each tracked file of the mod folder (`tracked`: paths below
    it) and for the DLL of the build: the docs of TRUE_WATER_DOCS to the root, the rest below Data Files."""
    pairs = [(path, TRUE_WATER_DOCS.get(path, "Data Files/" + path)) for path in sorted(tracked)]
    return pairs + [(TRUE_WATER_DLL, "Data Files/" + TRUE_WATER_DLL)]


def slot_tool():
    import sets
    return sets.slot_tool()


def check_build_slot(load_slot=slot_tool):
    """The build slot, before the True Water build (verdict 1206 R1): the slot hook sees release.py's command line, not
    the CMake build that it starts. It is a plain build, so it asks the slot tool's "build" rule (a place of this
    session, or a free one), as the hook does for a compile; slot.refuse_build_tool asks the "replay" rule, which needs
    the whole build side. A slot tool that does not load or does not answer refuses the build, and so does a refusal."""
    try:
        slot = load_slot()
        found = slot.refusal("build", slot.session_id()) if slot.enforcing() else None
    except Exception as error:  # noqa: BLE001 - no slot check, no build
        raise SystemExit("the slot check did not answer, and the True Water build does not start: %s" % error) from None
    if found is not None:
        raise SystemExit("Refused by the slot check: release.py's True Water build: %s\n%s" % (found.text, slot.help_for(found)))


def mwse_from_set(folder, stage, dry_run=False):
    """The MWSE.dll of the sealed set `folder`, copied into `stage`: its addition, and its line of SOURCES.txt as
    (name, url, commit). The sets are on E:, so the E: gate comes first (D297)."""
    import sets
    from deploy_rest import MWSE_REPO
    passed, line = sets.e_gate()
    if not passed:
        raise SystemExit("--set: the E: gate says no: %s" % line)
    try:
        manifest = sets.verify(folder)
    except sets.SetError as error:
        raise SystemExit("--set: %s" % error) from None
    commit, problem = set_mwse(manifest)
    if problem:
        raise SystemExit("--set: " + problem)
    os.makedirs(stage, exist_ok=True)
    copy = os.path.join(stage, "MWSE.dll")
    shutil.copy2(os.path.join(folder, "MWSE.dll"), copy)
    if sets.md5_of(copy) != manifest["files"]["MWSE.dll"].get("md5"):
        raise SystemExit("--set: the copy of MWSE.dll does not have the md5 of the set's manifest")
    if not on_origin(run(["git", "-C", MWSE_REPO, "branch", "-r", "--contains", commit], capture=True)):
        stop("--set: the MWSE commit %s of the set is on no branch of origin in %s: SOURCES.txt cannot offer its source" % (commit, MWSE_REPO), dry_run)
    url = run(["git", "-C", MWSE_REPO, "remote", "get-url", "origin"], capture=True).strip()
    print("the MWSE.dll of the set %s, MWSE at %s" % (manifest.get("name"), commit))
    return (copy, "MWSE.dll"), ("MWSE.dll", url, commit)


def true_water_from(commit, stage, dry_run=False, load_slot=slot_tool):
    """True Water at `commit` of water-volumes-plugin: the tracked files of its mod folder and the DLL of a build at
    that commit, in a detached worktree below `stage` that goes after the build, also after a failure (verdict 1206
    R1). Returns the additions and the line of SOURCES.txt as (name, url, commit)."""
    repo = TRUE_WATER_REPO
    if not os.path.isdir(os.path.join(repo, ".git")):
        raise SystemExit("--true-water: no repository at %s" % repo)
    full = run(["git", "-C", repo, "rev-parse", "--verify", commit + "^{commit}"], capture=True).strip()
    if not on_origin(run(["git", "-C", repo, "branch", "-r", "--contains", full], capture=True)):
        stop("--true-water: the commit %s is on no branch of origin: SOURCES.txt cannot offer its source" % full, dry_run)
    url = run(["git", "-C", repo, "remote", "get-url", "origin"], capture=True).strip()
    prefix = TRUE_WATER_MOD + "/"
    tracked = [path[len(prefix):] for path in run(["git", "-C", repo, "ls-tree", "-r", "--name-only", full, "--", TRUE_WATER_MOD], capture=True).splitlines()]
    if not tracked or TRUE_WATER_DLL in tracked:
        raise SystemExit("--true-water: the commit %s has %s" % (full, "no mod folder %s" % TRUE_WATER_MOD if not tracked else "the DLL tracked"))
    # The build reads the MWSE tree of the main checkout: it must be at the commit's pin, with its LuaJIT built.
    pin = run(["git", "-C", repo, "ls-tree", full, TRUE_WATER_MWSE], capture=True).split()
    mwse_root = os.path.join(repo, *TRUE_WATER_MWSE.split("/"))
    have = run(["git", "-C", mwse_root, "rev-parse", "HEAD"], capture=True).strip()
    if len(pin) < 3 or pin[2] != have:
        raise SystemExit("--true-water: %s of %s is at %s, and the commit %s pins %s" % (TRUE_WATER_MWSE, repo, have, full, pin[2] if len(pin) > 2 else "nothing"))
    if not os.path.isfile(os.path.join(mwse_root, *TRUE_WATER_LUA51.split("/"))):
        raise SystemExit("--true-water: %s has no %s: build its LuaJIT first" % (mwse_root, TRUE_WATER_LUA51))
    cmake = shutil.which("cmake") or VS_CMAKE
    if not os.path.isfile(cmake):
        raise SystemExit("--true-water: no CMake on the PATH or at %s" % VS_CMAKE)
    check_build_slot(load_slot)
    if os.path.isdir(stage):
        shutil.rmtree(stage)
    run(["git", "-C", repo, "worktree", "prune"])
    tree = os.path.join(stage, "tree")
    run(["git", "-C", repo, "worktree", "add", "--detach", tree, full])
    try:
        run([cmake, "--preset", TRUE_WATER_PRESET, "-DMWSE_ROOT=" + mwse_root], cwd=tree)
        run([cmake, "--build", "--preset", TRUE_WATER_PRESET, "--target", "watervolumes"], cwd=tree)
        additions = []
        for inside, path in true_water_paths(tracked):
            source = os.path.join(tree, TRUE_WATER_MOD, *inside.split("/"))
            copy = os.path.join(stage, "files", *inside.split("/"))
            os.makedirs(os.path.dirname(copy), exist_ok=True)
            shutil.copy2(source, copy)
            additions.append((copy, path))
    finally:
        removed = subprocess.run(["git", "-C", repo, "worktree", "remove", "--force", tree], env=ENVIRONMENT)
        if removed.returncode != 0:
            print("the worktree %s of the True Water build was not removed (%d): run git -C \"%s\" worktree remove --force \"%s\"" % (tree, removed.returncode, repo, tree))
    print("True Water at %s: %d files" % (full, len(additions)))
    return additions, (TRUE_WATER_NAME, url, full)


def test_outside_parts():
    """W328: the options of the parts from outside, the paths of True Water, a set's MWSE commit, and the slot check."""
    assert outside_part_problems("E:/s", False, "208499f", False) == []
    assert outside_part_problems(None, True, None, True) == []
    assert outside_part_problems(None, False, None, False) == [
        "name the MWSE.dll of the archive with --set <sealed set>, or give --no-mwse for an archive without it",
        "name True Water of the archive with --true-water <commit>, or give --no-true-water for an archive without it"]
    assert outside_part_problems("E:/s", True, "208499f", True) == ["--set and --no-mwse together", "--true-water and --no-true-water together"]
    assert duplicate_paths([("a", "MWSE.dll"), ("b", "Data Files/x"), ("c", "mwse.dll")]) == ["mwse.dll"]
    assert duplicate_paths([("a", "MWSE.dll"), ("b", "Data Files/x")]) == []
    assert on_origin("  origin/master\n  upstream/main\n") and not on_origin("  upstream/main\n") and not on_origin("")
    assert set_mwse({"name": "s", "files": {"MWSE.dll": {}}, "commits": {"mwse": {"commit": "39bd507b"}}}) == ("39bd507b", None)
    assert set_mwse({"name": "s", "files": {}, "commits": {"mwse": {"commit": "39bd507b"}}}) == (None, "the set s has no MWSE.dll")
    assert set_mwse({"name": "s", "files": {"MWSE.dll": {}}, "commits": {}})[1] == "the manifest of the set s names no MWSE commit"
    # The layout of v0.6.0: the four docs at the root under their unique names, the rest and the DLL in Data Files.
    pairs = true_water_paths(["meshes/wv/a.nif", "README.md", "Water Volumes Kit.esm", "LICENSE", "MWSE/mods/waterVolumes/main.lua"])
    assert pairs == [("LICENSE", "Water Volumes LICENSE.txt"), ("MWSE/mods/waterVolumes/main.lua", "Data Files/MWSE/mods/waterVolumes/main.lua"),
                     ("README.md", "Water Volumes Readme.md"), ("Water Volumes Kit.esm", "Data Files/Water Volumes Kit.esm"),
                     ("meshes/wv/a.nif", "Data Files/meshes/wv/a.nif"), (TRUE_WATER_DLL, "Data Files/MWSE/lib/watervolumes.dll")], pairs

    # R1: no slot tool, no build; the slot tool's refusal stops the build; a slot tool that allows it lets it go on.
    def broken():
        raise ImportError("no slot.py")

    class Refusal:
        text = "the build slot is held by Bob"

    class Slot:
        def __init__(self, found, enforced=True, fault=None):
            self.found, self.enforced, self.fault, self.asked = found, enforced, fault, []

        def enforcing(self):
            return self.enforced

        def session_id(self):
            return "s1"

        def refusal(self, kind, session):
            self.asked.append((kind, session))
            if self.fault:
                raise self.fault
            return self.found

        def help_for(self, found):
            return "wait for the slot"

    for load, wanted in ((broken, "the slot check did not answer, and the True Water build does not start: no slot.py"),
                         (lambda: Slot(None, fault=ValueError("corrupt state")), "the slot check did not answer, and the True Water build does not start: corrupt state"),
                         (lambda: Slot(Refusal()), "Refused by the slot check: release.py's True Water build: the build slot is held by Bob\nwait for the slot")):
        try:
            check_build_slot(load)
        except SystemExit as stop_:
            assert str(stop_) == wanted, stop_
        else:
            raise AssertionError("the slot check let the build go on: %s" % wanted)
    # The plain build rule, not the replay rule (one place, not the whole build side).
    allowed = Slot(None)
    check_build_slot(lambda: allowed)
    assert allowed.asked == [("build", "s1")], allowed.asked
    off = Slot(Refusal(), enforced=False)
    check_build_slot(lambda: off)
    assert off.asked == [], off.asked
    # The parts of --set and --true-water get their lines.
    parts = [("MWSE.dll", "https://github.com/o/MWSE", "39bd507b"), (TRUE_WATER_NAME, "https://github.com/o/wv", "208499f")]
    text = sources_text("u", "m", "p", "v1", "c", parts)
    assert "MWSE.dll: the license is in its repository, and below when it is another one.\n  https://github.com/o/MWSE at 39bd507b\n" in text, text
    assert "True Water: the license" in text, text


def gate_steps_self_test(head, adapter):
    """W704: the gate's pictures within one brightness step. Each stage must make its own M, a line with no such number
    needs N = M, and a part of the number that cannot be read in full fails with exit code 0 too. `head` is a passing
    output with the result line 2 of 2."""
    def judged(*results):
        numbers, rule, passed, lines, _adapters = gate_numbers(head + "".join("  ok   %s\n" % result for result in results), 0)
        assert rule == ("in each stage, M > 0 and each of the M pictures is equal to its accepted one or within one brightness step "
                        "(at most 1 of 255 in each color channel); each adapter word SAME; exit 0"), rule
        return passed, numbers, lines

    ones = " pictures equal to the accepted ones"
    step = " (%s more within one brightness step)"
    passed, numbers, lines = judged("227 of 234" + ones + step % 7 + " in C:\\now", "hook fixtures: 206 of 206" + ones + " in C:\\now\\hooks")
    assert passed and numbers == "2 of 2; 227 of 234 (7 more within one brightness step); 206 of 206; adapter words: SAME; %s" % adapter, numbers
    assert gate_text(lines[1:], [adapter]) == "the capture gate on %s: 227 of 234%s%s; 206 of 206%s" % (adapter, ones, step % 7, ones)
    assert judged("0 of 3" + ones + step % 3 + " in a folder with spaces")[0], "each picture within one step"
    # Each one fails with exit code 0: a sum that is not M, also when another stage has one too many; an old line whose
    # N is not M; and no picture.
    for results in (("226 of 234" + ones + step % 7,), ("228 of 234" + ones + step % 7,), ("234 of 234" + ones + step % 7,),
                    ("3 of 4" + ones + step % 2, "3 of 4" + ones), ("3 of 4" + ones, "5 of 4" + ones), ("227 of 234" + ones + " in a",), ("0 of 0" + ones,)):
        passed, numbers, _lines = judged(*results)
        assert not passed and not numbers.startswith("no numbers"), (results, numbers)
    # A line that cannot be read in full, with N = M, so that only the reading can fail it.
    for result in ("4 of 4" + ones + step % "", "4 of 4" + ones + step % "x", "4 of 4" + ones + step % 0, "4 of 4" + ones + step % "-1",
                   "4 of 4" + ones + " (1 more", "4 of 4" + ones + " (1 more within one brightness step", "4 of 4" + ones + " 1 more within one brightness step",
                   "4 of 4" + ones + " in a" + step % 1, "4 of 4" + ones + "\n" + step % 1, "4" + ones, "x of 4" + ones, "4 of " + ones):
        assert judged("3 of 3" + ones, result)[:2] == (False, GATE_UNREADABLE), result


def release_checks_self_test(gate_output, nvidia, amd):
    """The readers and the rules of the release checks (W604): for each, a passing output, a
    failing one, and one with no summary line, which fails."""
    listed = ["readme", "mge handshake", "release", "build sets", "sets"]
    good = "== a line\nchecks (all): 61 passed\n"
    assert checks_numbers(good, 0, listed)[0::2] == ("passed 61, skipped 0, not run 0, failed 0", True)
    assert not checks_numbers(good, 1, listed)[2], "a summary of passes with exit code 1"
    failed = "checks (all): 59 passed, 2 FAILED: readme, sets. Fix the drift, or commit with --no-verify.\n"
    numbers, _, passed = checks_numbers(failed, 1, listed)
    assert not passed and numbers == "passed 59, skipped 0, not run 0, failed 2; failed: readme, sets; required and not passed: sets", numbers
    not_run = "checks (all): 60 passed, 1 NOT RUN (--strict; not on this machine: mge handshake)\n"
    assert checks_numbers(not_run, 5, listed)[0].endswith("not run: mge handshake; required and not passed: mge handshake")
    assert not checks_numbers(not_run, 5, listed)[2]
    # A required check that the list no longer has fails, although every check passed.
    assert not checks_numbers(good, 0, ["readme", "release", "build sets", "sets"])[2]
    assert checks_numbers("== the check 'x' failed\n", 1, listed)[0::2] == (NO_NUMBERS, False)

    docs = "the plugin (akulakhan): exit 0, 0 warnings in our code, 0 other\nthe host crate (nirender_wgpu): exit 0, 0 warnings in our code, 0 other\nthe helper (numidium): exit 0, 0 warnings in our code, 2 other\n"
    assert docs_numbers(docs, 0)[2]
    assert not docs_numbers(docs.replace("exit 0, 0 warnings in our code, 2", "exit 0, 1 warnings in our code, 2"), 0)[2]
    assert not docs_numbers(docs.split("\n", 1)[1], 0)[2], "two crates"
    assert not docs_numbers(docs, 1)[2]
    assert docs_numbers("wrote docs.html\n", 0)[0::2] == (NO_NUMBERS, False)

    assert clippy_numbers("clippy: 317 warnings; none above the baseline\n", 0, "abc1234 2026-11-20") == (
        "317 warnings, 0 lints above the baseline; tools/clippy.baseline last changed in abc1234 2026-11-20", "0 lints above tools/clippy.baseline; exit 0", True)
    assert not clippy_numbers("clippy: 320 warnings; 2 lints above the baseline\n", 1, "x")[2]
    assert clippy_numbers("clippy: render-link does not compile\n", 1, "x")[0::2] == (NO_NUMBERS, False)

    tests = "test result: ok. 520 passed; 0 failed; 18 ignored; 0 measured; 0 filtered out\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n"
    assert test_numbers(tests, 0)[0::2] == ("passed 521, failed 0, ignored 18, in 2 test binaries", True)
    assert not test_numbers(tests.replace("1 passed; 0 failed", "0 passed; 1 failed"), 101)[2]
    assert not test_numbers("test result: ok. 0 passed; 0 failed; 0 ignored\n", 0)[2], "no test ran"
    assert test_numbers("error: could not compile\n", 101)[0::2] == (NO_NUMBERS, False)

    core = "The core files of the release: 12 with the build line of numidium v0.21.0 abc1234, equal to the repo's; numidium.exe has the id\n"
    assert core_files_numbers(core, 0, 12)[0::2] == ("12 core files with the build line of numidium v0.21.0 abc1234", True)
    assert not core_files_numbers(core, 0, 13)[2]
    assert core_files_numbers("Packed dist\\x.7z\n", 0, 12)[0::2] == (NO_NUMBERS, False)

    gate_lines = gate_output(nvidia, nvidia) + "  ok   206 of 206 pictures equal to the accepted ones in b\n"
    numbers, _, passed, lines, adapters = gate_numbers(gate_lines, 0)
    assert passed and numbers == "2 of 2; 206 of 206; adapter words: SAME; %s" % nvidia and len(lines) == 2 and adapters == [nvidia], numbers
    assert not gate_numbers(gate_lines.replace("206 of 206", "205 of 206"), 1)[2]
    assert not gate_numbers(gate_output(nvidia, amd), 0)[2], "an adapter that is not SAME"
    assert not gate_numbers(gate_output(nvidia, nvidia).replace("2 of 2", "0 of 0"), 0)[2], "no picture"
    assert gate_numbers("the gate ended\n", 1)[:3:2] == (NO_NUMBERS, False)
    gate_steps_self_test(gate_output(nvidia, nvidia), nvidia)

    # The commands of the public checks file name no user and no local path (D316; verdict 738, 4.1): the commands of
    # a release as main makes them, with this machine's real folders.
    mge = os.path.join(os.path.dirname(PLUGIN), "MGE-XE-G7-render-link")
    roots = {"nirender-plugin": PLUGIN, "render-link": mge}
    cargo = os.path.join(os.path.expanduser("~"), ".cargo", "bin", "cargo.EXE")
    commands = [[sys.executable, "-I", os.path.join(HERE, "checks.py"), "all", "--strict"],
                [sys.executable, "-I", os.path.join(HERE, "docs.py"), "--mge", mge],
                [sys.executable, "-I", os.path.join(HERE, "clippy_baseline.py"), "--check", "--mge", mge],
                ["cargo", "test", "-p", "mgeHost64"], [cargo, "xtask", "dist", "--max-perf"],
                gate_command(os.path.join(mge, "target", "release-gate"))]
    texts = [command_text(command, roots) for command in commands]
    assert texts == ["python -I tools/checks.py all --strict", "python -I tools/docs.py --mge <render-link>",
                     "python -I tools/clippy_baseline.py --check --mge <render-link>", "cargo test -p mgeHost64",
                     "cargo xtask dist --max-perf", "python -I tools/validate_retained.py baseline --archive target/release-gate"], texts
    assert command_text(["git", os.path.join(os.path.expanduser("~"), "elsewhere", "x.txt")], roots) == "git x.txt"
    public = checks_text("v1", [("check %d" % index, text, "n", "r", PASS) for index, text in enumerate(texts)])
    assert os.path.expanduser("~") not in public and not re.search(r"\b[A-Za-z]:[\\/]", public), public
    rows = [("a", "x", "n", "r", PASS), ("b", "y", "--no-build: the archive in dist", "the build", NOT_RUN), ("c", "z", "m", "-", RECORD)]
    assert checks_summary(rows, "checks-v1.txt") == "the release checks: 1 passed, 1 not run (b: --no-build: the archive in dist); their numbers and rules: checks-v1.txt"
    assert checks_text("v1", rows[:1]).endswith("== a: PASS\ncommand: x\nnumbers: n\nrule: r\n")

    manifest = manifest_text("x.7z", "p", [("a.dll", 3, "ab" * 32), ("Data Files/b.dds", 5, "cd" * 32)])
    assert manifest_differences(manifest, [("a.dll", 3, "ab" * 32), ("Data Files/b.dds", 5, "cd" * 32), ("MANIFEST.txt", 9, "ef" * 32)]) == []
    assert manifest_differences(manifest, [("a.dll", 3, "00" * 32), ("c.txt", 1, "11" * 32)]) == [
        ("Data Files/b.dds", "not in the archive"), ("c.txt", "not in MANIFEST.txt"), ("a.dll", "another size or SHA-256")]

    # The build ids against the HEADs, on planted dist folders (common.parts_problems is the rule).
    with tempfile.TemporaryDirectory() as root:
        def plant(plugin, host, mge, d3d8):
            for path, text in ((os.path.join(root, "Data Files", "mwse", "lib", "akulakhan.dll"), b"x nirender v0.3.0 %s y" % plugin),
                               (os.path.join(root, "numidium.exe"), b"nirender-host v0.3.0 %s z numidium v0.21.0 %s" % (host, mge)),
                               (os.path.join(root, "d3d8.dll"), b"MGE-XE G7 Fork v0.21.0 %s" % d3d8)):
                os.makedirs(os.path.dirname(path), exist_ok=True)
                open(path, "wb").write(text)
        plant(b"79c752d", b"79c752d", b"c610f3b", b"c610f3b")
        numbers, _, passed = build_id_numbers(root, "79c752d", "c610f3b")
        assert passed and numbers == "MGE-XE G7 Fork c610f3b, nirender 79c752d, nirender-host 79c752d, numidium c610f3b; the release: nirender-plugin 79c752d, render-link c610f3b", numbers
        numbers, _, passed = build_id_numbers(root, "79c752d", "99c8b62")
        assert not passed and numbers.endswith("numidium is c610f3b, but the commit of render-link under test is 99c8b62"), numbers
        plant(b"79c752d", b"79c752d", b"c610f3b-dirty", b"c610f3b-dirty")
        assert not build_id_numbers(root, "79c752d", "c610f3b")[2]
        os.remove(os.path.join(root, "d3d8.dll"))
        assert "d3d8.dll is not in the build" in build_id_numbers(root, "79c752d", "c610f3b")[0]


def test_repack():
    """`--repack`: which changed paths need a build, and which results of the earlier build count."""
    changed = "docs/INSTALL.md\0tools/release.py\0README.md\0.github/a.yml\0src/lib.rs\0third_party/x.wgsl\0host/README.md\0new/a.txt\0Cargo.toml\0"
    assert paths_that_need_a_build(changed) == ["src/lib.rs", "third_party/x.wgsl", "host/README.md", "new/a.txt", "Cargo.toml"]
    assert paths_that_need_a_build("docs/a.md\0tools/b.py\0") == paths_that_need_a_build("") == []
    # No path that a release takes from the trees is among those that no build reads.
    assert not [path for path in PLUGIN_SOURCES + MGE_SOURCES if NO_BUILD.search(path)]
    ids = "nirender 79c752d, numidium c610f3b"
    tests = [(check + (" (rustc 1.99)" if check.startswith("cargo test") else ""), "c", "1 of 1; x", "r", PASS) for check in BUILD_CHECKS]
    proof = (IDS_CHECK, "c", ids + "; the release: x", "r", PASS)
    build = checks_text("v1", [("checks.py all --strict", "c", "n", "r", PASS)] + tests + [proof])
    assert build_rows(build, ids) == (tests, [])
    # The file of a repack is enough for the next one.
    assert build_rows(checks_text("v1", [(REPACK_CHECK,) + proof[1:]] + tests), ids) == (tests, [])
    # Other programs, no proof of the programs, a proof that failed, and no file: no result counts.
    for text in (build.replace("79c752d", "79c752e"), checks_text("v1", tests), checks_text("v1", tests + [proof[:4] + (FAIL,)]), ""):
        assert build_rows(text, ids) == ([], list(BUILD_CHECKS)), text
    failed = [row[:4] + (FAIL,) if row[0] == "docs.py" else row for row in tests]
    assert build_rows(checks_text("v1", failed + [proof]), ids) == (tests[1:], ["docs.py"])


def test_signature_rules():
    """The pure parts of the signature (W604 part D): no program, no agent, no key file."""
    blob = base64.b64encode(b"\0\0\0\x0bssh-ed25519\0\0\0\x20" + bytes(range(32))).decode("ascii")
    other = base64.b64encode(b"\0\0\0\x0bssh-ed25519\0\0\0\x20" + bytes(range(1, 33))).decode("ascii")
    key = ("ssh-ed25519", blob)
    assert public_key("ssh-ed25519 %s nirender-release\n" % blob) == key
    assert public_key("ssh-rsa %s x\n" % blob) is None and public_key("") is None and public_key("ssh-ed25519 !!\n") is None
    assert public_key("ssh-ed25519 %s a\nssh-ed25519 %s b\n" % (blob, other)) is None, "two keys in one .pub"
    assert fingerprint(key) == "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(blob)).digest()).decode().rstrip("=")
    # release-signers: the key of the principal; comments, another principal and the repository's file with no key.
    signers = "# a comment\n%s\nsomeone ssh-ed25519 %s\n" % (signers_line(key), other)
    assert signer_keys(signers) == [key] and signer_keys("a,nirender-release ssh-ed25519 %s\n" % blob) == [key]
    # The repository's file names one key, the release key of the owner (D662), and it parses as a public key.
    released = signer_keys(open(SIGNERS, encoding="utf-8").read())
    assert len(released) == 1 and public_key("%s %s\n" % released[0]) == released[0], released
    assert fingerprint(released[0]) == RELEASE_KEY_FINGERPRINT, fingerprint(released[0])
    assert base64.b64decode(released[0][1])[:15] == b"\0\0\0\x0bssh-ed25519" and len(base64.b64decode(released[0][1])) == 51
    assert sign_key_problems("ssh-ed25519 %s\n" % blob, signers) == (key, [])
    found, problems = sign_key_problems("ssh-ed25519 %s\n" % other, signers)
    assert found and problems == ["tools/release-signers does not name the release key %s for nirender-release (it names %s)" % (
        fingerprint(found), fingerprint(key))], problems
    assert sign_key_problems("ssh-ed25519 %s\n" % blob, "# comments only\n")[1][0].endswith("(it names no key)")
    assert sign_key_problems("ssh-ed25519 %s\n" % blob, open(SIGNERS, encoding="utf-8").read())[1][0].endswith(
        "(it names %s)" % RELEASE_KEY_FINGERPRINT), "a key that is not the release key passes the repository's file"
    assert sign_key_problems("not a key", signers) == (None, ["--sign-key does not name one ed25519 public key (a .pub file)"])
    # The options: one of the two.
    assert sign_options_problem("k.pub", False) is None and sign_options_problem(None, True) is None
    assert sign_options_problem("k.pub", True).startswith("--sign-key and --no-sign") and sign_options_problem(None, False).startswith("no --sign-key")
    # The agent's keys (ssh-add -L): held; another key only; no keys (exit 1); no agent (exit 2).
    assert agent_problem(key, "ssh-ed25519 %s nirender-release\n" % blob, 0) is None
    for listing, code in (("ssh-ed25519 %s x\n" % other, 0), ("The agent has no identities.\n", 1), ("Error connecting to agent: No such file\n", 2)):
        assert agent_problem(key, listing, code) == ("the Windows ssh-agent (\\\\.\\pipe\\openssh-ssh-agent) does not hold the release key %s; "
                                                     "load it: ssh-add <the private key file>" % fingerprint(key)), (listing, code)
    # The agent calls ask the Windows agent: SSH_AUTH_SOCK out, the rest kept (verdict 756 5.1).
    assert agent_environment({"SSH_AUTH_SOCK": "/tmp/ssh-x/agent.1", "PATH": "p"}) == {"PATH": "p"}
    # The notes' line and the verify.
    line = signature_text(key, "o/r", "v1.2.3", "a.7z")
    assert signers_line(key) in line and "https://github.com/o/r/blob/v1.2.3/tools/release-signers" in line and fingerprint(key) in line
    command = 'ssh-keygen -Y verify -f release-signers -I nirender-release -n nirender-release -s "a.7z.sig" < "a.7z"'
    assert line.endswith("run in cmd or Git Bash `%s`, or in PowerShell `cmd /c '%s'`" % (command, command)), line
    assert signature_text(None, "o/r", "v1", "a.7z") == "not signed (a test build)"
    assert signature_text(None, "o/r", "v1", "a.7z", "a dry run") == "not signed (a dry run)"
    assert good_signature(0, 'Good "nirender-release" signature for nirender-release with ED25519 key SHA256:x\n')
    assert not good_signature(0, "") and not good_signature(255, 'Good "nirender-release" signature for nirender-release')
    numbers, _, passed = signature_numbers(key, [("a.7z", 0, 'Good "nirender-release" signature for nirender-release'), ("MANIFEST.txt", 255, "Could not verify signature.")])
    assert not passed and "a.7z: good; MANIFEST.txt: NOT GOOD (exit 255: Could not verify signature.)" in numbers, numbers
    assert not signature_numbers(key, [])[2], "no file signed is no pass"
    # No user folder or drive letter in what is published or stopped on (verdict 756 5.3): a key file under a planted
    # user folder, and the text of the checks file's row.
    planted = "C:\\Users\\someone\\.ssh\\release.pub"
    local = re.compile(r"(?<![A-Za-z])[A-Za-z]:[\\/]|\\Users\\|/Users/|\.ssh")
    roots = {"nirender-plugin": PLUGIN, "render-link": MGE}
    row = command_text(verify_command(SSH_KEYGEN, SIGNERS, os.path.join(MGE, "dist", "a.7z")), roots)
    assert row == 'ssh-keygen -Y verify -f tools/release-signers -I nirender-release -n nirender-release -s dist/a.7z.sig', row
    texts = [line, row, agent_problem(key, "", 1), sign_key_problems("ssh-ed25519 %s\n" % other, signers)[1][0],
             without_path("Load key \"%s\": invalid format" % planted, planted), without_path("couldn't load C:/Users/someone/.ssh/release.pub", planted)]
    assert not [text for text in texts if local.search(text)], [text for text in texts if local.search(text)]


def test_signature_live():
    """A signature made and checked by Windows' ssh-keygen (W604 part D) with a throwaway key in a temp folder,
    signed with the private key file directly: no agent and no ~/.ssh (verdict 737 5.1), and SSH_AUTH_SOCK names a pipe
    that is not there, so no agent can answer. The notes' command must pass (the null) and fail for a changed byte, for
    another principal and for another namespace. A failed call shows ssh-keygen's text (verdict 756 5.5)."""
    import shlex
    assert os.path.isfile(SSH_KEYGEN), "no ssh-keygen of Windows' OpenSSH at %s" % SSH_KEYGEN
    folder = tempfile.mkdtemp(prefix="release-sign-test-")
    try:
        key_file = os.path.join(folder, "key")
        made = subprocess.run([SSH_KEYGEN, "-q", "-t", "ed25519", "-N", "", "-C", SIGN_PRINCIPAL, "-f", key_file], stdin=subprocess.DEVNULL,
                              capture_output=True, text=True)
        assert made.returncode == 0, "ssh-keygen made no key (%d): %s" % (made.returncode, made.stdout + made.stderr)
        with open(key_file + ".pub", encoding="utf-8") as pub:
            key = public_key(pub.read())
        assert key, "the throwaway .pub is not one ed25519 key"
        archive = os.path.join(folder, "MGE-XE-G7-v1.0-nirender-v0.1.0.7z")
        with open(archive, "wb") as out:
            out.write(bytes(range(256)) * 64)
        no_agent = dict(agent_environment(ENVIRONMENT), SSH_AUTH_SOCK=r"\\.\pipe\release-sign-test-no-agent-%d" % os.getpid())
        code, text = sign_file(SSH_KEYGEN, key_file, archive, no_agent)
        assert code == 0 and os.path.isfile(archive + ".sig"), "ssh-keygen -Y sign (%d): %s" % (code, text)
        # The notes' key line as the file release-signers, and the notes' command as the notes give it.
        line = signature_text(key, "o/r", "v0.1.0", os.path.basename(archive))
        with open(os.path.join(folder, "release-signers"), "w", encoding="utf-8") as out:
            out.write(signers_line(key) + "\n")
        quoted = line.split("`")[1::2]
        cmd_form = [text for text in quoted if text.startswith("ssh-keygen -Y verify")]
        powershell_form = [text for text in quoted if text.startswith("cmd /c ")]
        assert len(cmd_form) == 1 and len(powershell_form) == 1, quoted
        words = shlex.split(cmd_form[0])
        assert words[0] == "ssh-keygen" and words[-2] == "<", words
        command = [SSH_KEYGEN] + [os.path.join(folder, word) if word in ("release-signers", os.path.basename(archive) + ".sig") else word for word in words[1:-2]]
        code, text = verify_file(command, os.path.join(folder, words[-1]))
        assert good_signature(code, text), "the notes' command on the signed file (%d): %s" % (code, text)
        # The fingerprint of the notes and the checks file is the one ssh-keygen gives.
        assert fingerprint(key) in text, (fingerprint(key), text)
        # The release's own verify against a signers file: the same pass.
        assert good_signature(*verify_file(verify_command(SSH_KEYGEN, os.path.join(folder, "release-signers"), archive), archive))
        # Another principal, another namespace: no pass.
        signers = os.path.join(folder, "release-signers")
        for wrong in (verify_command(SSH_KEYGEN, signers, archive, principal="someone"), verify_command(SSH_KEYGEN, signers, archive, namespace="file")):
            code, text = verify_file(wrong, archive)
            assert code != 0 and not good_signature(code, text), "a verify with %s passed: %s" % (wrong, text)
        # The notes' PowerShell form, in Windows PowerShell in the download's folder (verdict 757 4.1); the command goes
        # in as -EncodedCommand, so that no quote of it changes on the way.
        def in_powershell():
            encoded = base64.b64encode(powershell_form[0].encode("utf-16-le")).decode("ascii")
            result = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded], cwd=folder,
                                    stdin=subprocess.DEVNULL, capture_output=True)
            return result.returncode, (result.stdout + result.stderr).decode("utf-8", "replace")

        code, text = in_powershell()
        assert good_signature(code, text), "the notes' PowerShell command on the signed file (%d): %s" % (code, text)
        # One changed byte: no pass, in either form.
        with open(archive, "r+b") as out:
            out.seek(1000)
            out.write(b"\xff")
        code, text = verify_file(command, archive)
        assert code != 0 and not good_signature(code, text), "the changed archive passed: %s" % text
        code, text = in_powershell()
        assert code != 0 and not good_signature(code, text), "the changed archive passed in PowerShell: %s" % text
    finally:
        for name in os.listdir(folder):
            os.remove(os.path.join(folder, name))
        os.rmdir(folder)


def test_git_source_guard():
    """D1049: the packages of the locks, cut from the real locks (render-link 3124a5a8, nirender hob/w723-wgpu31)."""
    header = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n"

    def package(name, version, source=None):
        source_line = 'source = "%s"\n' % source if source else ""
        return '\n[[package]]\nname = "%s"\nversion = "%s"\n%sdependencies = [\n "bytemuck",\n]\n' % (name, version, source_line)

    fork = "git+https://github.com/M0Rf30/egui?rev=919318047be52750242306255afcc20126c56cd9#919318047be52750242306255afcc20126c56cd9"
    tes3 = "git+https://github.com/Greatness7/tes3.git#bf6aa1af3c844cb9a95c73ffb334695a9bea3917"
    obvhs = "git+https://github.com/DGriffin91/obvhs.git?rev=5cb74827ab33c0ab76e3379380344e955ecce1d3#5cb74827ab33c0ab76e3379380344e955ecce1d3"
    crates_io = "registry+https://github.com/rust-lang/crates.io-index"
    workspace = package("nirender-host", "0.5.0")

    # The repository of a source: no query, no fragment, the same with and without ".git".
    assert git_repository(fork) == "https://github.com/M0Rf30/egui", git_repository(fork)
    assert git_repository(tes3) == git_repository("git+https://github.com/Greatness7/tes3#bf6aa1a") == "https://github.com/Greatness7/tes3"
    assert git_repository(obvhs) == "https://github.com/DGriffin91/obvhs", git_repository(obvhs)

    # The lock of 65049c85: crates.io and the workspace only. It passes.
    before = header + workspace + package("egui", "0.36.0", crates_io) + package("wgpu", "30.0.0", crates_io)
    assert git_source_problems("nirender-plugin host/Cargo.lock", before) == []
    assert lock_packages(before)[0] == ("nirender-host", "0.5.0", ""), lock_packages(before)

    # Allowed git sources, also at a rev that the list does not name. They pass.
    allowed = before + package("tes3", "0.0.1", tes3) + package("obvhs", "0.3.2", obvhs)
    allowed += package("tes3", "0.0.2", "git+https://github.com/Greatness7/tes3.git#0123456789abcdef0123456789abcdef01234567")
    assert git_source_problems("render-link Cargo.lock", allowed) == []

    # The W723 lock: the 6 crates of the egui fork pin, which ship as a known issue (ALLOWED_GIT_PACKAGES). They pass.
    assert git_commit(fork) == "919318047be52750242306255afcc20126c56cd9" and git_commit("git+https://x/y") == ""
    fork_crates = ("ecolor", "egui", "egui-wgpu", "emath", "epaint", "epaint_default_fonts")
    w723 = allowed + "".join(package(name, "0.38.0", fork) for name in fork_crates)
    assert git_source_problems("render-link Cargo.lock", w723) == []

    # The fork at another commit, another crate of the fork, and the fork's crates under another URL refuse, with one
    # line for each package, which names the package, its source and the way out.
    other_commit = "git+https://github.com/M0Rf30/egui?rev=0123456789abcdef0123456789abcdef01234567#0123456789abcdef0123456789abcdef01234567"
    refused = w723 + package("egui", "0.38.1", other_commit) + package("egui_extras", "0.38.0", fork)
    refused += package("egui", "0.38.0", "git+https://github.com/m0rf30/egui?rev=9193180#919318047be52750242306255afcc20126c56cd9")
    problems = git_source_problems("render-link Cargo.lock", refused)
    assert len(problems) == 3, problems
    assert problems[0].startswith("render-link Cargo.lock: the package egui 0.38.1 comes from the git source " + other_commit), problems[0]
    assert "ALLOWED_GIT_REPOSITORIES" in problems[0] and "ALLOWED_GIT_PACKAGES" in problems[0], problems[0]
    assert "section 11.1" in problems[0] and "crates.io" in problems[0], problems[0]
    assert "egui_extras 0.38.0" in problems[1], problems[1]
    assert "github.com/m0rf30/egui" in problems[2], problems[2]

    # emilk/egui is not on the list either (the page keeps it off), with or without ".git".
    for source in ("git+https://github.com/emilk/egui?rev=daf857d1#daf857d1", "git+https://github.com/emilk/egui.git#daf857d1"):
        assert len(git_source_problems("x", before + package("egui", "0.38.0", source))) == 1, source

    # No prefix match: a repository whose URL starts with an allowed one is another repository.
    for source in ("git+https://github.com/Greatness7/tes3-fork#abc", "git+https://github.com/Greatness7/tes3/extra#abc",
                   "git+https://github.com/greatness7/tes3#abc"):
        assert len(git_source_problems("x", before + package("tes3", "0.0.1", source))) == 1, source


def self_test():
    """The tests of the pure parts: no git, no cargo, no GitHub. The signature's live test runs Windows' ssh-keygen
    on a throwaway key in a temp folder."""
    test_git_source_guard()
    test_functional_additions()
    test_outside_parts()
    test_repack()
    test_signature_rules()
    test_signature_live()
    # W545: the gate names the unpacked archive with --archive, never with --mge-build, which replay.py refuses for a
    # folder with no manifest.
    command = gate_command("C:/tmp/unpacked")
    assert command[-3:] == ["baseline", "--archive", "C:/tmp/unpacked"] and "--mge-build" not in command, command
    status = status_entries("?? src/new.rs\0?? notes.txt\0?? host/src/lib2.rs\0?? Cargo.toml.bak\0?? Cargo.lock\0 M src/lib.rs\0?? results/run/x.png\0")
    assert untracked_in_sources(status, PLUGIN_SOURCES) == ["src/new.rs", "host/src/lib2.rs", "Cargo.lock"], untracked_in_sources(status, PLUGIN_SOURCES)
    assert untracked_in_sources(status_entries("?? docs/a.md\0 M src/lib.rs\0"), MGE_SOURCES) == []
    # A file named whole matches itself only, not a longer name that starts with it.
    assert untracked_in_sources(status_entries("?? Cargo.toml.orig\0"), PLUGIN_SOURCES) == []
    # A name with a space is not quoted with -z, and a rename's old name is skipped.
    renamed = status_entries("?? src/new file.rs\0R  src/b.rs\0src/a.rs\0?? mod/x y.lua\0")
    assert renamed == [("??", "src/new file.rs"), ("R ", "src/b.rs"), ("??", "mod/x y.lua")], renamed
    assert untracked_in_sources(renamed, PLUGIN_SOURCES) == ["src/new file.rs", "mod/x y.lua"]
    lines = ["2 of 2 pictures equal to the accepted ones in a", "206 of 206 pictures equal to the accepted ones in b"]
    nvidia = "NVIDIA GeForce RTX 5070 (Vulkan, driver NVIDIA 617.14)"
    assert gate_text(lines, [nvidia]) == "the capture gate on %s: 2 of 2 pictures equal to the accepted ones; 206 of 206 pictures equal to the accepted ones" % nvidia
    assert gate_text(lines[:1], ["a", "b"]).startswith("the capture gate on a and b: 2 of 2")
    assert gate_text(lines[:1], []).startswith("the capture gate on an adapter it did not name: ")
    assert verify_zip_of("C:/d/MGE-XE-G7-v0.21.0-nirender-v1.2.3.7z") == "C:/d/MGE-XE-G7-v0.21.0-nirender-v1.2.3-verify.zip"
    with tempfile.TemporaryDirectory() as folder:
        files = [os.path.join(folder, name) for name in ("a.7z.sha256", "checks-v1.txt")]
        for path in files:
            write_text(path, os.path.basename(path))
        write_verify_zip(os.path.join(folder, "a-verify.zip"), files)
        with zipfile.ZipFile(os.path.join(folder, "a-verify.zip")) as packed:
            assert packed.namelist() == ["a.7z.sha256", "checks-v1.txt"] and packed.read("checks-v1.txt") == b"checks-v1.txt"
    assert fill_tokens("- {gate}\n- SHA-256 `{sha256}`\n", {GATE_TOKEN: "g", SHA_TOKEN: "abc"}) == "- g\n- SHA-256 `abc`\n"
    assert fill_tokens("- the gate by hand\n", {GATE_TOKEN: "g"}) == "- the gate by hand\n"
    assert checksum_line("ab" * 32, "x.7z") == "ab" * 32 + "  x.7z\n"
    manifest = manifest_text("x.7z", "MGE XE G7 at 1; nirender at 2.", [("Data Files/a.dds", 12, "cd" * 32), ("d3d8.dll", 3, "ef" * 32)])
    assert manifest.startswith("THE FILES OF x.7z\n\nMGE XE G7 at 1; nirender at 2.\n\n")
    assert manifest.endswith("\n%s  12  Data Files/a.dds\n%s  3  d3d8.dll\n" % ("cd" * 32, "ef" * 32)), manifest
    assert notes_problems("{signature}\n## Tested\n\n- {gate}\n- {checks}\n- run 20261027-120302-x\n", gated=True) == ["no {sha256} token for the archive's SHA-256"]
    assert notes_problems("SHA-256 {sha256} {signature}\n\n## Tested\n\n- {gate}\n- {checks}\n- run 20261027-120302-x\n", gated=True) == []
    assert notes_problems("SHA-256 {sha256} {signature}\n\n## Tested\n\n- {gate}\n- run 20261027-120302-x\n", gated=True) == ["no {checks} token for the line of the release checks"]
    # W604 part D: the notes carry the signature's line.
    assert notes_problems("SHA-256 {sha256}\n\n## Tested\n\n- {gate}\n- {checks}\n- run 20261027-120302-x\n", gated=True) == ["no {signature} token for the line of the signature"]
    # With --no-gate a leftover token is found at the start, not after the build.
    leftover = notes_problems("SHA-256 {sha256} {signature}\n\n## Tested\n\n- {gate}\n- {checks}\n- run 20261027-120302-x\n", gated=False)
    assert leftover[-1] == "the token {gate} with --no-gate: write the gate's result by hand", leftover
    assert GATE_RESULT.findall("  ok   " + lines[0] + "\n  FAIL  1 of 2 pictures equal to the accepted ones in c\n") == [lines[0], "1 of 2 pictures equal to the accepted ones in c"]
    assert render_link_tag("v0.3.3") == "nirender-v0.3.3"
    # The adapter word, from the lines the gate prints (validate_retained.adapter_note): only
    # SAME passes. The plant: the helper printed no adapter (UNKNOWN). The null: SAME.
    amd = "AMD Radeon RX 7800 XT (Vulkan, driver 24.9.1)"
    def gate_output(recorded, now):
        return "       %s\n  ok   2 of 2 pictures equal to the accepted ones in a\n" % adapter_note(recorded, now)
    assert adapter_problem(gate_output(nvidia, nvidia)) is None
    assert adapter_problem(gate_output(nvidia, amd)).startswith("the gate's adapter is OTHER (%s; the accepted pictures were made on %s" % (amd, nvidia))
    assert adapter_problem(gate_output(None, nvidia)).startswith("the gate's adapter is UNKNOWN (%s; the accepted pictures name none" % nvidia)
    assert adapter_problem(gate_output(nvidia, None)).startswith("the gate's adapter is UNKNOWN (not printed by the helper)")
    # A gate without the word (today's sentence alone, or no adapter line) is a problem too.
    assert adapter_problem("       adapter: %s, as the accepted pictures\n" % nvidia).startswith("the gate printed no adapter word")
    assert adapter_problem("  ok   2 of 2 pictures equal to the accepted ones in a\n").startswith("the gate printed no adapter word")
    assert adapter_problem(gate_output(nvidia, nvidia) + gate_output(nvidia, amd)).startswith("the gate's adapter is OTHER")
    assert adapters_of(gate_output(nvidia, nvidia) + gate_output(nvidia, nvidia)) == [nvidia]
    assert adapters_of(gate_output(nvidia, amd)) == []
    release_checks_self_test(gate_output, nvidia, amd)
    assert plugin_of_the_build(os.path.join("C:\\", "repos", "MGE-XE-G7-render-link")) == os.path.realpath(os.path.join("C:\\", "repos", "nirender-plugin"))
    good = "## Changes\n\n- a\n\n## Tested\n\n- {gate}\n- The live checks, run folder `20261027-120302-mge-findings-live2`: the loads wait.\n"
    assert tested_block_problems(good, gated=True) == []
    by_hand = good.replace("{gate}", "the capture gate (run by hand): 206 of 206 pictures equal to the accepted ones")
    assert tested_block_problems(by_hand, gated=False) == []
    # W704: the line by hand can have the number of pictures within one brightness step; nobody checks its numbers.
    by_hand_steps = by_hand.replace("accepted ones", "accepted ones (7 more within one brightness step)")
    assert by_hand_steps != by_hand and tested_block_problems(by_hand_steps, gated=False) == []
    assert GATE_RESULT.search(by_hand_steps).group() == "206 of 206 pictures equal to the accepted ones (7 more within one brightness step)"
    assert tested_block_problems(by_hand, gated=True) == ["no {gate} token for the gate's result"]
    unmarked = good.replace("{gate}", "the capture gate: 206 of 206 pictures equal to the accepted ones in now")
    no_line = ["no result line of the gate marked (run by hand): N of M pictures equal to the accepted ones [(K more within one brightness step)]"]
    assert tested_block_problems(unmarked, gated=False) == no_line
    assert tested_block_problems(good, gated=False) == no_line
    assert tested_block_problems("## Tested\n\n- {gate}\n", gated=True) == ["no run folder of the live checks (YYYYmmdd-HHMMSS-label)"]
    # The token and the folder count inside the Tested block only.
    assert len(tested_block_problems("- {gate} 20261027-120302-x\n\n## Changes\n", gated=True)) == 3
    print("release self-test: ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--notes", help="the text of the release, a Markdown file")
    ap.add_argument("--self-test", action="store_true", help="the tests of the pure parts: no git, no cargo, no GitHub")
    ap.add_argument("--max-perf", action="store_true", help="the slow build of a final release")
    ap.add_argument("--mge", default=MGE, help="the MGE XE repository")
    ap.add_argument("--repo", default="StormAtronach/nirender-plugin", help="the GitHub repository of the releases")
    ap.add_argument("--keep-old", action="store_true", help="do not delete the releases before this one")
    programs = ap.add_mutually_exclusive_group()
    programs.add_argument("--no-build", action="store_true", help="use the archive that is in dist (it must be of the HEADs); the docs, Clippy and unit tests still compile")
    programs.add_argument("--repack", action="store_true", help="compile nothing: pack the programs of the archive in dist again with other files, "
                          "when no path that a build can read changed since their commits")
    ap.add_argument("--add", action="append", default=[], metavar="SOURCE=PATH", help="a file to put into the archive at PATH from its root")
    ap.add_argument("--add-dir", action="append", default=[], metavar="SOURCE=PATH", help="every file of the folder SOURCE, at PATH (. for the root) and their paths under SOURCE")
    ap.add_argument("--source", action="append", default=[], metavar="NAME=URL@COMMIT", help="the source of a part added with --add or --add-dir, for SOURCES.txt")
    ap.add_argument("--set", dest="set_folder", metavar="FOLDER", help="the sealed set whose MWSE.dll goes into the archive, with its line of SOURCES.txt")
    ap.add_argument("--no-mwse", action="store_true", help="an archive without MWSE.dll")
    ap.add_argument("--true-water", metavar="COMMIT", help="True Water from water-volumes-plugin at COMMIT: its mod folder and a build of its DLL, with its line of SOURCES.txt")
    ap.add_argument("--no-true-water", action="store_true", help="an archive without True Water")
    ap.add_argument("--dry-run", action="store_true", help="pack the archive, publish and delete nothing")
    ap.add_argument("--no-gate", action="store_true", help="skip the replay gate on the packed helper; the notes must then hold its result by hand")
    ap.add_argument("--sign-key", metavar="PUB", help="the PUBLIC file (.pub) of the release key: the Windows ssh-agent, which holds the key, "
                    "signs the archive and MANIFEST.txt; tools/release-signers must name the key")
    ap.add_argument("--no-checks", action="store_true", help="skip checks.py, for a machine without its folders; the checks file says NOT RUN. The docs, Clippy and unit tests still run")
    ap.add_argument("--no-sign", action="store_true", help="a test build with no signature: the notes say that it is not signed")
    ap.add_argument("--ssh-keygen", default=SSH_KEYGEN, help="the ssh-keygen.exe of Windows' OpenSSH (its ssh-add.exe beside it)")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.notes:
        ap.error("--notes is required")
    problems = outside_part_problems(args.set_folder, args.no_mwse, args.true_water, args.no_true_water)
    if problems:
        ap.error("; ".join(problems))

    assert os.path.isfile(args.notes), args.notes
    notes = open(args.notes, encoding="utf-8").read()
    # With --no-checks the notes are the owner's text as it is.
    problems = [] if args.no_checks else notes_problems(notes, gated=not args.no_gate)
    if problems:
        stop("the notes (tools/notes-template.md): %s" % "; ".join(problems), args.dry_run)
    # The signature, before the build: the options, the key against release-signers, and (not in a dry run, which
    # signs nothing and asks no agent) the agent's keys. No private key is read here.
    problem = sign_options_problem(args.sign_key, args.no_sign)
    if problem:
        stop(problem, args.dry_run)
    sign_key = None
    if args.sign_key:
        if not os.path.isfile(args.sign_key):
            # The path stays out of the line (D316).
            raise SystemExit("--sign-key names no file")
        with open(args.sign_key, encoding="utf-8") as pub, open(SIGNERS, encoding="utf-8") as signers:
            sign_key, problems = sign_key_problems(pub.read(), signers.read())
        for problem in problems:
            stop(problem, args.dry_run)
        if sign_key and not args.dry_run:
            agent_check(args.ssh_keygen, sign_key, args.dry_run)
    sources = []
    for item in args.source:
        name, _, rest = item.partition("=")
        url, _, commit = rest.rpartition("@")
        assert name and url and commit, "--source needs NAME=URL@COMMIT: %s" % item
        sources.append((name, url, commit))
    # Every part added from outside the two repositories is named in SOURCES.txt: it is the
    # written offer of the source of a GPL binary, and nothing later would catch its absence.
    outside = args.add + args.add_dir
    if len(sources) < len(outside):
        raise SystemExit("\n".join(
            ["%s has no --source NAME=URL@COMMIT; SOURCES.txt must name every part added from outside the two repositories (%d parts, %d --source)" % (item, len(outside), len(sources)) for item in outside]
        ))
    additions = []
    for item in args.add:
        source, _, path = item.partition("=")
        assert os.path.isfile(source) and path, "--add needs SOURCE=PATH with an existing file: %s" % item
        additions.append((source, path.replace("\\", "/")))
    for item in args.add_dir:
        folder, _, path = item.partition("=")
        assert os.path.isdir(folder) and path, "--add-dir needs SOURCE=PATH with an existing folder: %s" % item
        files = 0
        for root, _, names in os.walk(folder):
            for name in names:
                source = os.path.join(root, name)
                inside = os.path.relpath(source, folder).replace("\\", "/")
                additions.append((source, inside if path in (".", "/") else path.rstrip("/\\").replace("\\", "/") + "/" + inside))
                files += 1
        assert files, "--add-dir: the folder %s has no file" % folder
        print("the folder %s gives %d files" % (folder, files))
    plugin_version = version_of(os.path.join(PLUGIN, "Cargo.toml"))
    tag = "v" + plugin_version
    releases = json.loads(run(["gh", "release", "list", "--repo", args.repo, "--limit", "100", "--json", "tagName"], capture=True))
    tags = [release["tagName"] for release in releases]
    if tag in tags:
        stop("the release %s is there already: set a new version in Cargo.toml" % tag, args.dry_run)
    expected_plugin = plugin_of_the_build(args.mge)
    if os.path.realpath(PLUGIN) != expected_plugin:
        stop("this tool runs from %s, but a build of %s takes the plugin from %s (xtask's plugin_dir, mgeHost64's path dependency): the archive would hold that checkout's plugin while MANIFEST.txt and the tag name this one; run the release from that checkout" % (PLUGIN, args.mge, expected_plugin), args.dry_run)
    mge_tag = render_link_tag(tag)
    if run(["git", "-C", args.mge, "tag", "--list", mge_tag], capture=True).strip():
        stop("the MGE XE repository has the tag %s already: set a new version in Cargo.toml" % mge_tag, args.dry_run)
    # A tag on origin that is not here would fail the push after the release is out.
    if run(["git", "-C", args.mge, "ls-remote", "--tags", "origin", "refs/tags/" + mge_tag], capture=True).strip():
        stop("origin of the MGE XE repository has the tag %s already: set a new version in Cargo.toml" % mge_tag, args.dry_run)
    for repo, source_paths in ((PLUGIN, PLUGIN_SOURCES), (args.mge, MGE_SOURCES)):
        clean_and_pushed(repo, source_paths, args.dry_run)
    # No release ships a crate from a git repository off the allow list (D1049), except ALLOWED_GIT_PACKAGES.
    lock_roots = {"nirender-plugin": PLUGIN, "render-link": args.mge}
    for repo_name, lock_path in PACKAGED_LOCKS:
        with open(os.path.join(lock_roots[repo_name], lock_path), encoding="utf-8") as lock:
            for problem in git_source_problems("%s %s" % (repo_name, lock_path), lock.read()):
                stop(problem, args.dry_run)

    # The parts from outside the two repositories that the packing makes itself (W328): before the build of the archive,
    # so that a stop here costs no cargo build.
    if args.set_folder:
        addition, source = mwse_from_set(args.set_folder, os.path.join(args.mge, "target", "release-mwse"), args.dry_run)
        additions.append(addition)
        sources.append(source)
    if args.true_water:
        true_water, source = true_water_from(args.true_water, os.path.join(args.mge, "target", "release-true-water"), args.dry_run)
        additions += true_water
        sources.append(source)
    twice = duplicate_paths(additions)
    if twice:
        raise SystemExit("two parts give the same path of the archive: %s" % ", ".join(twice))

    # The license texts, the notices of the crates and the sources of the parts: before the
    # build, so that a stop here costs no build.
    commits = tuple(full_commit(repo, "HEAD") for repo in (PLUGIN, args.mge))
    if args.repack:
        programs_folder = unpack(args.mge, packed_archive(args.mge, args.max_perf)[0])
        commits = earlier_build(args.mge, programs_folder)
        programs_ids = ids_text(part_ids(programs_folder)[0])
    additions, licenses = functional_additions(additions)
    additions += license_additions(args.mge, "https://github.com/" + args.repo, tag, commits, sources, licenses, os.path.join(args.mge, "target", "release-licenses"))

    cargo = shutil.which("cargo") or os.path.join(os.path.expanduser("~"), ".cargo", "bin", "cargo.exe")
    # Each release check keeps its numbers and its pass rule in dist/checks-<tag>.txt, an asset
    # of the release beside the archive, not in it: the archive's SHA-256 must not depend on it.
    record = CheckRecord(os.path.join(args.mge, "dist", "checks-%s.txt" % tag), tag, args.dry_run,
                         {"nirender-plugin": PLUGIN, "render-link": args.mge})
    # With --repack the programs are those of an earlier build, and so are the results of its checks: the file of that
    # build has them, and this record writes the same file, so they are read first.
    if args.repack:
        earlier = ""
        if os.path.isfile(record.path):
            with open(record.path, encoding="utf-8") as file:
                earlier = file.read()
        rows, missing = build_rows(earlier, programs_ids)
        if missing:
            stop("--repack: %s of the build of these programs has no PASS of: %s" % (os.path.basename(record.path), ", ".join(missing)), args.dry_run)
        record.add(REPACK_CHECK, "git diff --name-only --no-renames <the commit of the programs> HEAD, in both repositories",
                   "%s; 0 changed paths that a build can read; %d checks of that build follow, not run again" % (programs_ids, len(rows)),
                   "0 changed paths that a build can read", PASS)
        for row in rows:
            record.add(*row)
        for name in missing:
            record.add(name, "none", "--repack: no result of the build of these programs", "the check", NOT_RUN)
    # The content checks of both repositories, then the doc comments of the three crates (no
    # broken link), then no Clippy lint above its baseline, then the unit tests. They run with
    # --no-build too: the build ids below prove the archive a build of the HEADs, so the checks
    # of the HEADs are the archive's.
    import checks
    checks_command = [sys.executable, "-I", os.path.join(HERE, "checks.py"), "all", "--strict"]
    if args.no_checks:
        record.add("checks.py all --strict", command_text(checks_command, record.roots), "--no-checks", "the checks", NOT_RUN)
    else:
        record.run("checks.py all --strict", checks_command, None, lambda output, code: checks_numbers(output, code, checks.LISTS["all"]))
    if not args.repack:
        record.run("docs.py", [sys.executable, "-I", os.path.join(HERE, "docs.py"), "--mge", args.mge], None, docs_numbers)
        baseline_commit = run(["git", "-C", PLUGIN, "log", "-1", "--format=%h %cs", "--", "tools/clippy.baseline"], capture=True).strip()
        record.run("clippy_baseline.py --check", [sys.executable, "-I", os.path.join(HERE, "clippy_baseline.py"), "--check", "--mge", args.mge], None,
                   lambda output, code: clippy_numbers(output, code, baseline_commit or "no commit"))
        unit_tests(args.mge, record)
        dist_command = [cargo, "xtask", "dist"] + (["--max-perf"] if args.max_perf else [])
        if args.no_build:
            record.add("cargo xtask dist", command_text(dist_command, record.roots), "--no-build: the archive in dist", "the build", NOT_RUN)
        else:
            in_repo = len([name for name in os.listdir(os.path.join(args.mge, "assets", "Data Files", "shaders", "core")) if name.endswith(".wgsl")])
            code, output = run_teed(dist_command, args.mge)
            numbers, rule, passed = core_files_numbers(output, code, in_repo)
            record.add("cargo xtask dist", command_text(dist_command, record.roots), numbers, rule, PASS if passed else FAIL)
            if code != 0:
                # No archive: nothing after this step can run, a dry run neither.
                raise SystemExit("failed (%d): %s" % (code, " ".join(dist_command)))
    packed, mge_version = packed_archive(args.mge, args.max_perf)
    asset = os.path.join(args.mge, "dist", "MGE-XE-G7-v%s-nirender-%s.7z" % (mge_version, tag))
    shutil.copy2(packed, asset)
    if additions:
        add_to_archive(asset, additions, os.path.join(args.mge, "target", "release-additions"))

    # The commits of the archive are those its binaries name: they must be the ones that the tag,
    # MANIFEST.txt and the notes name (with --no-build the archive in dist can be older; an added
    # part can have a program of the same name).
    unpacked = unpack(args.mge, asset)
    numbers, rule, passed = build_id_numbers(unpacked, short_of(PLUGIN, commits[0]), short_of(args.mge, commits[1]))
    record.add(IDS_CHECK, "the build ids of akulakhan.dll, numidium.exe and d3d8.dll", numbers, rule, PASS if passed else FAIL)

    # The manifest of the archive's files goes into the verify zip; the archive is unpacked again and
    # must hold the files of the manifest and no other. Then the archive's own SHA-256 goes beside it
    # and into the notes.
    manifest = os.path.join(args.mge, "target", "MANIFEST.txt")
    write_text(manifest, manifest_text(os.path.basename(asset), provenance(unpacked, args.mge, tag), file_digests(unpacked)))
    unpacked = unpack(args.mge, asset)
    shipped = file_digests(unpacked)
    listed = open(manifest, encoding="utf-8").read()
    differences = manifest_differences(listed, shipped)
    record.add("MANIFEST.txt against the archive", "the files of the archive unpacked again, against MANIFEST.txt",
               "%d files in MANIFEST.txt, %d files unpacked, %d differences%s" % (
                   len(MANIFEST_LINE.findall(listed)), len(shipped), len(differences),
                   "".join("; %s: %s" % difference for difference in differences[:20])),
               "0 differences, and MANIFEST.txt lists > 0 files", PASS if listed and not differences and MANIFEST_LINE.search(listed) else FAIL)
    extra = extra_files([path for path, _, _ in shipped])
    record.add("only what the game needs", "the paths of the archive, against ROOT_FILES and NOT_FUNCTIONAL",
               "%d files, %d that no player needs%s" % (len(shipped), len(extra), "".join("; " + path for path in extra[:20])),
               "0 files that no player needs", FAIL if extra else PASS)
    digest = sha256_of(asset)
    checksum = asset + ".sha256"
    write_text(checksum, checksum_line(digest, os.path.basename(asset)))
    print("SHA-256 of %s: %s (in %s)" % (os.path.basename(asset), digest, checksum))
    record.add("the archive", os.path.basename(asset), "SHA-256 %s, %d bytes, %d files" % (digest, os.path.getsize(asset), len(shipped)),
               "a record of what goes up", RECORD)

    # The signatures of the archive and of its MANIFEST.txt, by the agent, each checked against the repository's
    # release-signers; the checks file names the key by its fingerprint (D316).
    signed = []
    signed_files = [asset, manifest]
    verify_text = " and ".join(command_text(verify_command(args.ssh_keygen, SIGNERS, path), record.roots) + " < " + os.path.basename(path)
                               for path in signed_files)
    if args.no_sign:
        record.add("the signatures", verify_text, "--no-sign: a test build", "the signature", NOT_RUN)
    elif args.dry_run:
        record.add("the signatures", verify_text, "a dry run signs nothing", "the signature", NOT_RUN)
    elif sign_key:
        results = []
        agent_check(args.ssh_keygen, sign_key, args.dry_run)
        for path in signed_files:
            code, text = sign_file(args.ssh_keygen, args.sign_key, path, agent_environment(ENVIRONMENT))
            if code != 0:
                stop("ssh-keygen -Y sign of %s failed (%d): %s" % (os.path.basename(path), code, without_path(text, args.sign_key)), args.dry_run)
            code, text = verify_file(verify_command(args.ssh_keygen, SIGNERS, path), path)
            results.append((os.path.basename(path), code, text))
            signed.append(path + ".sig")
        numbers, rule, passed = signature_numbers(sign_key, results)
        record.add("the signatures", verify_text, numbers, rule, PASS if passed else FAIL)

    # The gate on the helper that ships, and its result into the notes.
    values = {SHA_TOKEN: digest}
    values[SIGNATURE_TOKEN] = signature_text(sign_key if signed else None, args.repo, tag, os.path.basename(asset),
                                             None if args.no_sign else "a dry run")
    if args.no_gate:
        record.add("the capture gate", command_text(gate_command(unpacked), record.roots), "--no-gate: the notes hold its line by hand", "the gate", NOT_RUN)
    else:
        values[GATE_TOKEN] = gate_text(*gate(unpacked, record))
    values[CHECKS_TOKEN] = record.summary()
    notes_path = os.path.join(args.mge, "dist", "notes-%s.md" % tag)
    write_text(notes_path, fill_tokens(notes, values))
    print("the notes with the checksum, the gate's result and the release checks: %s" % notes_path)
    print("the release checks: %s" % record.path)
    verify_zip = verify_zip_of(asset)
    write_verify_zip(verify_zip, [checksum, manifest, record.path] + signed + ([SIGNERS] if signed else []))
    print("the files that check a download: %s" % verify_zip)

    # The commit of each repository as its binaries log it, for the "Builds" block of the notes.
    ids, _ = part_ids(unpacked)
    for program in ("nirender", "nirender-host", "numidium", "MGE-XE G7 Fork"):
        print("build id: %s %s" % (program, ids.get(program, "none")))

    title = "Test build: MGE XE G7 %s with nirender %s" % (mge_version, plugin_version)
    if args.dry_run:
        print("dry run: the archive %s; not published (%s); no release deleted; the MGE XE tag %s not made" % (asset, title, mge_tag))
        return 0
    print(run(["gh", "release", "create", tag, "--repo", args.repo, "--target", commits[0], "--prerelease", "--title", title, "--notes-file", notes_path, asset, verify_zip], capture=True).strip())
    # The commit of MGE XE that the archive was built from gets the release's tag too; it
    # goes up with the release, never before it.
    run(["git", "-C", args.mge, "tag", mge_tag, commits[1]])
    pushed = subprocess.run(["git", "-C", args.mge, "push", "origin", mge_tag], env=ENVIRONMENT)
    if pushed.returncode != 0:
        # The release is out; the tag is here. Say what to run, instead of a silent miss.
        raise SystemExit("the release %s is out, but the push of the MGE XE tag failed (%d); run by hand: git -C \"%s\" push origin %s" % (tag, pushed.returncode, args.mge, mge_tag))
    print("the MGE XE repository is tagged %s" % mge_tag)
    if not args.keep_old:
        for old in tags:
            run(["gh", "release", "delete", old, "--repo", args.repo, "--yes"])
            print("deleted the release %s (its tag stays)" % old)
    print("the release %s is the only one" % tag if not args.keep_old else "the release %s is out" % tag)
    return 0


if __name__ == "__main__":
    sys.exit(main())
