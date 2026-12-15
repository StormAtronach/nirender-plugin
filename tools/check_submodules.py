"""Checks the submodules of this repository: each is checked out at the commit that the index pins, and has the files
that the build reads.

    python -I tools/check_submodules.py               # this tree
    python -I tools/check_submodules.py --self-test   # a scratch repository with a submodule

The one submodule is third_party/block_compression (W755; the design "mip levels made on the GPU for one-level
textures" v1, section 5): the host crate reads its WGSL by `include_str!`, and the notices of a release read its
LICENSE (`third_party_notices.py`). A checkout at another commit than the pin builds other shader code than the commit
names, with no error. A tree without the checkout fails to compile; this check says why first:

    git submodule update --init --reference <main checkout>/.git/modules/third_party/block_compression third_party/block_compression

The exit code is 1 when a submodule is not checked out, is at another commit, or lacks a file; else 0.
"""
import os
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common  # noqa: E402

# The files of each submodule that the build or a release reads.
NEEDED = {"third_party/block_compression": ("src/shader/bc1_to_5.wgsl", "LICENSE")}


def git(folder, *args):
    return subprocess.run(["git", "-C", folder, *args], capture_output=True, text=True, env=common.git_env())


def submodule_paths(repo):
    """The paths of the submodules that `.gitmodules` of `repo` names; none without the file."""
    if not os.path.isfile(os.path.join(repo, ".gitmodules")):
        return []
    found = git(repo, "config", "--file", ".gitmodules", "--get-regexp", r"submodule\..*\.path").stdout.split("\n")
    return [line.split(None, 1)[1] for line in found if line.strip()]


def problems(repo, needed=NEEDED):
    """The lines of the faults of the submodules of `repo`; empty when each is at its pin with its files."""
    found = []
    for path in submodule_paths(repo):
        entry = git(repo, "ls-files", "-s", "--", path).stdout.split()
        if len(entry) < 2 or entry[0] != "160000":
            found.append("%s: the index has no submodule entry (a gitlink) at this path" % path)
            continue
        pin = entry[1]
        folder = os.path.join(repo, *path.split("/"))
        if not os.path.exists(os.path.join(folder, ".git")):
            found.append("%s: not checked out (the pin is %s): git submodule update --init --reference "
                         "<main checkout>/.git/modules/%s %s" % (path, pin[:8], path, path))
            continue
        head = git(folder, "rev-parse", "HEAD").stdout.strip()
        if head != pin:
            found.append("%s: checked out at %s, and the index pins %s: git submodule update %s" % (path, head[:8], pin[:8], path))
        for name in needed.get(path, ()):
            if not os.path.isfile(os.path.join(folder, *name.split("/"))):
                found.append("%s: the file %s is not there" % (path, name))
    return found


def self_test():
    """A scratch repository with a submodule: at its pin it passes; a checkout at another commit, a missing file and a
    submodule not checked out each fail. The null: the tree at its pin gives no line."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        sub, main = os.path.join(scratch, "sub"), os.path.join(scratch, "main")

        def run(folder, *args):
            done = git(folder, *args)
            assert done.returncode == 0, (args, done.stderr)
            return done.stdout.strip()

        for folder in (sub, main):
            os.mkdir(folder)
            for args in (["init", "-q"], ["config", "user.email", "t@t"], ["config", "user.name", "t"]):
                run(folder, *args)
        os.makedirs(os.path.join(sub, "src"))
        for name, text in (("src/a.wgsl", "a\n"), ("LICENSE", "l\n")):
            with open(os.path.join(sub, *name.split("/")), "w", encoding="ascii") as file:
                file.write(text)
        run(sub, "add", ".")
        run(sub, "commit", "-q", "-m", "one")
        first = run(sub, "rev-parse", "HEAD")
        with open(os.path.join(sub, "LICENSE"), "w", encoding="ascii") as file:
            file.write("l2\n")
        run(sub, "commit", "-q", "-am", "two")
        run(main, "-c", "protocol.file.allow=always", "submodule", "add", "-q", sub.replace("\\", "/"), "third/sub")
        run(main, "commit", "-q", "-m", "m")
        needed = {"third/sub": ("src/a.wgsl", "LICENSE")}

        assert submodule_paths(main) == ["third/sub"], submodule_paths(main)
        assert problems(main, needed) == [], problems(main, needed)
        # Another commit checked out than the pin.
        run(os.path.join(main, "third", "sub"), "checkout", "-q", first)
        lines = problems(main, needed)
        assert len(lines) == 1 and "checked out at %s, and the index pins" % first[:8] in lines[0], lines
        run(os.path.join(main, "third", "sub"), "checkout", "-q", "-")
        # A missing file.
        os.remove(os.path.join(main, "third", "sub", "LICENSE"))
        lines = problems(main, needed)
        assert lines == ["third/sub: the file LICENSE is not there"], lines
        # A tree whose submodule is not checked out (a worktree before its init).
        linked = os.path.join(scratch, "linked")
        run(main, "worktree", "add", "-q", "--detach", linked, "HEAD")
        lines = problems(linked, needed)
        assert len(lines) == 1 and "not checked out" in lines[0] and "--reference" in lines[0], lines
        run(main, "worktree", "remove", "--force", linked)
        # A tree without .gitmodules has none.
        assert problems(sub, needed) == [] and submodule_paths(sub) == []
    # The real submodule's files are the ones the code reads.
    host = open(os.path.join(common.REPO, "host", "src", "made_levels.rs"), encoding="utf-8").read()
    assert "third_party/block_compression/src/shader/bc1_to_5.wgsl" in host
    print("check_submodules self-test: ok")
    return 0


def main(argv):
    if argv[:1] == ["--self-test"]:
        return self_test()
    lines = problems(common.REPO)
    for line in lines:
        print(line)
    print("submodules: %s" % ("%d faults" % len(lines) if lines else "each at its pin, with its files"))
    return 1 if lines else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
