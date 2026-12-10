"""The parts that the two cleaning tools share: the walk that never goes through a link, a removal of the
same kind, the processes, the log, the citations and the expiry of the data rule (D71). No entry point:
`clean_merged_worktrees.py` and `clean_results.py` are the tools.

A run or a dump is evidence when a record, a plan page or a commit names it. A run stays whole only on the
keep list, KEEP_LIST (D152). The rest expires:

- a run folder: pictures and captures at PICTURE_DAYS; text and dumps at TEXT_DAYS, or never for a cited run;
- a dump outside a run: at TEXT_DAYS.

The keep list has one line for each kept path, its three fields split by tabs: the full path, the reason and
the date the line was written (YYYY-MM-DD). The reason starts with `open: <id>` (the evidence of an open item),
`tool: <name>` (a tool reads it) or `owner` (the owner's word). A run stays whole when its folder is a path of
the list or lies in one; a set of mgebuilds stays too. Other paths (a file, a folder of E:\\nirender-keep) are no
problem: the tools do not remove them. These lines are problems, and no removal runs while one is there:
- a line without a full path, a reason or a date;
- a path too wide to keep (a drive, a place of runs, dumps, sets or checkouts, or a folder above one): such a line
  would stop the cleaning of a whole place;
- a path that is a link or goes through one: the tools never follow a link, so the line would keep nothing.
A line that starts with `#` is a note. A run on the list in a side worktree stays with its tree:
clean_merged_worktrees.py does not remove that tree, as a copy of the run would not be on the list.
"""
import bisect
import contextlib
import datetime
import ctypes
import ctypes.wintypes as wt
import glob
import importlib.util
import io
import itertools
import json
import os
import re
import stat
import threading
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import common  # noqa: E402
from sets import CURRENT_BAT, MANIFEST, NAME_RE, write_current_bat  # noqa: E402  (the file that names the current set, W500; its home is sets.py, W521)

# The folder of the repositories: the one of the main checkout of this repository, also for a tool of a worktree.
REPOS_ROOT = os.path.dirname(common.main_checkout()) if common.main_checkout() else common.SIBLINGS
KEEP_ROOT = "E:\\nirender-keep"
LOG = os.path.join(KEEP_ROOT, "clean-worktrees.log")
# The docs that cite the runs: those of the docs main checkout (common.find_docs without the key "docs"). A run cited
# only on docs main must stay when the key names a branch tree, and never a stale docs worktree.
DOCS = os.path.join(common.find_docs(common.main_checkout(), None), "docs")
# The notes of the sessions also name runs.
MEMORY = os.path.join(os.path.expanduser("~"), ".claude", "projects", "c--Users-ivan--source-repos-MWSE-MWSE", "memory")
COMMIT_REPOS = [os.path.join(REPOS_ROOT, name) for name in ("nirender-plugin", "MGE-XE-G7-render-link", os.path.join("MWSE", "MWSE"), "moreFPS")]
# The repositories whose worktrees can go: a checkout of each, and the branch that their work merges into.
REPOSITORIES = [("nirender-plugin", "master"), ("MGE-XE-G7-render-link", "feature/wgpu-renderer")]
# The worktrees that lose only their build output.
OUTPUT_ONLY_REPOSITORIES = [os.path.join("MWSE", "MWSE")]
# local.bat of this checkout names the current play set when current.bat of SETS does not (current_set).
PLUGIN_CHECKOUT = os.path.join(REPOS_ROOT, "nirender-plugin")
SETS = os.path.join(KEEP_ROOT, "mgebuilds")
# The WER crash dumps of the runs, one folder for each run under its run folder's name (D94; the
# harness's RUN_DUMPS). The run folder holds the pointer file DUMPS_FILE: a line for each dump,
# its path first, then its bytes and its source, with tabs.
KEPT_DUMPS = os.path.join(KEEP_ROOT, "dumps")
DUMPS_FILE = "dumps.txt"
# The runs that stay whole, each with its reason (D152).
KEEP_LIST = os.path.join(KEEP_ROOT, "keep-runs.txt")
KEEP_REASON = re.compile(r"^(?:(?:open|tool):\s*\S.*|owner\b.*)$")
KEEP_DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
# The places of runs, dumps, sets and checkouts. A keep-list line on one of them, or above one, is a problem.
WIDE_PLACES = (KEEP_ROOT, "E:\\nirender-results", SETS, KEPT_DUMPS, "C:\\tmp\\mwdumps", REPOS_ROOT)
GAME_PROGRAMS = {"morrowind.exe", "numidium.exe", "nirender-host.exe"}
FILE_ATTRIBUTE_REPARSE_POINT = 0x400

# The check cards of the test train name runs too.
CARDS = "C:\\tmp\\coord\\train\\cards"
RUN = re.compile(r"^(\d{8}-\d{6})-.+$")
STAMP = re.compile(r"\d{8}-\d{6}")
# The short form of a run's name, `-HHMMSS-`, with no word character before it. The label may differ.
SHORT_CITATION = re.compile(r"(?<!\w)-\d{6}(?=-)")
DUMP_NUMBER = re.compile(r"(?i)(?:dump|pid)\W{0,3}(\d+)")
# A run of word characters.
WORD_PART = re.compile(r"\w+")
# A place with no word character on either side: where the empty word stands as a word of its own.
WORD_EDGE = re.compile(r"(?<!\w)(?!\w)")
# The read of the evidence goes in parts of READ_CHARACTERS (W744): the text is never whole in memory. Each part
# also holds the last READ_OVERLAP characters of the one before, so that a citation or a word that a cut splits is
# found whole in the next part: longer than any searched word and any citation (a dump number of more digits than
# this would be found cut).
READ_CHARACTERS = 1 << 22
READ_OVERLAP = 1 << 16


def is_word_char(char):
    """True for a character of \\w in a str pattern of re: a letter or a digit in Unicode's sense, or _."""
    return char.isalnum() or char == "_"
EVIDENCE_TEXT = (".md", ".tsv", ".txt", ".py", ".sh", ".lua", ".json", ".csv", ".log", ".toml", ".cdb", ".ps1")
# The docs and the commit messages alone hold more. Less says that a part was not read.
LEAST_EVIDENCE = 10_000_000
LEAST_LABEL = 4
# What a trim of a run takes: pictures, captures and film. The rest stays to the end of the run.
HEAVY_FILES = (".png", ".tga", ".bmp", ".jpg", ".jpeg", ".gif", ".nircap", ".mp4", ".mkv", ".avi", ".webm")
DUMP_FILES = (".dmp", ".mdmp")
GENERIC_DUMPS = {"mwse_minidump", "numidium", "morrowind"}
BUSY_DAYS = 1 / 24
PICTURE_DAYS = 2  # D442 (was 7)
TEXT_DAYS = 30
DUMP_DAYS = TEXT_DAYS
SET_DAYS = 30
# The sealed sets s-<nir8>-<rl8>-<mwse8> (W567 part C, the Coordinator's word): the newest SEALED_NEWEST of those that no
# other reason keeps stay; an uncited other goes SEALED_DAYS after it was made. The f<N> and named folders keep SET_DAYS.
SEALED_NEWEST = 20
SEALED_DAYS = 7


def same_path(path, other):
    return os.path.normcase(os.path.abspath(path)) == os.path.normcase(os.path.abspath(other))


def same_or_under(path, root):
    """True when `path` is `root` or a path below it, on Windows' terms."""
    path, root = os.path.normcase(os.path.abspath(path)), os.path.normcase(os.path.abspath(root))
    return path == root or path.startswith(root.rstrip("\\/") + os.sep)


def is_link_entry(entry):
    """True for a reparse point: a symbolic link or a junction. The walk does not go into it."""
    return bool(entry.stat(follow_symlinks=False).st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT)


def is_link(path):
    return bool(os.lstat(path).st_file_attributes & FILE_ATTRIBUTE_REPARSE_POINT)


def long_path(path):
    """The form of a path that passes MAX_PATH: a target folder holds deeper paths than that."""
    return "\\\\?\\" + os.path.abspath(path)


def short_path(path):
    return path[4:] if path.startswith("\\\\?\\") else path


def walk(root):
    """The facts of a tree by a walk that never goes through a link: (bytes, files, the newest
    time of a write, the reparse points, the folders that could not be read). A tree under EXPORT_PLACES is not
    walked: its facts come from its WizTree export, and with no export it is one folder that could not be read."""
    export = export_of(root)
    if export is not None:
        with contextlib.suppress(NotExported):
            return export.walk(root)
        return 0, 0, 0.0, [], 1
    if needs_export(root):
        return 0, 0, 0.0, [], 1
    size = files = 0
    newest = 0.0
    links = []
    unread = 0
    stack = [long_path(root)]
    while stack:
        folder = stack.pop()
        try:
            with os.scandir(folder) as entries:
                for entry in entries:
                    try:
                        if is_link_entry(entry):
                            links.append(short_path(entry.path))
                        elif entry.is_dir(follow_symlinks=False):
                            stack.append(entry.path)
                        else:
                            info = entry.stat(follow_symlinks=False)
                            size += info.st_size
                            files += 1
                            newest = max(newest, info.st_mtime)
                    except OSError:
                        unread += 1
        except OSError:
            unread += 1
    return size, files, newest, links, unread


def files_in(root):
    """Each file of a tree, never through a link: (path, bytes, the time of its write). A tree under EXPORT_PLACES
    comes from its WizTree export and is not walked (D587); with no export it raises NotExported."""
    export = export_of(root)
    if export is not None:
        return export.files_in(root)
    if needs_export(root):
        raise NotExported("no WizTree export holds %s, and it is not walked (D587)" % root)
    found = []
    stack = [long_path(root)]
    while stack:
        with os.scandir(stack.pop()) as entries:
            for entry in entries:
                if is_link_entry(entry):
                    continue
                if entry.is_dir(follow_symlinks=False):
                    stack.append(entry.path)
                else:
                    info = entry.stat(follow_symlinks=False)
                    found.append((short_path(entry.path), info.st_size, info.st_mtime))
    return found


# ---- the WizTree exports (D587, W565)

# The places whose trees no tool walks: E: is a disk with heads, and the walks of 2026-11-17 took about 30 minutes each
# and held the game (records entry 2732). Their files come from WizTree CSV exports of files and folders (WizTree's
# default export: `WizTree64.exe "<place>" /export="C:\tmp\wiztree-<date>\<name>.csv" /admin=0`). One listing of a
# folder and the read of a file stay; only a walk of a tree goes.
EXPORT_PLACES = [KEEP_ROOT, "E:\\nirender-results"]
EXPORT_GLOB = "C:\\tmp\\wiztree-*\\*.csv"
# What a line of a missing or old export says to do (verdict 664): an export of folders only does not serve.
EXPORT_HELP = ('make a WizTree export of files and folders of each place, WizTree\'s default and not an export of folders '
               'only, in the background with no game: "C:\\Program Files\\WizTree\\WizTree64.exe" "<place>" '
               '/export="C:\\tmp\\wiztree-<date>\\<name>.csv" /admin=0')
# An older export is no ground for a removal: the evidence names it as a problem.
EXPORT_HOURS = 24
FILE_ATTRIBUTE_COMPRESSED = 0x800


class NotExported(OSError):
    """A tree under EXPORT_PLACES that no WizTree export holds: it is not walked (D587)."""


class ExportRow(tuple):
    """A row of an export: (path, folder, bytes, bytes on the disk, time of the write, the attributes)."""
    __slots__ = ()
    path = property(lambda self: self[0])
    folder = property(lambda self: self[1])
    size = property(lambda self: self[2])
    on_disk = property(lambda self: self[3])
    written = property(lambda self: self[4])
    attributes = property(lambda self: self[5])
    is_link = property(lambda self: bool(self[5] & FILE_ATTRIBUTE_REPARSE_POINT))


def export_key(path):
    """A path in the one spelling of the exports: absolute, Windows' case, no separator at the end."""
    return os.path.normcase(os.path.abspath(path)).rstrip("\\/")


def export_time(text):
    """The seconds of a Modified of WizTree, `2026/11/22 19:22:10`, in local time; 0 for an empty field."""
    if not text:
        return 0.0
    return time.mktime((int(text[0:4]), int(text[5:7]), int(text[8:10]), int(text[11:13]), int(text[14:16]), int(text[17:19]), 0, 0, -1))


def export_lines(file):
    """The lines of a WizTree CSV from its header on: the banner line before it is left out (verdict 613)."""
    first = file.readline()
    return itertools.chain([first], file) if first.lstrip('"').startswith("File Name") else file


def export_root(path):
    """The root folder of a WizTree CSV (the folder line first after the header), or None for a file that is no
    export. Reads three lines."""
    import csv

    with contextlib.suppress(OSError, UnicodeDecodeError, ValueError, KeyError, TypeError, StopIteration, csv.Error):
        with open(path, encoding="utf-8-sig", newline="") as file:
            row = next(csv.DictReader(itertools.islice(export_lines(file), 2)))
        return export_key(row["File Name"]) if row["File Name"].endswith(("\\", "/")) else None
    return None


class Export:
    """One WizTree CSV export: its root, the time of its file, and its rows by their folder. An export of folders only
    (WizTree's /exportfiles=0) holds no file: it gives the sizes of folders, and is no list of the files of a tree."""

    def __init__(self, path):
        import csv

        self.path = path
        self.made = os.path.getmtime(path)
        self.rows = {}
        self.children = {}
        self.root = None
        root_files = file_rows = 0
        with open(path, encoding="utf-8-sig", newline="") as file:
            for row in csv.DictReader(export_lines(file)):
                name = row["File Name"]
                folder = name.endswith(("\\", "/"))
                entry = ExportRow((name.rstrip("\\/"), folder, int(row["Size"]), int(row["Allocated"] or 0), export_time(row["Modified"]),
                                   int(row["Attributes"] or 0)))
                key = export_key(entry.path)
                if self.root is None:
                    if not folder:
                        raise ValueError("%s: the first row is no folder" % path)
                    self.root, root_files = key, int(row.get("Files") or 0)
                else:
                    self.children.setdefault(os.path.dirname(key), []).append(entry)
                self.rows[key] = entry
                file_rows += not folder
        if self.root is None:
            raise ValueError("%s: no rows" % path)
        self.folders_only = root_files > 0 and file_rows == 0

    def hours_old(self, now=None):
        return ((now or time.time()) - self.made) / 3600

    def covers(self, path):
        return same_or_under(path, self.root)

    def row(self, path):
        return self.rows.get(export_key(path))

    def tree(self, root):
        """The files and the links of a tree, never through a link. Raises NotExported for a folder that the export
        does not hold (one made after it, or an export of folders only)."""
        key = export_key(root)
        top = self.rows.get(key)
        if self.folders_only or top is None or not top.folder:
            raise NotExported("the WizTree export %s holds no files of %s" % (self.path, root))
        files, links, stack = [], [], [key]
        while stack:
            for entry in self.children.get(stack.pop(), ()):
                if entry.is_link:
                    links.append(entry.path)
                elif entry.folder:
                    stack.append(export_key(entry.path))
                else:
                    files.append(entry)
        return files, links

    def files_in(self, root):
        return [(entry.path, entry.size, entry.written) for entry in self.tree(root)[0]]

    def walk(self, root):
        files, links = self.tree(root)
        return sum(entry.size for entry in files), len(files), max((entry.written for entry in files), default=0.0), links, 0


# The exports in use: None until the first need, then the newest export of each root (use_exports).
EXPORTS = None


def find_exports(pattern=None):
    """The newest WizTree CSV of each root among the files of `pattern` (EXPORT_GLOB), by the file's time."""
    newest = {}
    for path in glob.glob(pattern or EXPORT_GLOB):
        root = export_root(path)
        with contextlib.suppress(OSError):
            made = os.path.getmtime(path)
            if root is not None and (root not in newest or made > newest[root][0]):
                newest[root] = (made, path)
    return [path for _, path in sorted(newest.values())]


def use_exports(paths):
    """Reads the exports of `paths`; the tools take them from here. A file that cannot be read is said and left out."""
    global EXPORTS
    EXPORTS = []
    for path in paths:
        try:
            EXPORTS.append(Export(path))
        except (OSError, ValueError, KeyError, UnicodeDecodeError) as error:
            print("the WizTree export %s cannot be read, and it is not used: %s" % (path, error))
    return EXPORTS


def exports():
    return use_exports(find_exports()) if EXPORTS is None else EXPORTS


def needs_export(path):
    return any(same_or_under(path, place) for place in EXPORT_PLACES)


def export_of(path):
    """The export that holds `path` (the one with the deepest root), or None. Only a path that needs an export loads
    them, so a tool that reads no such path reads no CSV."""
    if not needs_export(path):
        return None
    holding = [export for export in exports() if export.covers(path) and not export.folders_only]
    return max(holding, key=lambda export: len(export.root), default=None)


def export_problems(now=None):
    """What makes the exports no ground for a removal: a place with no export of its files, an export of folders only,
    an export older than EXPORT_HOURS."""
    problems = []
    for place in EXPORT_PLACES:
        holding = [export for export in exports() if export.covers(place)]
        files = [export for export in holding if not export.folders_only]
        if not files:
            problems.append("no WizTree export of the files of %s in %s%s (D587: it is not walked); %s" % (
                place, EXPORT_GLOB, ", only an export of its folders" if holding else "", EXPORT_HELP))
        for export in files:
            if export.hours_old(now) > EXPORT_HOURS:
                problems.append("the WizTree export %s is %.0f hours old, more than %d; %s" % (
                    export.path, export.hours_old(now), EXPORT_HOURS, EXPORT_HELP))
    return problems


def remove_link(path):
    """Removes a reparse point as a link: its target stays. os.rmdir takes a folder link and never goes
    through it, and os.remove a file link."""
    if os.lstat(long_path(path)).st_file_attributes & stat.FILE_ATTRIBUTE_DIRECTORY:
        os.rmdir(long_path(path))
    else:
        os.remove(long_path(path))
    if os.path.lexists(long_path(path)):
        raise OSError("the link %s is still there" % path)


def remove_file(path):
    os.chmod(long_path(path), stat.S_IWRITE)
    os.remove(long_path(path))


def remove_tree(root):
    """Removes a real folder: each file by itself, and each reparse point as a link, so that nothing
    outside the folder changes. Refuses a folder that is itself a link. Returns the links it removed
    (link, target) and the failures (path, error). A failure stops nothing, and what failed stays."""
    if is_link(root):
        raise OSError("%s is a link, and it stays" % root)
    links, failures = [], []

    def empty(folder):
        with os.scandir(folder) as entries:
            found = list(entries)
        for entry in found:
            try:
                if is_link_entry(entry):
                    link = short_path(entry.path)
                    target = os.path.realpath(link)
                    remove_link(link)
                    links.append((link, target))
                elif entry.is_dir(follow_symlinks=False):
                    empty(entry.path)
                    os.rmdir(entry.path)
                else:
                    os.chmod(entry.path, stat.S_IWRITE)
                    os.remove(entry.path)
            except OSError as error:
                failures.append((short_path(entry.path), str(error)))

    try:
        empty(long_path(root))
        os.rmdir(long_path(root))
    except OSError as error:
        failures.append((root, str(error)))
    return links, failures


def log_line(text, apply):
    print(text, flush=True)
    if apply:
        with open(LOG, "a", encoding="utf-8") as file:
            file.write(time.strftime("%Y-%m-%d %H:%M:%S ") + text + "\n")


def gigabytes(size):
    return "%.1f GB" % (size / 1e9)


# ---- processes


class PROCESS_BASIC_INFORMATION(ctypes.Structure):
    _fields_ = [("reserved1", ctypes.c_void_p), ("peb", ctypes.c_void_p), ("reserved2", ctypes.c_void_p * 2), ("pid", ctypes.c_void_p), ("reserved3", ctypes.c_void_p)]


def current_folder(pid):
    """The current folder of a process by its process block, or None when it cannot be read. For a
    32-bit process (the game, a shell) the 32-bit block has it."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    ntdll = ctypes.WinDLL("ntdll")
    kernel.OpenProcess.restype = wt.HANDLE
    kernel.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
    kernel.ReadProcessMemory.argtypes = [wt.HANDLE, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)]
    kernel.CloseHandle.argtypes = [wt.HANDLE]
    ntdll.NtQueryInformationProcess.argtypes = [wt.HANDLE, ctypes.c_int, ctypes.c_void_p, wt.ULONG, ctypes.POINTER(wt.ULONG)]
    # PROCESS_QUERY_INFORMATION | PROCESS_VM_READ
    handle = kernel.OpenProcess(0x400 | 0x10, False, pid)
    if not handle:
        return None

    def read(address, size):
        buffer = ctypes.create_string_buffer(size)
        done = ctypes.c_size_t()
        if not kernel.ReadProcessMemory(handle, address, buffer, size, ctypes.byref(done)) or done.value != size:
            raise OSError("no read")
        return buffer.raw

    try:
        wow64 = ctypes.c_void_p()
        got = wt.ULONG()
        # ProcessWow64Information: the address of the 32-bit block.
        if ntdll.NtQueryInformationProcess(handle, 26, ctypes.byref(wow64), ctypes.sizeof(wow64), ctypes.byref(got)) != 0:
            return None
        if wow64.value:
            parameters = int.from_bytes(read(wow64.value + 0x10, 4), "little")
            length = int.from_bytes(read(parameters + 0x24, 2), "little")
            text = int.from_bytes(read(parameters + 0x28, 4), "little")
        else:
            basic = PROCESS_BASIC_INFORMATION()
            if ntdll.NtQueryInformationProcess(handle, 0, ctypes.byref(basic), ctypes.sizeof(basic), ctypes.byref(got)) != 0:
                return None
            parameters = int.from_bytes(read(basic.peb + 0x20, 8), "little")
            length = int.from_bytes(read(parameters + 0x38, 2), "little")
            text = int.from_bytes(read(parameters + 0x40, 8), "little")
        return read(text, length).decode("utf-16-le", errors="replace")
    except OSError:
        return None
    finally:
        kernel.CloseHandle(handle)


def processes():
    """Each process with its program, command line and current folder: dicts, and how many
    processes gave no current folder."""
    # The creation time as a number (Windows file time, UTC), 0 when Windows gives none.
    command = ("Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine,"
               "@{n='Created';e={if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { 0 }}} | ConvertTo-Json -Compress")
    result = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", command], capture_output=True, text=True, encoding="utf-8", errors="replace")
    found = []
    unread = 0
    for row in json.loads(result.stdout):
        folder = current_folder(row["ProcessId"])
        unread += folder is None
        found.append({"pid": row["ProcessId"], "parent": row["ParentProcessId"], "created": row["Created"] or 0, "name": row["Name"] or "",
                      "exe": row["ExecutablePath"] or "", "command": row["CommandLine"] or "", "cwd": folder or ""})
    return found, unread


def own_line(running, pid):
    """This process and those that started it: the shell that runs this tool does not use a tree. Windows gives the id
    of an ended process to a new process, so a parent id can name a stranger: the line ends at a process that was
    created after its child, or whose time is not known."""
    by_id = {process["pid"]: process for process in running}
    line = {pid}
    while pid in by_id:
        child = by_id[pid]
        parent = by_id.get(child.get("parent"))
        if parent is None or parent["pid"] in line:
            break
        if not (parent.get("created") and child.get("created") and parent["created"] <= child["created"]):
            break
        line.add(parent["pid"])
        pid = parent["pid"]
    return line


def users_of(tree_path, running, skip=None):
    """The processes that use a tree, by name and id. `skip` holds the process ids to leave out: by default this process.
    The command line of a process that started this tool names the tree when it gives the tree's path (--name), so for
    those processes only the program and the current folder count. A shell whose current folder is in the tree still
    uses it."""
    skip = {os.getpid()} if skip is None else skip
    starters = own_line(running, os.getpid())
    users = []
    for process in running:
        if process["pid"] in skip:
            continue
        slashes = os.path.normcase(os.path.abspath(tree_path)).replace("\\", "/")
        shell_form = "/" + slashes[0] + slashes[2:]
        command = os.path.normcase(process["command"]).replace("\\", "/")
        in_command = process["pid"] not in starters and re.search("(?:" + re.escape(slashes) + "|" + re.escape(shell_form) + r")(?=[/\"' ]|$)", command) is not None
        if in_command or (process["exe"] and same_or_under(process["exe"], tree_path)) or (process["cwd"] and same_or_under(process["cwd"], tree_path)):
            users.append("%s %d" % (process["name"], process["pid"]))
    return users


def games_in(running):
    return sorted({"%s %d" % (p["name"], p["pid"]) for p in running if p["name"].lower() in GAME_PROGRAMS})


# ---- git


def git(tree, *args):
    # A hook of git sets GIT_DIR, which turns each command to the repository of that hook.
    clean = {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}
    return subprocess.run(["git", "-C", tree, *args], capture_output=True, text=True, encoding="utf-8", errors="replace", env=clean)


def worktrees_of(repository):
    """The worktrees of a repository: dicts with `path`, `branch`, `head`, `locked` and `lock_reason`
    (the words of `git worktree lock --reason`, empty when none were given)."""
    trees = []
    current = None
    for line in git(repository, "worktree", "list", "--porcelain").stdout.splitlines():
        if line.startswith("worktree "):
            # Git lists its main worktree first.
            current = {"path": os.path.abspath(line[9:]), "main": not trees, "branch": None, "head": "", "locked": False, "lock_reason": "", "prunable": False}
            trees.append(current)
        elif line.startswith("HEAD "):
            current["head"] = line[5:]
        elif line.startswith("branch "):
            current["branch"] = line[7:].removeprefix("refs/heads/")
        elif line.startswith("locked"):
            current["locked"] = True
            current["lock_reason"] = line[6:].strip()
        elif line.startswith("prunable"):
            current["prunable"] = True
    return trees


def project_trees():
    """Each worktree of the project's repositories that exists: (path, is it only for its build output)."""
    trees = {}
    for names, output_only in (([name for name, _ in REPOSITORIES], False), (OUTPUT_ONLY_REPOSITORIES, True)):
        for name in names:
            for tree in worktrees_of(os.path.join(REPOS_ROOT, name)):
                if os.path.isdir(tree["path"]):
                    trees[os.path.normcase(tree["path"])] = (tree["path"], output_only)
    return sorted(trees.values())


# ---- the play sets


def set_number(name):
    """The number of a set or of a play set's folder: f195 and play195 give 195, and any other name None."""
    match = re.fullmatch(r"(?:f|play[-_]?)(\d+)", name, re.I)
    return int(match.group(1)) if match else None


def mge_build_of(path):
    """The value of the first `set "MGE_BUILD=..."` line of the batch file `path`, or None (no file, no line)."""
    try:
        with open(path, encoding="utf-8", errors="replace") as file:
            found = re.search(r'^set "MGE_BUILD=([^"\r\n]*)"', file.read(), re.MULTILINE)
    except OSError:
        return None
    return found.group(1) if found else None


def current_set(checkout=None, sets=None):
    """The name of the current set: the one that current.bat of SETS names (deploy_rest.py writes it after each deploy that
    keeps a set, make_play_set.py after each set that passes, and the owner's local.bat calls it, W500), else the one that local.bat names, else None (then no set goes).
    A current.bat with no MGE_BUILD line, or that names no set folder of SETS, is passed over with a line, and local.bat
    decides as before."""
    sets = SETS if sets is None else sets
    bat = os.path.join(sets, CURRENT_BAT)
    named = mge_build_of(bat)
    if named is not None:
        name = os.path.basename(named.rstrip("\\/"))
        if name and os.path.isdir(os.path.join(sets, name)):
            return name
        print("current set: %s names %r, which is no set folder of %s; local.bat decides" % (bat, named, sets), flush=True)
    elif os.path.exists(bat):
        print("current set: %s has no MGE_BUILD line; local.bat decides" % bat, flush=True)
    named = mge_build_of(os.path.join(checkout or PLUGIN_CHECKOUT, "local.bat"))
    if named is None:
        return None
    return os.path.basename(named.rstrip("\\/")) or None


def kept_set_numbers(current, names):
    """The numbers of the current play set and of the one before it among `names`, or an empty set
    when local.bat names no numbered set: then no play set is old."""
    number = set_number(current) if current else None
    if number is None:
        return set()
    before = [found for found in map(set_number, names) if found is not None and found < number]
    return {number, max(before)} if before else {number}


def set_made(sets, name):
    """The time (seconds) when the sealed set `name` of `sets` was made, from its manifest's "made" (W521), or None: a
    folder f<N> and a set whose manifest does not read have none."""
    if not NAME_RE.fullmatch(name):
        return None
    try:
        with open(os.path.join(sets, name, MANIFEST), encoding="utf-8") as file:
            return datetime.datetime.fromisoformat(json.load(file)["made"]).timestamp()
    except (OSError, ValueError, KeyError, TypeError):
        return None


def kept_set_names(current, names, made=lambda name: None):
    """The names of the sets that stay as the current one and the one before (D 2.5). A sealed set has no number: the
    one before it is the newest sealed set made before it (`made` gives a set's time, `set_made`), else the highest f<N>,
    as every f<N> is older than every sealed set. Any other current set with no number stays by its name, and the
    highest number counts as the one before."""
    current_made = made(current)
    if current_made is not None:
        earlier = [(when, name) for when, name in ((made(name), name) for name in names) if when is not None and when < current_made]
        if earlier:
            return {current, max(earlier)[1]}
    number = set_number(current)
    numbered = [(found, name) for found, name in ((set_number(name), name) for name in names) if found is not None and (number is None or found < number)]
    return {current, max(numbered)[1]} if numbered else {current}


def old_play_set(path, kept):
    """True for a tree of a numbered play set older than the two that stay: C:\\tmp\\play185\\x. The rolling trees of
    C:\\tmp\\playset have no number and stay."""
    if not kept:
        return False
    for part in os.path.abspath(path).split(os.sep):
        number = set_number(part) if part.lower().startswith("play") else None
        if number is not None:
            return number < min(kept)
    return False


# ---- the citations


def evidence_folders():
    """The folders whose text names runs. Not the copies of runs, not the sets and not the runs' dumps: a run's log
    names its own folder, and that is no citation. A folder that is missing shows in the load."""
    folders = [DOCS, MEMORY, CARDS]
    try:
        with os.scandir(KEEP_ROOT) as entries:
            folders += sorted(entry.path for entry in entries if entry.is_dir(follow_symlinks=False) and not is_link_entry(entry) and not entry.name.startswith("runs-") and entry.path not in (SETS, KEPT_DUMPS))
    except OSError:
        folders.append(KEEP_ROOT)
    return folders


def keep_key(path):
    """A path of the keep list in one spelling: absolute, Windows' case and separators."""
    return os.path.normcase(os.path.normpath(path))


def too_wide_to_keep(path):
    """Why a path of the keep list would keep the runs of a whole place, or None. Such a line would stop the cleaning of
    that place without a word: a drive, a place of runs, dumps or sets or a folder above one, a `results` folder, a
    `runs-*` or `full-dumps-*` copy, or a folder that holds a `results` folder (a checkout)."""
    path = os.path.normpath(path)
    name = os.path.basename(path).lower()
    if os.path.dirname(path) == path:
        return "a drive"
    for place in WIDE_PLACES:
        if same_or_under(place, path):
            return "the place %s or a folder above it" % place
    if name == "results" or name.startswith(("runs-", "full-dumps-")):
        return "a folder of runs"
    if os.path.isdir(os.path.join(path, "results")):
        return "a folder that holds a results folder"
    return None


def through_link(path):
    """The first link (a junction or a symbolic link) on a path, from its drive down, or None. The tools never go
    through a link, so a line that names one or a path inside one keeps nothing."""
    path = os.path.normpath(path)
    parts = []
    while os.path.dirname(path) != path:
        parts.append(path)
        path = os.path.dirname(path)
    for part in reversed(parts):
        try:
            if is_link(part):
                return part
        except OSError:
            return None
    return None


def read_keep_list(path=KEEP_LIST):
    """The paths on the keep list, in `keep_key` spelling, each with its line ("line N: text"), and the list's problems:
    a line without a full path, a reason or a date, a path too wide to keep or through a link, or a file that cannot
    be read. No file is an empty list. A byte order mark is read as none."""
    try:
        with open(long_path(path), encoding="utf-8-sig", errors="replace") as file:
            lines = file.read().splitlines()
    except FileNotFoundError:
        return {}, []
    except OSError as error:
        return {}, ["the keep list cannot be read: %s (%s)" % (path, error)]
    kept, problems = {}, []
    for number, line in enumerate(lines, 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        fields = [field.strip() for field in line.split("\t")]
        kept_path = fields[0]
        reason = fields[1] if len(fields) > 1 else ""
        date = fields[2] if len(fields) > 2 else ""
        where = "the keep list, line %d" % number
        if len(fields) > 3:
            problems.append("%s: more than three fields (path, reason, date): %s" % (where, line))
        elif not os.path.isabs(kept_path) or not os.path.splitdrive(kept_path)[0]:
            problems.append("%s: no full path first: %s" % (where, line))
        elif not KEEP_REASON.match(reason):
            problems.append("%s: no reason (open: <id> | tool: <name> | owner) second: %s" % (where, line))
        elif not KEEP_DATE.match(date):
            problems.append("%s: no date (YYYY-MM-DD) third: %s" % (where, line))
        elif too_wide_to_keep(kept_path):
            problems.append("%s: the path is too wide to keep (%s): %s" % (where, too_wide_to_keep(kept_path), line))
        elif through_link(kept_path):
            problems.append("%s: the path goes through a link, %s, which the tools never follow; name the real path, %s: %s" % (where, through_link(kept_path), os.path.realpath(kept_path), line))
        else:
            kept[keep_key(kept_path)] = "line %d: %s" % (number, line.replace("\t", " | "))
    return kept, problems


class TextRead:
    """One read of the evidence text, part by part (W744): the citations of runs and dumps, the number of characters,
    and which of `words` the text holds as a word of its own, (?<!\\w)word(?!\\w). `add` takes the text in its order,
    in pieces of any size; `finish` ends the read."""

    def __init__(self, words=()):
        self.stamps, self.shorts, self.dump_numbers = set(), set(), set()
        self.found = set()
        self.characters = 0
        # The words by their first run of word characters and by their length. A word stands in the text only where its
        # first run stands as a whole run. A word that starts with no word character is looked for by itself, and the
        # empty word by WORD_EDGE.
        self.by_run = {}
        self.loose = set()
        self.empty = "" in words
        for word in words:
            first = WORD_PART.match(word)
            if first:
                self.by_run.setdefault(first.group(), {}).setdefault(len(word), set()).add(word)
            elif word:
                self.loose.add(word)
        self.waiting, self.waiting_size = [], 0
        # The end of the part before, and where a match may start in the next part: 0 at the start of the text, else 1
        # (the first character of the carry only shows what stands before the second).
        self.carry, self.begin = "", 0
        # Where the parts read so far end in the text, and for each citation pattern where its last match ended: a
        # search of the whole text finds no match that overlaps the one before, so neither does the next part.
        self.part_end = 0
        self.resume = {STAMP: 0, SHORT_CITATION: 0, DUMP_NUMBER: 0}

    def add(self, text):
        self.characters += len(text)
        self.waiting.append(text)
        self.waiting_size += len(text)
        if self.waiting_size >= READ_CHARACTERS:
            self.read_part(last=False)

    def finish(self):
        self.read_part(last=True)
        return self

    def read_part(self, last):
        new = "".join(self.waiting)
        part = self.carry + new
        self.waiting, self.waiting_size = [], 0
        self.search(part, self.part_end - len(self.carry), self.begin, last)
        self.part_end += len(new)
        if len(part) > READ_OVERLAP:
            self.carry, self.begin = part[-READ_OVERLAP:], 1
        else:
            self.carry = part

    def search(self, part, start, begin, last):
        """The matches in `part`, which starts at `start` in the text, from `begin`. A match that reaches the end of a
        part that is not the last may be cut there, and is left for the next part, which repeats the end of this one."""
        size = len(part)

        def whole(stop):
            return last or stop < size

        for pattern, found in ((STAMP, self.stamps), (SHORT_CITATION, self.shorts), (DUMP_NUMBER, self.dump_numbers)):
            for match in pattern.finditer(part, max(begin, self.resume[pattern] - start)):
                if not whole(match.end()):
                    break
                found.add(match.group(match.re.groups))
                self.resume[pattern] = start + match.end()
        if self.by_run:
            present = self.by_run.keys() & set(WORD_PART.findall(part, begin))
            if present:
                runs = re.compile(r"(?<!\w)(?:%s)(?!\w)" % "|".join(map(re.escape, present)))
                for match in runs.finditer(part, begin):
                    self.match_words(part, match.start(), match.group(), whole)
        for word in list(self.loose):
            at = part.find(word, begin)
            while at >= 0:
                stop = at + len(word)
                if whole(stop) and (at == 0 or not is_word_char(part[at - 1])) and (stop == size or not is_word_char(part[stop])):
                    self.found.add(word)
                    self.loose.discard(word)
                    break
                at = part.find(word, at + 1)
        if self.empty:
            for match in WORD_EDGE.finditer(part, begin):
                if whole(match.start()):
                    self.found.add("")
                    self.empty = False
                    break

    def match_words(self, part, start, run, whole):
        """The words that begin with the whole run `run` at `start`."""
        lengths = self.by_run.get(run)
        if lengths is None:
            return
        for length in list(lengths):
            stop = start + length
            if stop > len(part) or not whole(stop) or (stop < len(part) and is_word_char(part[stop])):
                continue
            word = part[start:stop]
            if word in lengths[length]:
                self.found.add(word)
                lengths[length].discard(word)
                if not lengths[length]:
                    del lengths[length]
        if not lengths:
            del self.by_run[run]


class NotAnswered(LookupError):
    """A question to a loaded Evidence that the read did not answer, as it was not asked inside `recording()`. A folder
    or a file that appears between the recording plan and the second plan (a set build, a new run, a new dump) gives
    one, and so does a question that a code path forgot to record. A caller catches it only around the one question
    about the thing that it listed; that thing stays, with `not_answered_line`."""


def not_answered_line(path):
    """The line of a set, run or dump that the read of the evidence did not answer for: it stays."""
    return "not answered by the read of the evidence (it appeared during the cleaning), and it stays: %s" % path


class Evidence:
    """What the docs, the notes, the accepted baselines and the commit messages name, and the runs of the keep list.

    The text is never held whole (W744: 2.7 GB of text took 10 GB as one str and hours of searches). A tool asks its
    questions first inside `recording()`, where each answer is False, so that it asks every question that a True could
    lead to. Then `read()` reads the text once, part by part, and answers them. A question that the read did not answer
    raises: a False there could remove what a citation keeps. An Evidence made from a text (the tests, the records of
    clean_merged_worktrees.py) holds its text, is read at once and reads its text again for each new word."""

    def __init__(self, text="", problems=(), kept=(), sources=None, least=0):
        # The text of an Evidence made from a text; None for one of `load`, whose text is in `sources`.
        self.text = text if sources is None else None
        # The parts of the text in their order, joined by "\n": ("text", str), ("file", path), or ("problem", text) for
        # a part that could not be listed, so that the problems keep the order of the parts.
        self.sources = [("text", text)] if sources is None else sources
        self.least = least
        self.given_problems = list(problems)
        # Why the text may lack a citation, or the keep list a run. A removal must not run on it: every run
        # would read as uncited, or a kept run as not kept.
        self.problems = list(problems)
        # The kept paths, each with its line of the list; a plain set of paths (the tests) gets the path as its line.
        lines = kept if isinstance(kept, dict) else {path: path for path in kept}
        self.kept = {keep_key(path): line for path, line in lines.items()}
        self.stamps, self.shorts, self.dump_numbers = set(), set(), set()
        self.characters = 0
        self.answers = {}
        self.asked = set()
        self.is_recording = False
        self.is_read = False
        if self.text is not None:
            self.read()

    @classmethod
    def load(cls, folders=None, names=None, repos=COMMIT_REPOS, least=LEAST_EVIDENCE, keep_list=KEEP_LIST):
        """The list of the text of each folder and each commit message, and the keep list. `names` are folders whose own
        name counts too. Reads no file of the folders: `read` does."""
        folders = evidence_folders() if folders is None else folders
        names = glob.glob(os.path.join(KEEP_ROOT, "baseline-*")) + glob.glob(os.path.join(KEEP_ROOT, "gate-*")) if names is None else names
        # The name of a baseline can hold the set that it needs: baseline-accepted-20261102-f194.
        sources = [("text", os.path.basename(name)) for name in names]
        # The folders on E come from the WizTree exports: with no export, an old one or one of folders only, the text
        # may lack a citation (D587, W565).
        problems = export_problems() if any(needs_export(folder) for folder in folders) else []
        sources += [("problem", problem) for problem in problems]
        for folder in folders:
            try:
                found = files_in(folder)
            except NotExported as error:
                if not any("no WizTree export" in problem for problem in problems):
                    sources.append(("problem", "a folder cannot be read: %s (%s)" % (folder, error)))
                continue
            except OSError as error:
                sources.append(("problem", "a folder cannot be read: %s (%s)" % (folder, error)))
                continue
            sources += [("file", path) for path, _, _ in found if path.lower().endswith(EVIDENCE_TEXT) and os.sep + ".git" + os.sep not in path]
        for repo in repos:
            log = git(repo, "log", "--all", "--format=%B") if os.path.isdir(repo) else None
            if log is None or log.returncode != 0 or not log.stdout.strip():
                sources.append(("problem", "no commit messages from %s" % repo))
            else:
                sources.append(("text", log.stdout))
        kept, keep_problems = read_keep_list(keep_list)
        return cls(None, keep_problems, kept, sources, least)

    @contextlib.contextmanager
    def recording(self):
        """Each question inside answers False and is kept for `read`."""
        self.is_recording = True
        try:
            yield self
        finally:
            self.is_recording = False

    def read(self):
        """Reads the text once: the citations, the number of characters, the answers to the questions asked inside
        `recording()`, and the problems of the read. Returns self."""
        reading, problems = self.read_text(self.asked)
        self.stamps, self.shorts, self.dump_numbers = reading.stamps, reading.shorts, reading.dump_numbers
        self.characters = reading.characters
        if self.characters < self.least:
            problems.append("only %d characters of text, and at least %d are expected" % (self.characters, self.least))
        self.problems = problems + self.given_problems
        self.answers.update((word, word in reading.found) for word in self.asked)
        self.asked = set()
        self.is_read = True
        return self

    def read_text(self, words):
        """A TextRead of the whole text for `words`, and the problems of the parts in their order."""
        reading, problems, joined = TextRead(words), [], False
        for kind, value in self.sources:
            if kind == "problem":
                problems.append(value)
                continue
            if kind == "text":
                reading.add("\n" if joined else "")
                reading.add(value)
                joined = True
                continue
            try:
                file = open(long_path(value), encoding="utf-8", errors="replace")
            except OSError as error:
                problems.append("a file cannot be read: %s (%s)" % (value, error))
                continue
            with file:
                reading.add("\n" if joined else "")
                joined = True
                try:
                    for chunk in iter(lambda: file.read(READ_CHARACTERS), ""):
                        reading.add(chunk)
                except OSError as error:
                    problems.append("a file cannot be read: %s (%s)" % (value, error))
        return reading.finish(), problems

    def check_read(self):
        if not self.is_read and not self.is_recording:
            raise RuntimeError("the evidence is not read: ask the questions inside recording(), then read()")

    def keeps(self, path):
        """True for a path that the keep list names, or that lies in a folder that it names."""
        return self.kept_line(path) is not None

    def kept_line(self, path):
        """The line of the keep list that keeps a path, or None."""
        return next((line for kept, line in self.kept.items() if same_or_under(path, kept)), None)

    def cites_run(self, name):
        """A full citation counts by its date and time, as a record can shorten the label. A short
        citation counts by its time alone: a false keep costs little, and a false removal loses evidence."""
        if self.is_recording:
            return False
        self.check_read()
        return name[:15] in self.stamps or name[8:15] in self.shorts

    def cites_word(self, word):
        """True when the text holds this name as a word of its own, (?<!\\w)word(?!\\w): f94 is not in f945 or xf94."""
        if word in self.answers:
            return self.answers[word]
        if self.is_recording:
            self.asked.add(word)
            return False
        self.check_read()
        if self.text is None:
            raise NotAnswered("the read of the evidence did not answer %r: ask it inside recording() before read()" % word)
        self.answers[word] = word in self.read_text({word})[0].found
        return self.answers[word]

    def cites_dump(self, path):
        """True when the text names a dump by its file, its name with no extension, or the number
        of its process beside the word dump or pid. The name of a mini dump is the same in each run, and says nothing."""
        stem = os.path.splitext(os.path.basename(path))[0]
        if stem.lower() in GENERIC_DUMPS:
            return False
        if self.cites_word(stem):
            return True
        number = re.search(r"[.-](\d+)$", stem)
        return number is not None and number.group(1) in self.dump_numbers

    def cites_run_with(self, name, files):
        """True when the text names a run, or a dump among its files: (path, bytes, time)."""
        return self.cites_run(name) or any(file[0].lower().endswith(DUMP_FILES) and self.cites_dump(file[0]) for file in files)

    def label_only(self, name):
        """True for an uncited run whose label the text holds: a record that may mean it, with no time to prove it."""
        label = name[16:]
        return len(label) >= LEAST_LABEL and not self.cites_run(name) and self.cites_word(label)


# ---- the expiry


def is_heavy(name):
    """True for a file that a trim takes: a picture, a capture or a film. All else lives as long as its run."""
    return name.lower().endswith(HEAVY_FILES)


def run_age_days(name, now):
    """The age of a run from its folder name, or None for a folder that is no run."""
    match = RUN.match(name)
    if not match:
        return None
    try:
        return (now - time.mktime(time.strptime(match.group(1), "%Y%m%d-%H%M%S"))) / 86400
    except ValueError:
        return None


def run_treatment(age_days, cited, kept=False):
    """What happens to a run folder: "kept", "running" and "young" stay whole, "trim" loses its pictures,
    "expired" goes. A citation keeps the text only: a cited run stays trimmed and never expires."""
    if kept:
        return "kept"
    if age_days < BUSY_DAYS:
        return "running"
    if age_days < PICTURE_DAYS:
        return "young"
    if cited or age_days < TEXT_DAYS:
        return "trim"
    return "expired"


def set_treatment(age_days, cited, kept, used, current_known=True, sealed=False, pair=False, newest=False):
    """What happens to a set of mgebuilds: "stay" with the reason, or "go". With no current set known, no set goes.
    `sealed`: a sealed set (W567 part C), whose age counts from its making: it stays as the set of a kept merge-step
    pair (`pair`) or as one of the newest SEALED_NEWEST of the rest (`newest`), else for SEALED_DAYS. Every other set
    stays for SET_DAYS. `age_days` None: the age is not known, and the set stays."""
    if not current_known:
        return "stay: current.bat, else local.bat, names no set that is here"
    if kept:
        return "stay: the current play set or the one before"
    if used:
        return "stay: in use"
    if cited:
        return "stay: cited"
    if pair:
        return "stay: the set of a kept merge-step pair"
    if newest:
        return "stay: one of the newest %d sealed sets" % SEALED_NEWEST
    if age_days is None:
        return "stay: its age is not known"
    days = SEALED_DAYS if sealed else SET_DAYS
    if age_days < days:
        return "stay: younger than %d days" % days
    return "go"


# The folder of slot.py (the docs checkout of the tools), and the lease of a cleaner's reservation of the game, which a
# thread renews while the cleaner works (D437): the bound when a run dies, as a run ends its reservation at once (W363).
HARNESS = common.docs_place("docs", "scripts", "test-harness-2026-10-03")
RESERVE_MINUTES = 10
RENEW_SECONDS = 120


class GameNotFree(Exception):
    """The game slot cannot be kept free for a cleaning with --apply (W363)."""


def load_slot_tool(harness=None):
    """slot.py of the docs checkout (`HARNESS`) as a module of its own, or None when there is none. slot.py reads its
    state folder when it loads."""
    path = os.path.join(harness or HARNESS, "slot.py")
    if not os.path.isfile(path):
        return None
    spec = importlib.util.spec_from_file_location("slot_of_the_cleaner", path)
    slots = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(slots)
    return slots


@contextlib.contextmanager
def game_kept_free(tool, slots=None):
    """Keeps every new take of the game slot out while a cleaning with --apply runs, the take of the cleaner's own
    session too: `reserve game --all-sessions` with the tool's label, ended on every exit path (W363). A game hold that
    runs no game lapses after 15 minutes, and a queued game could then start in the middle of the cleaning. Raises
    GameNotFree when there is no slot.py or it has no such reservation, when a reservation of the game runs (it may be
    the owner's quiet window, which the end of this one must not end), and when a game hold stands (a reservation does
    not stop a holder). With the enforcement of the slots off it keeps nothing, and gives None for the label."""
    slots = slots or load_slot_tool()
    if slots is None:
        raise GameNotFree("there is no slot.py in %s, so the run cannot keep the game slot free" % HARNESS)
    if not slots.enforcing():
        yield None
        return
    if not hasattr(slots, "ALL_SESSIONS"):
        raise GameNotFree("the slot.py in %s has no reservation for all sessions (W363)" % os.path.dirname(slots.__file__))

    label = "%s: E: cleanup, pid %d" % (tool, os.getpid())
    try:
        reservation = slots.live_reservation("game", time.time())
        if reservation is not None:
            raise GameNotFree("the game slot is reserved by %s" % slots.describe_reservation(reservation))
        reply = slots.reserve("game", label, time.time() + RESERVE_MINUTES * 60, all_sessions=True)
    except slots.StateError as error:
        raise GameNotFree("the state of the slots cannot be read now: %s" % error) from error
    if reply.code != slots.DONE:
        raise GameNotFree(reply.text.splitlines()[0])
    log_line("the game slot is reserved for this run: %s, for %d minutes, renewed every %d s" % (label, RESERVE_MINUTES, RENEW_SECONDS), True)

    stop = threading.Event()
    renewer = threading.Thread(target=renew_reservation, args=(slots, label, stop), name="reservation renewer", daemon=True)
    renewer.start()
    try:
        try:
            holder = slots.read_record(slots.holder_path("game"), slots.Holder)
            stands = holder is not None and slots.in_force(holder, time.time())
        except slots.StateError as error:
            raise GameNotFree("the state of the slots cannot be read now: %s" % error) from error
        if stands:
            raise GameNotFree("the game slot is held by %s, and a holder may start a game" % slots.describe_holder(holder))
        yield label
    finally:
        stop.set()
        renewer.join()
        end_reservation(slots, label)


def renew_reservation(slots, label, stop, every=RENEW_SECONDS):
    """Renews the cleaner's reservation of the game every `every` seconds until `stop` is set: a reservation by the same
    label for all sessions replaces its own. A renewal that fails is logged; the next one tries again. A reservation
    that is no longer the cleaner's (another session ended it) is not made again: the renewals stop."""
    while not stop.wait(every):
        try:
            live = slots.live_reservation("game", time.time())
            if live is None or live.who != label:
                log_line("the reservation of the game is no longer this run's; the renewals stop", True)
                return
            reply = slots.reserve("game", label, time.time() + RESERVE_MINUTES * 60, all_sessions=True)
            failure = None if reply.code == slots.DONE else reply.text.splitlines()[0]
        except (slots.StateError, OSError) as error:
            failure = str(error)
        if failure:
            log_line("the renewal of the reservation failed: %s" % failure, True)


def end_reservation(slots, label, tries=5):
    """Ends the cleaner's reservation of the game. A busy state is asked again; a reservation that stays ends at its
    time, and the line says how to end it at once."""
    for attempt in range(tries):
        try:
            log_line(slots.unreserve("game", all_sessions_label=label).text.splitlines()[0], True)
            return
        except (slots.StateError, OSError) as error:
            failure = error
            if attempt + 1 < tries:
                time.sleep(1)
    log_line("THE RESERVATION STAYS until its time (at most %d minutes): %s. To end it: slot.py unreserve game --all-sessions \"%s\"" % (RESERVE_MINUTES, failure, label), True)


def self_test_game_kept_free(harness=None):
    """The reservation of the game for a cleaning (W363), with slot.py on a scratch state. A slot.py from before W363 is
    skipped with a line: the docs commit of W363 comes first."""
    names = ("SLOT_DIR", "CLAUDE_CODE_SESSION_ID", "SLOT_OVERRIDE", "SLOT_GAME_IMAGE", "SLOT_COMPILERS", "SLOT_REPLAY_IMAGE",
             "SLOT_PROJECT_FOLDERS", "SLOT_FREE_MEMORY_GB")
    saved = {name: os.environ.get(name) for name in names}
    saved_log = globals()["LOG"]
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as state:
        os.environ.update(SLOT_DIR=state, CLAUDE_CODE_SESSION_ID="cleaner-self-test", SLOT_GAME_IMAGE="no-such-program.exe",
                          SLOT_COMPILERS="no-such-program.exe", SLOT_REPLAY_IMAGE="no-such-program.exe", SLOT_PROJECT_FOLDERS="",
                          SLOT_FREE_MEMORY_GB="64")
        os.environ.pop("SLOT_OVERRIDE", None)
        globals()["LOG"] = os.path.join(state, "clean.log")
        try:
            slots = load_slot_tool(harness)
            if slots is None or not hasattr(slots, "ALL_SESSIONS"):
                print("skipped: the reservation of the game (W363): the slot.py in %s has no --all-sessions" % (harness or HARNESS))
                return

            def refusal():
                try:
                    with game_kept_free("test.py", slots):
                        pass
                except GameNotFree as error:
                    return str(error)
                return None

            # With the enforcement off nothing is kept, and nothing is reserved.
            with game_kept_free("test.py", slots) as label:
                assert label is None and slots.live_reservation("game", time.time()) is None
            slots.set_enforcement("on")

            # The run's own session cannot take the game while the run holds the reservation.
            with game_kept_free("test.py", slots) as label:
                assert label == "test.py: E: cleanup, pid %d" % os.getpid(), label
                reply = slots.take("game", "X: game")
                assert reply.code == slots.QUEUED and "reserved by " + label in reply.text, reply.text
                slots.leave("game", "X: game")
            # The null: after the run the same take passes.
            assert slots.live_reservation("game", time.time()) is None
            assert slots.take("game", "X: game").code == slots.DONE
            slots.release("game", "X: game")

            # The lease is short, and a renewal moves its end later while the run works (D437).
            with game_kept_free("test.py", slots) as label:
                first = slots.live_reservation("game", time.time()).until
                assert first <= time.time() + RESERVE_MINUTES * 60 + 1, first
                stop = threading.Event()
                renewer = threading.Thread(target=renew_reservation, args=(slots, label, stop, 0.05), daemon=True)
                renewer.start()
                time.sleep(0.3)
                stop.set()
                renewer.join()
                assert slots.live_reservation("game", time.time()).until > first
                # Another session ends the reservation: the renewal does not make it again (the Reviewer's verdict 392).
                slots.unreserve("game", all_sessions_label=label)
                stop = threading.Event()
                renewer = threading.Thread(target=renew_reservation, args=(slots, label, stop, 0.05), daemon=True)
                renewer.start()
                time.sleep(0.3)
                assert not renewer.is_alive() and slots.live_reservation("game", time.time()) is None
                stop.set()
                renewer.join()
            assert slots.live_reservation("game", time.time()) is None

            # A fault of the run ends the reservation too.
            try:
                with game_kept_free("test.py", slots):
                    raise KeyError("a test")
            except KeyError:
                pass
            assert slots.live_reservation("game", time.time()) is None

            # A running reservation refuses the run, and stays: here the session's own quiet window.
            slots.reserve("game", "X: quiet", time.time() + 600)
            refused = refusal()
            assert refused is not None and "reserved by X: quiet" in refused, refused
            assert slots.live_reservation("game", time.time()).who == "X: quiet"
            slots.unreserve("game")

            # A game hold that stands refuses the run, and leaves no reservation.
            assert slots.take("game", "X: holds").code == slots.DONE
            refused = refusal()
            assert refused is not None and "held by X: holds" in refused, refused
            assert slots.live_reservation("game", time.time()) is None
            slots.release("game", "X: holds")
            assert refusal() is None

            # No slot.py: the run refuses.
            assert load_slot_tool(state) is None
        finally:
            globals()["LOG"] = saved_log
            for name, value in saved.items():
                if value is None:
                    os.environ.pop(name, None)
                else:
                    os.environ[name] = value


def self_test_cites_word():
    """W565 part speed, W744: cites_word gives the regex's answer, (?<!\\w)word(?!\\w), on the edges of a word and of the
    text, and on random texts and words of few characters. A read in parts gives the answers and the citations of one
    search of the whole text, wherever the cuts fall."""
    import random

    def regex(text, word):
        return word in text and re.search(r"(?<!\w)" + re.escape(word) + r"(?!\w)", text) is not None

    text = "see f94 and s-ab-cd, x_f95 f96x, -f97-, word_é f98² end f99"
    words = ["f94", "f9", "s-ab-cd", "ab", "s-ab", "f95", "x_f95", "f96", "f97", "-f97-", "f98", "word_é", "é", "end", "f99", "see", "zz"]
    evidence = Evidence(text)
    assert [evidence.cites_word(word) for word in words] == [regex(text, word) for word in words], words
    assert evidence.cites_word("") == (re.search(r"(?<!\w)(?!\w)", text) is not None)
    draw = random.Random(565)
    letters = "ab1_-. é²"
    for _ in range(3000):
        text = "".join(draw.choice(letters) for _ in range(draw.randint(0, 30)))
        word = "".join(draw.choice(letters) for _ in range(draw.randint(1, 4)))
        assert Evidence(text).cites_word(word) == regex(text, word), (text, word)
    # Parts of a few characters, the text added in pieces of random size: each cut falls inside a word, a stamp, a
    # short citation or a dump number somewhere. The null: a part with no overlap loses a word at a cut.
    saved = globals()["READ_CHARACTERS"], globals()["READ_OVERLAP"]
    globals()["READ_CHARACTERS"], globals()["READ_OVERLAP"] = 5, 24
    try:
        letters = "ab1_-. é²d"
        pieces = ["20261103-010838", "-012408-", "dump ", "pid", "11", "-", "ab", "1"]
        for _ in range(2000):
            text = "".join(draw.choice(letters) if draw.random() < 0.7 else draw.choice(pieces) for _ in range(draw.randint(0, 25)))
            asked = {"".join(draw.choice(letters) for _ in range(draw.randint(0, 4))) for _ in range(6)} | {"ab-1", "dump", "-012408-"}
            reading, at = TextRead(asked), 0
            while at < len(text):
                size = draw.randint(1, 7)
                reading.add(text[at:at + size])
                at += size
            reading.finish()
            assert reading.found == {word for word in asked if (regex(text, word) if word else WORD_EDGE.search(text))}, (text, asked, reading.found)
            assert reading.stamps == set(STAMP.findall(text)) and reading.shorts == set(SHORT_CITATION.findall(text)), text
            assert reading.dump_numbers == set(DUMP_NUMBER.findall(text)) and reading.characters == len(text), text
        globals()["READ_OVERLAP"] = 1
        reading = TextRead({"abcdef"})
        for piece in ("xx abc", "def yy"):
            reading.add(piece)
        assert reading.finish().found == set(), "the null: with an overlap shorter than the word, a word at a cut is lost"
    finally:
        globals()["READ_CHARACTERS"], globals()["READ_OVERLAP"] = saved
    # The order of a tool: the questions inside recording() answer False, read() answers them, and a question that the
    # read did not answer raises. The sources join with "\n", as one text.
    loaded = Evidence(None, [], (), [("text", "see f94"), ("problem", "a part is missing"), ("text", "and 20261103-010838-x")], least=1)
    try:
        loaded.cites_word("f94")
        raise AssertionError("a question before the read must raise")
    except RuntimeError:
        pass
    with loaded.recording():
        assert not loaded.cites_word("f94") and not loaded.cites_word("f95") and not loaded.cites_run("20261103-010838-x")
    loaded.read()
    assert loaded.cites_word("f94") and not loaded.cites_word("f95") and loaded.cites_run("20261103-010838-x")
    assert loaded.characters == len("see f94\nand 20261103-010838-x") and loaded.problems == ["a part is missing"], loaded.problems
    try:
        loaded.cites_word("f96")
        raise AssertionError("a question that the read did not answer must raise")
    except NotAnswered as error:
        assert isinstance(error, LookupError) and "'f96'" in str(error), error


def self_test_common():
    self_test_game_kept_free()
    self_test_cites_word()
    assert same_or_under("C:\\a\\b\\c", "C:\\a\\b") and not same_or_under("C:\\a\\bc", "C:\\a\\b")
    assert set_number("f195") == 195 and set_number("play185") == 185 and set_number("f91-null") is None and set_number("playset") is None
    assert kept_set_numbers("f195", ["f27", "f104p", "f193", "f195", "vd-a28"]) == {195, 193}
    assert kept_set_numbers("f27", ["f27", "f28"]) == {27} and kept_set_numbers(None, ["f1"]) == set() and kept_set_numbers("vd-a28", ["f1"]) == set()
    assert kept_set_names("f195", ["f27", "f193", "f195", "vd-a"]) == {"f195", "f193"} and kept_set_names("vd-a", ["f27", "f28", "vd-a"]) == {"vd-a", "f28"}
    assert kept_set_names("f27", ["f27"]) == {"f27"} and kept_set_names("vd-a", ["vd-a"]) == {"vd-a"}
    # Sealed sets (W521): the one before is the newest set made before the current one, else the highest f<N>; a set made
    # later, and a set whose manifest does not read, are not the one before.
    with tempfile.TemporaryDirectory(prefix="clean-sets-") as sets:
        first, second, third, broken = ("s-%s-bbbbbbbb-cccccccc" % (letter * 8) for letter in "1234")
        for name, made in ((first, "2026-11-17T01:00:00+01:00"), (second, "2026-11-17T02:00:00+01:00"), (third, "2026-11-17T03:00:00+01:00"), (broken, None)):
            os.makedirs(os.path.join(sets, name))
            with open(os.path.join(sets, name, MANIFEST), "w", encoding="utf-8") as file:
                file.write(json.dumps({"made": made}) if made else "{not json")
        names = ["f310", "f311", first, second, third, broken]
        made = lambda name: set_made(sets, name)  # noqa: E731
        assert set_made(sets, "f311") is None and set_made(sets, broken) is None and set_made(sets, first) < set_made(sets, second)
        assert kept_set_names(second, names, made) == {second, first}, kept_set_names(second, names, made)
        assert kept_set_names(third, names, made) == {third, second}
        assert kept_set_names(first, names, made) == {first, "f311"}, "the first sealed set: the highest f<N> before it"
        # The null: without the times, a sealed set keeps only the highest number, the rule before W521.
        assert kept_set_names(third, names) == {third, "f311"}
        assert kept_set_names("f311", names, made) == {"f311", "f310"}
    assert old_play_set("C:\\tmp\\play185\\nirender-plugin", {195, 194}) and not old_play_set("C:\\tmp\\play194\\x", {195, 194})
    assert not old_play_set("C:\\tmp\\playset\\x", {195, 194}) and not old_play_set("C:\\tmp\\play185\\x", set()) and not old_play_set("C:\\tmp\\walk\\x", {195})
    assert own_line([{"pid": 5, "parent": 3, "created": 30}, {"pid": 3, "parent": 1, "created": 20}, {"pid": 1, "parent": 0, "created": 10}, {"pid": 9, "parent": 3, "created": 40}], 5) == {5, 3, 1}
    # Windows gives the id of an ended process to a new one: a "parent" created after its child, or with no known
    # time, did not start it, and the line ends before it.
    assert own_line([{"pid": 5, "parent": 3, "created": 30}, {"pid": 3, "parent": 1, "created": 40}], 5) == {5}
    assert own_line([{"pid": 5, "parent": 3, "created": 30}, {"pid": 3, "parent": 1, "created": 0}], 5) == {5}
    assert users_of("C:\\t", [{"pid": 3, "name": "sh", "exe": "", "command": "", "cwd": "C:\\t\\x"}], skip={3}) == []
    # The shell that runs this tool with --name of a tree does not use the tree by that command line (2026-11-09: the
    # Coordinator's Bash tool showed as "in use: bash.exe 42772"). Another shell with the same command line uses it, and
    # the starting shell uses it when its current folder is in the tree.
    me = os.getpid()
    tool_line = 'python tools/clean_merged_worktrees.py --name "C:\\t"'
    starter = {"pid": me + 1, "parent": me + 2, "created": 200, "name": "bash.exe", "exe": "", "command": "bash -c '%s'" % tool_line, "cwd": "C:\\other"}
    this = {"pid": me, "parent": me + 1, "created": 300, "name": "python.exe", "exe": "", "command": tool_line, "cwd": "C:\\other"}
    stranger = dict(starter, pid=me + 3, parent=me + 2)
    assert users_of("C:\\t", [this, starter, stranger]) == ["bash.exe %d" % (me + 3)]
    # The Reviewer's case: the starting shell's own parent has ended, and its id now belongs to a cargo in the tree. That
    # cargo is not of the tool's line, and it uses the tree.
    reused = {"pid": me + 2, "parent": 1, "created": 400, "name": "cargo.exe", "exe": "", "command": "cargo test --manifest-path C:/t/host/Cargo.toml", "cwd": "C:\\other"}
    assert users_of("C:\\t", [this, starter, reused]) == ["cargo.exe %d" % (me + 2)]
    assert users_of("C:\\t", [this, dict(starter, cwd="C:\\t\\src")]) == ["bash.exe %d" % (me + 1)]
    assert set_treatment(40, False, False, False) == "go" and "younger" in set_treatment(10, False, False, False)
    for kept, used, cited in ((True, False, False), (False, True, False), (False, False, True)):
        assert "stay" in set_treatment(400, cited, kept, used)
    assert "names no set" in set_treatment(400, False, False, False, False)
    # W567 part C: a sealed set goes after SEALED_DAYS, unless it is a kept pair's set or one of the newest; the null: the
    # same age keeps a set of another kind.
    assert set_treatment(SEALED_DAYS, False, False, False, sealed=True) == "go" and "younger than %d" % SEALED_DAYS in set_treatment(SEALED_DAYS - 1, False, False, False, sealed=True)
    assert "younger than %d" % SET_DAYS in set_treatment(SEALED_DAYS, False, False, False)
    assert "merge-step pair" in set_treatment(400, False, False, False, sealed=True, pair=True)
    assert "newest %d" % SEALED_NEWEST in set_treatment(400, False, False, False, sealed=True, newest=True)
    assert "not known" in set_treatment(None, False, False, False)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
        with open(os.path.join(temp, "local.bat"), "w", encoding="ascii") as file:
            file.write('set "OTHER=1"\nset "MGE_BUILD=E:\\nirender-keep\\mgebuilds\\f195"\n')
        # W500: a scratch set folder, so that the real current.bat of E: plays no part.
        sets = os.path.join(temp, "mgebuilds")
        os.makedirs(os.path.join(sets, "f310"))
        assert current_set(temp, sets) == "f195" and current_set(os.path.join(temp, "none"), sets) is None
        # current.bat comes first, also over local.bat, when it names a set folder that is there.
        # The writer's one line (3.2), and the two lines that a current.bat from before W521 holds.
        bat = os.path.join(sets, CURRENT_BAT)
        assert write_current_bat(sets, "f310") == bat
        assert current_set(temp, sets) == "f310" and current_set(os.path.join(temp, "none"), sets) == "f310"
        with open(bat, "w", encoding="ascii", newline="") as file:
            file.write('set "MGE_BUILD=%s"\r\nset "NIRENDER_PLUGIN_DLL=%s\\akulakhan-abc1234.dll"\r\n' % ((os.path.join(sets, "f310"),) * 2))
        assert current_set(temp, sets) == "f310" and current_set(os.path.join(temp, "none"), sets) == "f310"
        # A malformed current.bat (no MGE_BUILD line, or a set that is not there) is passed over with a line, and local.bat
        # decides; with no local.bat either, None: no set goes.
        for text in ("garbage\r\n", 'set "MGE_BUILD=%s"\r\n' % os.path.join(sets, "f999"), ""):
            with open(bat, "w", encoding="ascii", newline="") as file:
                file.write(text)
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                assert current_set(temp, sets) == "f195", text
                assert current_set(os.path.join(temp, "none"), sets) is None, text
            assert printed.getvalue().count("current set: %s " % bat) == 2 and "local.bat decides" in printed.getvalue(), printed.getvalue()

        # Each way for the text to lack a citation shows, so that no removal runs on it.
        docs = os.path.join(temp, "docs")
        os.makedirs(docs)
        with open(os.path.join(docs, "a.md"), "w", encoding="ascii") as file:
            file.write("see 20261103-010838-h14-w2\n" * 10)
        repo = os.path.join(temp, "repo")
        assert git(temp, "init", "-q", "-b", "master", repo).returncode == 0
        assert git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "a commit names 20261103-020202-x").returncode == 0
        # The tests never read the real keep list: no file is an empty list.
        no_list = os.path.join(temp, "no-keep-runs.txt")
        good = Evidence.load([docs], [], [repo], least=100, keep_list=no_list).read()
        assert good.problems == [] and good.cites_run("20261103-010838-h14-w2") and good.cites_run("20261103-020202-x"), good.problems
        assert good.kept == {} and not good.keeps("C:\\r\\20261103-010838-h14-w2")
        assert "cannot be read" in " ".join(Evidence.load([os.path.join(temp, "no-docs")], [], [repo], least=1, keep_list=no_list).read().problems)
        assert "no commit messages" in " ".join(Evidence.load([docs], [], [os.path.join(temp, "no-repo")], least=1, keep_list=no_list).read().problems)
        no_commits = os.path.join(temp, "empty-repo")
        assert git(temp, "init", "-q", "-b", "master", no_commits).returncode == 0
        assert "no commit messages" in " ".join(Evidence.load([docs], [], [no_commits], least=1, keep_list=no_list).read().problems), "a git log that fails"
        assert "characters" in " ".join(Evidence.load([docs], [], [repo], keep_list=no_list).read().problems), "too little text"
        # A file held open with no sharing cannot be read.
        held = subprocess.Popen(["powershell", "-NoProfile", "-Command", "$f=[IO.File]::Open('%s','Open','ReadWrite','None'); Write-Output held; [Console]::In.ReadLine() | Out-Null; $f.Close()" % os.path.join(docs, "a.md")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        assert held.stdout.readline().strip() == "held"
        assert "a file cannot be read" in " ".join(Evidence.load([docs], [], [repo], least=1, keep_list=no_list).read().problems)
        held.communicate("\n")

        # The keep list (D152), in the Archivist's form: path, reason, date, split by tabs. Each good line keeps its
        # path and what lies in it; a path that is no run is no problem. A line without a full path, a reason or a
        # date is a problem, and the problem reaches the evidence, so that no removal runs.
        keep_list = os.path.join(temp, "keep-runs.txt")
        good_line = "C:/r/results/20261101-010101-open\topen: risk 76; open: D150 C (the design)\t2026-11-09"
        # A byte order mark is no part of the first line (A1).
        with open(keep_list, "w", encoding="utf-8-sig") as file:
            file.write(good_line + "\n"
                       "E:/keep/named-folder\ttool: proj76.py\t2026-11-09\n"
                       "E:/keep/mgebuilds/f199\towner\t2026-11-09\n"
                       "E:/bench/walk.nircap\ttool: bench_replay.py (the walk)\t2026-11-09\n"
                       "# runs that stay whole\n#   open: <id>\tthe evidence\n\n")
        kept, problems = read_keep_list(keep_list)
        assert problems == [] and len(kept) == 4, (kept, problems)
        listed = Evidence.load([docs], [], [repo], least=1, keep_list=keep_list).read()
        assert listed.problems == [] and listed.keeps("c:\\R\\results\\20261101-010101-open") and listed.keeps("E:\\keep\\named-folder\\20261001-000000-y")
        assert listed.keeps("E:/keep/mgebuilds/f199") and not listed.keeps("E:/keep/mgebuilds/f19") and not listed.keeps("C:/r/results/20261101-010101-opener")
        assert listed.kept_line("C:/r/results/20261101-010101-open/a.png") == "line 1: " + good_line.replace("\t", " | ") and listed.kept_line("C:/r/x") is None
        # A path too wide to keep (A2), and a path through a link (A8), are problems.
        checkout = os.path.join(temp, "checkout")
        os.makedirs(os.path.join(checkout, "results"))
        subprocess.run(["cmd", "/c", "mklink", "/J", os.path.join(temp, "link-to-docs"), docs], capture_output=True, check=True)
        wide = ["E:/", "C:\\", "E:/nirender-keep", "e:/NIRENDER-RESULTS/", "E:/nirender-keep/mgebuilds", "E:/nirender-keep/dumps", "C:/tmp/mwdumps",
                "C:/r/results", "E:/nirender-keep/runs-20261109", "E:/x/full-dumps-1", os.path.dirname(REPOS_ROOT), REPOS_ROOT, checkout]
        for path in wide:
            assert too_wide_to_keep(path), path
        for path in ("C:/r/results/20261101-010101-open", "E:/nirender-keep/mgebuilds/f199", "E:/nirender-keep/skin-regress-2026-11-09", "E:/nirender-results/bench/a.nircap", os.path.join(checkout, "results", "20261101-010101-x")):
            assert too_wide_to_keep(path) is None, path
        assert through_link(os.path.join(temp, "link-to-docs")) == os.path.join(temp, "link-to-docs")
        assert through_link(os.path.join(temp, "link-to-docs", "20261101-010101-x")) == os.path.join(temp, "link-to-docs")
        assert through_link(os.path.join(docs, "20261101-010101-x")) is None and through_link("Q:/none/20261101-010101-x") is None
        links = [os.path.join(temp, "link-to-docs"), os.path.join(temp, "link-to-docs", "20261101-010101-x")]
        for path, words in [(path, "too wide") for path in wide] + [(path, "through a link") for path in links]:
            with open(keep_list, "w", encoding="ascii") as file:
                file.write(good_line + "\n" + path + "\towner\t2026-11-09\n")
            kept, problems = read_keep_list(keep_list)
            assert len(kept) == 1 and len(problems) == 1 and words in problems[0] and "line 2" in problems[0], (path, problems)
            assert words in " ".join(Evidence.load([docs], [], [repo], least=1, keep_list=keep_list).read().problems), path
            if words == "through a link":
                assert "name the real path, " + os.path.realpath(path) in problems[0], problems[0]
        for bad, words in (("C:/r/20261101-040404-x\t\t2026-11-09", "no reason"), ("C:/r/20261101-040404-x\tbecause it is cited\t2026-11-09", "no reason"),
                           ("C:/r/20261101-040404-x\topen:\t2026-11-09", "no reason"), ("C:/r/20261101-040404-x", "no reason"),
                           ("C:/r/20261101-040404-x\towner", "no date"), ("C:/r/20261101-040404-x\topen: risk 77\t9 Nov", "no date"),
                           ("20261101-040404-x\towner\t2026-11-09", "no full path"), ("/r/20261101-040404-x\towner\t2026-11-09", "no full path"),
                           ("C:/r/20261101-040404-x  owner  2026-11-09", "no reason"), ("C:/r/x\towner\t2026-11-09\textra", "more than three")):
            with open(keep_list, "w", encoding="ascii") as file:
                file.write(good_line + "\n" + bad + "\n")
            kept, problems = read_keep_list(keep_list)
            assert set(kept) == {keep_key("C:/r/results/20261101-010101-open")} and len(problems) == 1 and words in problems[0] and "line 2" in problems[0], (bad, problems)
            assert words in " ".join(Evidence.load([docs], [], [repo], least=1, keep_list=keep_list).read().problems), bad
        # A keep list that cannot be read is a problem too: a folder of that name.
        assert "cannot be read" in read_keep_list(docs)[1][0]
        # A copy of a run and the sets are no evidence, and each named folder is.
        names = [os.path.basename(path) for path in evidence_folders()]
        assert not any(name.startswith("runs-") or name == "mgebuilds" for name in names)
    for name in ("host-a.PNG", "a.nircap", "x.mp4", "y.tga"):
        assert is_heavy(name), name
    for name in ("host.txt", "MWSE.log", "a.DMP", "b.py", "c.sh", "d.ess", "e.ini", "f.xml", "g.wgsl", "h.dll", "none"):
        assert not is_heavy(name), name
    # A citation keeps the text only: a cited run trims at 2 days (D442) and never expires. Only the keep list keeps a run whole.
    for age, cited, kept, expected in [(0.01, False, False, "running"), (0.01, True, False, "running"), (1.9, True, False, "young"),
                                       (1.9, False, False, "young"), (2.0, False, False, "trim"), (2.0, True, False, "trim"),
                                       (29.9, False, False, "trim"), (30.0, False, False, "expired"), (400, True, False, "trim"),
                                       (400, False, True, "kept"), (0.01, False, True, "kept"), (400, True, True, "kept")]:
        assert run_treatment(age, cited, kept) == expected, (age, cited, kept)
    now = time.mktime(time.strptime("20261103-120000", "%Y%m%d-%H%M%S"))
    assert run_age_days("20261102-120000-x", now) == 1.0
    assert run_age_days("bench", now) is None and run_age_days("20261399-120000-x", now) is None
    evidence = Evidence("see 20261103-010838-h14-w2/a.png and -012408-h3-w1 and 20261103-020000-short, set f94 and gate-f96 and xf97 f985; the dump Morrowind.exe.111.dmp, pid 222, 333 frames")
    assert evidence.cites_run("20261103-010838-h14-w2") and evidence.cites_run("20261103-012408-h3-w1")
    assert evidence.cites_run("20261103-020000-short-longer-label"), "a citation with a shorter label"
    assert evidence.cites_run("20261102-012408-other"), "a short citation counts by its time alone"
    assert not evidence.cites_run("20261103-012630-h3-d") and not evidence.cites_run("20261102-012630-h3")
    assert evidence.cites_word("f94") and evidence.cites_word("f96") and not evidence.cites_word("f97") and not evidence.cites_word("f98")
    assert evidence.cites_dump("C:\\d\\Morrowind.exe.111.dmp") and evidence.cites_dump("C:\\d\\Morrowind.exe.222.dmp")
    assert not evidence.cites_dump("C:\\d\\Morrowind.exe.333.dmp") and not evidence.cites_dump("C:\\d\\Morrowind.exe.22.dmp")
    assert Evidence("the hang dump 60548").cites_dump("C:\\d\\hang-60548.dmp")
    # The name of a mini dump is in the docs, and it keeps no run.
    plain = Evidence("MWSE_MiniDump.dmp holds it; the file Morrowind.exe.111.dmp; the run h14-w2-fine")
    assert not plain.cites_dump("C:\\r\\MWSE_MiniDump.dmp") and plain.cites_dump("C:\\r\\Morrowind.exe.111.dmp")
    # The same for the names of the two programs, which each text holds.
    programs = Evidence("numidium.dmp and Morrowind.dmp")
    assert not programs.cites_dump("C:\\r\\numidium.dmp") and not programs.cites_dump("C:\\r\\Morrowind.dmp")
    # A run counts as cited by a dump inside it, and by nothing else among its files.
    uncited = "20261001-000000-x"
    assert plain.cites_run_with(uncited, [("C:\\r\\a.png", 1, 0.0), ("C:\\r\\Morrowind.exe.111.dmp", 1, 0.0)])
    assert not plain.cites_run_with(uncited, [("C:\\r\\Morrowind.exe.111.png", 1, 0.0), ("C:\\r\\MWSE_MiniDump.dmp", 1, 0.0)])
    # A label alone is listed for the Archivist. It keeps nothing.
    assert plain.label_only("20261001-000000-h14-w2-fine") and not plain.label_only("20261001-000000-other") and not plain.label_only("20261001-000000-the")
