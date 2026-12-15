"""The expiry of the data rule (D71, D152): one rule for each run folder, dump and set, wherever it lives.
Without `--apply` it only lists.

    python tools/clean_results.py                 # the sums of each place
    python tools/clean_results.py --list          # and each run, dump and set by name
    python tools/clean_results.py --apply         # trim, compress and remove what the list names
    python tools/clean_results.py --during-game   # the list while a game runs: it reads the text files
                                                  # of E:, so never in a timing
    python -I tools/clean_results.py --self-test  # the pure parts and a real junction

A run folder `<YYYYmmdd-HHMMSS>-<label>` lives in `results/` of a checkout, in E:\\nirender-results or in
E:\\nirender-keep\\runs-*. Each gets one of five treatments:

- kept: the keep list E:\\nirender-keep\\keep-runs.txt names it, with a reason and a date (clean_common.py has
  the form). It stays whole.
- running: younger than one hour. Not touched.
- young: younger than 2 days (D442; 7 days before). It stays whole.
- trim: a cited run of 2 days or more, or an uncited run of 2 to 30 days. The pictures, the captures and the
  film go, all else stays, and `trimmed.txt` lists what went. A cited run stays trimmed: its text does not
  expire.
- expired: an uncited run of 30 days or more. Removed.

A run is cited when the docs, the notes of the sessions, the check cards, a commit message or the text of a
named folder of E:\\nirender-keep names it, or a dump inside it. A full citation counts by its date and time, a
short one by `-HHMMSS-` alone. A run's own log and a copy of a run are no citation. A citation keeps the text of
a run, not its pictures: a record that needs the pictures puts the run on the keep list.

`--apply` refuses when the text may lack a citation (a folder or a file that cannot be read, a repository with
no log, or too little text in all) and when a line of the keep list has no run's name, reason or date. An
uncited run whose label the text holds is listed for the Archivist: its label alone keeps it from nothing.

A `results` that is a link is not followed: its target is a place of its own or none. Each folder that is
no run stays: `baseline-records`, the bench captures, the named folders of E:\\nirender-keep.

A dump in C:\\tmp\\mwdumps or E:\\nirender-keep\\full-dumps-*:

- It is compressed with NTFS LZX after one day with no write. One dump of 1.22 GB: 13.3 % of its size in 10 s,
  and cdb reads it as it is (zlib: 14.1 %, and cdb needs it unpacked). E: holds the compressed attribute,
  and that form gives about 50 %, so it goes first.
- It is removed at 30 days, unless the text names it, its process beside the word dump or pid, or its folder.
- A dump in another folder of E:\\nirender-keep is only listed.

A set of E:\\nirender-keep\\mgebuilds stays when it is the current set or the one before, when a process
uses it, when the text or the name of a baseline-* or gate-* folder names it, or when the keep list names it.
The current set is the one that mgebuilds\\current.bat names (deploy_rest.py writes it, W500), else the one that local.bat
names (clean_common.current_set). A sealed set s-<nir8>-<rl8>-<mwse8> also stays when it is the set of a pair that
merge_step.py keeps for a refs/merge-step/<branch> (the base set of the next round), or when it is one of the newest 20
sealed sets that no other reason keeps; another goes 7 days after it was made (W567 part C). Every other set goes 30
days after the later of its folder's time and its Modified in the CSV. When neither names a set that is here, no set
goes. No set is walked (D587, W565): the sizes come from a WizTree CSV of folders, `--sizes-csv FILE` or the export
that holds the sets, and are not known without it.

No tree of E: is walked (D587, W565). The files of E:\\nirender-keep and E:\\nirender-results come from WizTree CSV
exports of files and folders (clean_common.EXPORT_PLACES): the newest of each place in C:\\tmp\\wiztree-*\\*.csv, or
`--export FILE` for each place. A run or a folder that the export does not hold is not read, and it stays. An export
of folders only lists no files. With no export of the files of a place, or with one older than 24 hours, the evidence
is not whole, and --apply refuses. The tool still lists one folder of E: at a time and reads the text files that the
export names; a removal still walks the folder that it removes.

The tool refuses while a game or a helper runs. A removal never goes through a link. Each act goes to
E:\\nirender-keep\\clean-worktrees.log.

With --apply and the enforcement of the slots on, the tool reserves the game slot for all sessions
(slot.py's `reserve --all-sessions`, W363) for its run, as a lease of 10 minutes that a thread renews every 2 minutes
while it works (D437), so that a run that dies frees the game soon, and ends the reservation on every exit path: a game hold that
runs no game lapses after 15 minutes, so a hold cannot keep the game free. It refuses when there is no slot.py, when a
reservation of the game runs, and when a game hold stands (`clean_common.game_kept_free`).
"""
import argparse
import contextlib
import ctypes
import glob
import io
import os
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
# `python -I` leaves the folder of the script off the path.
sys.path.insert(0, HERE)
import clean_common as common  # noqa: E402
import common as shared  # noqa: E402  (tools/common.py: git_env, checkout_of)
from clean_common import DUMP_DAYS, KEEP_ROOT, SETS, Evidence, GameNotFree, NotAnswered, current_set, files_in, game_kept_free, games_in, gigabytes, is_heavy, is_link, is_link_entry, kept_set_names, log_line, long_path, not_answered_line, processes, project_trees, remove_file, remove_tree, run_age_days, run_treatment, set_made, set_number, set_treatment, users_of, walk  # noqa: E402

RUN_PLACES = ["E:\\nirender-results"]
DUMP_PLACES = ["C:\\tmp\\mwdumps", common.KEPT_DUMPS]
# The folders of dumps by their kind, which no citation of the name of the place can keep.
PLAIN_DUMP_ROOTS = {"mwdumps", os.path.basename(common.KEPT_DUMPS)}
COMPRESS_DAYS = 1
SMALL_DUMP = 1 << 20
FILE_ATTRIBUTE_COMPRESSED = 0x800
TREATMENTS = ("kept", "running", "young", "trim", "expired")
# The treatment of a set that the read of the evidence did not answer for (common.NotAnswered).
NOT_ANSWERED_SET = "stay: not answered by the read of the evidence"


def run_roots():
    """The folders that hold runs, and the `results` links that are not followed."""
    roots, links = [], []
    candidates = [os.path.join(path, "results") for path, _ in project_trees()]
    candidates += RUN_PLACES + sorted(glob.glob(os.path.join(KEEP_ROOT, "runs-*")))
    for path in candidates:
        if not os.path.lexists(path):
            continue
        if is_link(path):
            links.append((path, os.path.realpath(path)))
        elif os.path.isdir(path):
            roots.append(path)
    return roots, links


def plan_root(root, evidence, now):
    """Each run of a folder with its treatment: dicts with `name`, `path`, `treatment`, `size`, `files`
    and `heavy`, the files that go when it is trimmed. A folder that could not be read stays."""
    rows = []
    with os.scandir(root) as entries:
        found = sorted(entries, key=lambda entry: entry.name)
    for entry in found:
        age = run_age_days(entry.name, now)
        if age is None or is_link_entry(entry) or not entry.is_dir(follow_symlinks=False):
            continue
        try:
            files = files_in(entry.path)
        except OSError as error:
            print("not read, and it stays: %s (%s)" % (entry.path, error))
            continue
        try:
            cited = evidence.cites_run_with(entry.name, files)
        except NotAnswered:
            # A run with a dump that the read did not answer for: it stays whole, as a run that writes now.
            print(not_answered_line(entry.path))
            cited, treatment, answered = False, "running", False
        else:
            treatment, answered = run_treatment(age, cited, evidence.keeps(entry.path)), True
        rows.append({
            "name": entry.name,
            "path": entry.path,
            "treatment": treatment,
            "cited": cited,
            "answered": answered,
            "size": sum(file[1] for file in files),
            "files": files,
            "heavy": [file for file in files if is_heavy(file[0])] if treatment == "trim" else [],
        })
    return rows


def freed_by(row):
    if row["treatment"] == "trim":
        return sum(file[1] for file in row["heavy"])
    return row["size"] if row["treatment"] == "expired" else 0


def trim_run(row):
    """Removes the heavy files of a run and lists them in its `trimmed.txt`. Returns the failures."""
    gone, failures = [], []
    for path, _, _ in row["heavy"]:
        try:
            remove_file(path)
            gone.append(os.path.relpath(path, row["path"]))
        except FileNotFoundError:
            # A file of the export that went after it (D587): nothing to take.
            continue
        except OSError as error:
            failures.append((path, str(error)))
    with open(long_path(os.path.join(row["path"], "trimmed.txt")), "a", encoding="ascii", errors="replace") as note:
        until = "the run is cited, so they do not expire" if row["cited"] else "until the run expires"
        note.write("trimmed by tools/clean_results.py on %s: the pictures, captures and film went; the text and dumps stay, %s\n" % (time.strftime("%Y-%m-%d %H:%M"), until))
        note.writelines(path + "\n" for path in gone)
    return failures


def act_on_root(rows):
    """The acts of one folder of runs. Returns the number of failures."""
    failed = 0
    running, _ = processes()
    for row in rows:
        if row["treatment"] != "expired" and not row["heavy"]:
            continue
        users = users_of(row["path"], running)
        if users:
            log_line("NOT TOUCHED, in use: %s (%s)" % (row["path"], ", ".join(users[:3])), True)
            failed += 1
            continue
        if row["treatment"] == "trim":
            failures = trim_run(row)
            log_line("run trimmed: %s, %s freed" % (row["path"], gigabytes(freed_by(row))), True)
        else:
            links, failures = remove_tree(row["path"])
            log_line("run removed: %s, %s" % (row["path"], gigabytes(row["size"])), True)
            for link, target in links:
                log_line("  link removed: %s (its target %s stays)" % (link, target), True)
        for path, error in failures:
            log_line("  NOT REMOVED: %s (%s)" % (path, error), True)
        failed += len(failures)
    return failed


# ---- the dumps


def on_disk(path):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetCompressedFileSizeW.restype = ctypes.c_ulong
    kernel.GetCompressedFileSizeW.argtypes = [ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_ulong)]
    high = ctypes.c_ulong()
    low = kernel.GetCompressedFileSizeW(long_path(path), ctypes.byref(high))
    return (high.value << 32) + low


def needs_compressing(size, disk_size, has_attribute):
    """True for a dump that is not packed yet, or that is packed in the weak form of the attribute.
    LZX leaves no attribute, and shows by its size on disk."""
    if size < SMALL_DUMP:
        return False
    return has_attribute or disk_size > 0.9 * size


def dump_treatment(age_days, cited, compress, run=None):
    """What happens to a dump now: "remove", "compress" or "stay". `run`, the treatment of the run whose
    pointer file names the dump: the dump goes with its run, and stays as long as the run does."""
    if run is not None:
        if run == "expired" and not cited:
            return "remove"
        cited = True
    if age_days >= DUMP_DAYS and not cited:
        return "remove"
    if compress and age_days >= COMPRESS_DAYS:
        return "compress"
    return "stay"


def dump_owners(plans):
    """The runs that the pointer files name as the owners of dumps: {the dump's path, case folded: (run, treatment)}."""
    owners = {}
    for _, rows in plans:
        for row in rows:
            for path, _, _ in row["files"]:
                if os.path.basename(path).lower() != common.DUMPS_FILE:
                    continue
                try:
                    with open(long_path(path), encoding="utf-8", errors="replace") as pointer:
                        lines = pointer.read().splitlines()
                except FileNotFoundError:
                    # A pointer of the export that went after it (D587): its run went too.
                    continue
                for line in lines:
                    if line.strip():
                        owners[os.path.normcase(line.split("\t")[0])] = (row["name"], row["treatment"])
    return owners


def plan_dumps(places, evidence, now, owners=None):
    """Each dump of the places with its treatment. A dump that a run's pointer file names (`owners`) follows its run."""
    owners = owners or {}
    rows = []
    for place in places:
        if not os.path.isdir(place) or is_link(place):
            continue
        try:
            found = files_in(place)
        except common.NotExported as error:
            print("not read, and its dumps stay: %s (%s)" % (place, error))
            continue
        for path, size, written in found:
            if not path.lower().endswith(common.DUMP_FILES):
                continue
            parts = os.path.relpath(path, place).split(os.sep)[:-1] + [os.path.basename(place)]
            # A folder named after a run counts by the citations of the run, as the run itself does.
            try:
                cited = evidence.cites_dump(path) or any(part not in PLAIN_DUMP_ROOTS and (evidence.cites_word(part) or (run_age_days(part, now) is not None and evidence.cites_run(part))) for part in parts)
            except NotAnswered:
                # A dump that the read did not answer for: it stays as it is.
                print(not_answered_line(path))
                cited, answered = False, False
            else:
                answered = True
            run, run_treatment_now = owners.get(os.path.normcase(path), (None, None))
            # A dump on E has its size on the disk and its attributes in the export (D587).
            export = common.export_of(path)
            row = export.row(path) if export else None
            if row is not None:
                disk_size, attribute = row.on_disk, bool(row.attributes & FILE_ATTRIBUTE_COMPRESSED)
            else:
                disk_size = on_disk(path)
                attribute = bool(os.stat(long_path(path)).st_file_attributes & FILE_ATTRIBUTE_COMPRESSED)
            treatment = dump_treatment((now - written) / 86400, cited, needs_compressing(size, disk_size, attribute), run_treatment_now) if answered else "stay"
            rows.append({"path": path, "size": size, "disk": disk_size, "attribute": attribute, "cited": cited, "run": run, "treatment": treatment})
    return rows


def compress_dump(row):
    """Packs a dump with LZX: first without the attribute, as LZX passes over a file that has it. Raises OSError."""
    for switches in ([["/u"]] if row["attribute"] else []) + [["/c", "/exe:lzx"]]:
        result = subprocess.run(["compact", *switches, row["path"]], capture_output=True, text=True, errors="replace")
        if result.returncode != 0:
            raise OSError("compact %s: %s" % (" ".join(switches), result.stdout.strip()[-200:]))
    return on_disk(row["path"])


def act_on_dumps(rows):
    failed = 0
    for row in rows:
        try:
            if row["treatment"] == "remove":
                remove_file(row["path"])
                log_line("dump removed: %s, %s" % (row["path"], gigabytes(row["size"])), True)
            elif row["treatment"] == "compress":
                log_line("dump compressed: %s, %s on disk from %s" % (row["path"], gigabytes(compress_dump(row)), gigabytes(row["disk"])), True)
        except OSError as error:
            log_line("  NOT DONE: %s (%s)" % (row["path"], error), True)
            failed += 1
    return failed


def other_dumps():
    """The dumps in the other folders of E:\\nirender-keep: only a list, as these folders are not touched."""
    rows = []
    if not os.path.isdir(KEEP_ROOT):
        return rows
    with os.scandir(KEEP_ROOT) as entries:
        found = [entry for entry in entries if not is_link_entry(entry) and entry.is_dir(follow_symlinks=False)]
    for entry in found:
        if entry.path in (SETS, common.KEPT_DUMPS) or entry.name.startswith(("runs-", "full-dumps-")):
            continue
        try:
            found = files_in(entry.path)
        except common.NotExported:
            # The list of the export problems names the place; these dumps are only listed anyway.
            continue
        for path, size, _ in found:
            if path.lower().endswith(common.DUMP_FILES):
                rows.append((size, path))
    return sorted(rows, reverse=True)


# ---- the sets


def read_sizes_csv(path, sets):
    """The folders right below `sets` in a WizTree CSV of folders (the header on line 1, or on line 2 after WizTree's
    banner): {name in lower case: (bytes, the time of its Modified as seconds)}. The sizes of the sets come from it, as
    the tool walks no set (D587, W565). Read on the export of 2026-11-22 (WizTree 4.33): 434 folders, 51 sealed sets."""
    import csv

    prefix = os.path.normcase(os.path.abspath(sets)).rstrip("\\/") + os.sep
    found = {}
    with open(path, encoding="utf-8-sig", newline="") as file:
        lines = file.read().splitlines()
    header = 0 if lines and lines[0].lstrip('"').startswith("File Name") else 1
    for row in csv.DictReader(lines[header:]):
        folder = os.path.normcase(row.get("File Name") or "")
        if not folder.startswith(prefix) or not folder.endswith(os.sep):
            continue
        name = folder[len(prefix):-1]
        if not name or os.sep in name:
            continue
        modified = time.mktime(time.strptime(row["Modified"], "%Y/%m/%d %H:%M:%S")) if row.get("Modified") else None
        found[name] = (int(row["Size"]), modified)
    return found


def merge_step_pairs(plugin, mge):
    """The commit pairs of the refs that merge_step.py moves after a pass, as {(nirender 8 hex, render-link 8 hex)}: for
    each refs/merge-step/<branch> of either repo, its kept pair refs/merge-step-pair/<plugin|mge>/<commit> in the other
    one. Their sets are the base sets of the next rounds (W567 part C)."""
    def refs(repo, prefix):
        run = subprocess.run(["git", "-C", repo, "for-each-ref", "--format=%(objectname) %(refname)", prefix], capture_output=True, text=True,
                             env=shared.git_env()) if repo and os.path.isdir(repo) else None
        return [line.split(" ", 1) for line in run.stdout.splitlines()] if run and run.returncode == 0 else []

    pairs = set()
    for repo, sibling, kind in ((plugin, mge, "plugin"), (mge, plugin, "mge")):
        kept = {name.rsplit("/", 1)[-1]: commit for commit, name in refs(sibling, "refs/merge-step-pair/%s/" % kind)}
        for commit, _ in refs(repo, "refs/merge-step/"):
            other = kept.get(commit)
            if other:
                pairs.add((commit[:8], other[:8]) if kind == "plugin" else (other[:8], commit[:8]))
    return pairs


def plan_sets(sets, evidence, current, running, now, sizes=None, pairs=frozenset()):
    """The treatment of each set of `sets` (set_treatment), with no walk of a set (D587, W565): the size comes from
    `sizes` (read_sizes_csv) and is None without it. The age of a sealed set counts from its making (set_made); of any
    other set, from the later of its folder's own time and its Modified in `sizes`. `pairs`: merge_step_pairs."""
    if not os.path.isdir(sets):
        return []
    with os.scandir(sets) as entries:
        found = sorted((entry for entry in entries if not is_link_entry(entry) and entry.is_dir(follow_symlinks=False)), key=lambda entry: (set_number(entry.name) or 0, entry.name))
    names = [entry.name for entry in found]
    current_known = current in names
    kept = kept_set_names(current, names, lambda name: set_made(sets, name)) if current_known else set()
    facts = []
    for entry in found:
        size, modified = (sizes or {}).get(os.path.normcase(entry.name), (None, None))
        named = common.NAME_RE.fullmatch(entry.name)
        sealed = bool(named)
        made = set_made(sets, entry.name) if sealed else None
        if sealed:
            when = made
        else:
            when = max(stamp for stamp in (entry.stat(follow_symlinks=False).st_mtime, modified) if stamp is not None)
        # A pair's set is of plain commits: a set with a patch mark is not one.
        pair = sealed and not (named.group(2) or named.group(4)) and (named.group(1), named.group(3)) in pairs
        try:
            cited = evidence.cites_word(entry.name)
        except NotAnswered:
            # A set that the read did not answer for (a build made it after the read): it stays, and it is not one of
            # the newest sealed sets, so that an older set may be one in its place.
            print(not_answered_line(entry.path))
            facts.append((entry, size, sealed, made, pair, NOT_ANSWERED_SET))
            continue
        first = set_treatment((now - when) / 86400 if when else None, cited, entry.name in kept, users_of(entry.path, running), current_known, sealed, pair)
        if first == "go" and evidence.keeps(entry.path):
            first = "stay: on the keep list"
        facts.append((entry, size, sealed, made, pair, first))
    # The newest SEALED_NEWEST of the sealed sets that no other reason keeps: those that would go, or stay by their age.
    rest = sorted(((made or 0, entry.name) for entry, _, sealed, made, _, first in facts
                   if sealed and (first == "go" or first.startswith("stay: younger") or first.startswith("stay: its age"))), reverse=True)
    newest = {name for _, name in rest[:common.SEALED_NEWEST]}
    rows = []
    for entry, size, sealed, made, pair, first in facts:
        treatment = first
        if entry.name in newest:
            treatment = set_treatment(None, False, False, False, current_known, sealed, pair, newest=True)
        rows.append({"name": entry.name, "path": entry.path, "size": size, "treatment": treatment})
    return rows


def act_on_sets(rows):
    failed = 0
    for row in rows:
        if row["treatment"] != "go":
            continue
        running, _ = processes()
        users = users_of(row["path"], running)
        if users:
            log_line("NOT TOUCHED, in use: %s (%s)" % (row["path"], ", ".join(users[:3])), True)
            failed += 1
            continue
        links, failures = remove_tree(row["path"])
        log_line("set removed: %s, %s" % (row["path"], set_size(row)), True)
        for link, target in links:
            log_line("  link removed: %s (its target %s stays)" % (link, target), True)
        for path, error in failures:
            log_line("  NOT REMOVED: %s (%s)" % (path, error), True)
        failed += len(failures)
    return failed


# ---- the report


def print_runs(plans, links, names):
    print("RUNS:")
    sums = {treatment: [0, 0, 0] for treatment in TREATMENTS}
    for root, rows in plans:
        parts = []
        for treatment in TREATMENTS:
            chosen = [row for row in rows if row["treatment"] == treatment]
            size, freed = sum(row["size"] for row in chosen), sum(freed_by(row) for row in chosen)
            sums[treatment][0] += len(chosen)
            sums[treatment][1] += size
            sums[treatment][2] += freed
            if chosen:
                parts.append("%s %d" % (treatment, len(chosen)))
        total = sum(row["size"] for row in rows)
        print("  %9s  %s: %d runs (%s); %s freed" % (gigabytes(total), root, len(rows), ", ".join(parts) or "none", gigabytes(sum(freed_by(row) for row in rows))))
        if names:
            for row in rows:
                print("      %-8s %9.1f MB  %s" % (row["treatment"], row["size"] / 1e6, row["name"]))
    for path, target in links:
        print("  a link, not followed: %s -> %s" % (path, target))
    print("  in all:")
    for treatment in TREATMENTS:
        count, size, freed = sums[treatment]
        print("    %-8s %5d runs  %9s  %9s freed" % (treatment, count, gigabytes(size), gigabytes(freed)))


def label_names(plans, evidence):
    """The names of the uncited runs whose label the text holds, sorted. A run of the keep list is not one of them: the
    list keeps it whole, so a citation adds nothing (W359)."""
    names = set()
    for _, rows in plans:
        for row in rows:
            if row["treatment"] == "kept" or not row.get("answered", True):
                continue
            try:
                holds_label = evidence.label_only(row["name"])
            except NotAnswered:
                # A run with no dump that the read did not answer for: plan_root asked only its time.
                print(not_answered_line(row["path"]))
                continue
            if holds_label:
                names.add(row["name"])
    return sorted(names)


def print_labels(names):
    """The uncited runs whose label the text holds, for the Archivist (`label_names`): a citation by its time keeps each one."""
    print("\nUNCITED RUNS WHOSE LABEL THE TEXT HOLDS, for the Archivist (%d):" % len(names))
    for name in names:
        print("  " + name)


def print_dumps(rows, others):
    print("\nDUMPS (%d, %s):" % (len(rows), gigabytes(sum(row["size"] for row in rows))))
    for row in sorted(rows, key=lambda r: r["path"]):
        owner = "  (the run %s)" % row["run"] if row.get("run") else ""
        print("  %-8s %-5s %9s, %9s on disk  %s%s" % (row["treatment"], "cited" if row["cited"] else "", gigabytes(row["size"]), gigabytes(row["disk"]), row["path"], owner))
    print("\nDUMPS IN OTHER FOLDERS OF %s, only listed (%d, %s):" % (KEEP_ROOT, len(others), gigabytes(sum(size for size, _ in others))))
    for size, path in others:
        print("  %9s  %s" % (gigabytes(size), path))


def set_size(row):
    """The size of a set's row, or "size ?" without a WizTree CSV (plan_sets walks no set)."""
    return "size ?" if row["size"] is None else gigabytes(row["size"])


def known_sizes(rows):
    """The sum of the known sizes of `rows`, with the count of the rows of no known size."""
    unknown = sum(row["size"] is None for row in rows)
    text = gigabytes(sum(row["size"] or 0 for row in rows))
    return text + (" (%d of no known size: give --sizes-csv)" % unknown if unknown else "")


def print_sets(rows, names):
    going = [row for row in rows if row["treatment"] == "go"]
    print("\nSETS in %s (%d, %s); %d go, %s freed:" % (SETS, len(rows), known_sizes(rows), len(going), known_sizes(going)))
    for row in rows:
        if names or row["treatment"] == "go":
            print("  %9s  %-10s %s" % (set_size(row), row["name"], row["treatment"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--apply", action="store_true", help="trim, compress and remove; without it the tool only lists")
    parser.add_argument("--list", action="store_true", help="name each run and each set")
    parser.add_argument("--during-game", action="store_true", help="the list while a game runs; --apply still refuses")
    parser.add_argument("--sizes-csv", metavar="FILE", help="a WizTree CSV of folders: the sizes of the sets (no set is walked, D587); "
                        "without it, the export that holds the sets")
    parser.add_argument("--export", metavar="FILE", action="append",
                        help="a WizTree CSV export of files and folders of a place on E (D587), in place of the newest of each place in %s; "
                        "again for each place" % common.EXPORT_GLOB)
    parser.add_argument("--self-test", action="store_true", help="the tests of the pure parts and of a real junction")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.apply:
        return clean(args)
    # No game may start in the middle of the cleaning (W363).
    try:
        with game_kept_free("clean_results.py"):
            return clean(args)
    except GameNotFree as error:
        print("NOTHING DONE: %s" % error)
        return 1


def plan(args, evidence, running, now):
    """The treatment of each run, dump and set, and the uncited runs whose label the text holds: (plans, the links of the
    run roots, dumps, the current set, sets, labels). Every question to the evidence comes from here (Evidence.recording)."""
    roots, links = run_roots()
    plans = [(root, plan_root(root, evidence, now)) for root in roots]
    dumps = plan_dumps(DUMP_PLACES + sorted(glob.glob(os.path.join(KEEP_ROOT, "full-dumps-*"))), evidence, now, dump_owners(plans))
    current = current_set()
    plugin_main = shared.checkout_of(os.path.dirname(os.path.abspath(__file__)))
    pairs = merge_step_pairs(plugin_main, os.path.join(os.path.dirname(plugin_main), "MGE-XE-G7-render-link") if plugin_main else None)
    sets_export = next((export for export in common.exports() if export.covers(SETS)), None)
    sizes_csv = args.sizes_csv or (sets_export.path if sets_export else None)
    sizes = read_sizes_csv(sizes_csv, SETS) if sizes_csv else None
    sets = plan_sets(SETS, evidence, current, running, now, sizes, pairs)
    if sizes is not None:
        # Verdict 613: a CSV of another form gives no size, and this line says so.
        print("the CSV %s gave the sizes of %d of the %d sets" % (sizes_csv, sum(row["size"] is not None for row in sets), len(sets)))
    return plans, links, dumps, current, sets, label_names(plans, evidence)


def clean(args):
    """The list, and with --apply the acts (inside `game_kept_free`)."""
    running, _ = processes()
    games = games_in(running)
    if games and (args.apply or not args.during_game):
        print("NOTHING DONE: a game or a helper runs: " + ", ".join(games))
        print("A run writes into its results, and the walk would disturb a timing. --during-game gives the list anyway.")
        return 1
    now = time.time()
    # The trees of E come from WizTree exports, never from a walk (D587, W565).
    for export in common.use_exports(args.export if args.export else common.find_exports()):
        kind = "folders only: the sizes of folders, no files" if export.folders_only else "files and folders"
        print("the WizTree export of %s: %s, %s, made %s (%.1f hours ago)" % (
            export.root, export.path, kind, time.strftime("%Y-%m-%d %H:%M", time.localtime(export.made)), export.hours_old(now)))
    evidence = Evidence.load()
    # The plan asks its questions of the evidence first, with no output, and the text is read once for all of them
    # (W744). The plan's own lines come from the second plan.
    with evidence.recording(), contextlib.redirect_stdout(io.StringIO()):
        plan(args, evidence, running, now)
    evidence.read()
    print("The evidence: %.1f MB of text, %d full and %d short citations; %d runs on the keep list %s." % (evidence.characters / 1e6, len(evidence.stamps), len(evidence.shorts), len(evidence.kept), common.KEEP_LIST))
    for problem in evidence.problems:
        print("THE EVIDENCE IS NOT WHOLE: " + problem)
    if evidence.problems and args.apply:
        print("NOTHING DONE: a run may lose what a citation or the keep list keeps.")
        return 1
    plans, links, dumps, current, sets, labels = plan(args, evidence, running, now)
    print_runs(plans, links, args.list)
    print_labels(labels)
    print_dumps(dumps, other_dumps())
    print("\nlocal.bat names the set %s" % current)
    print_sets(sets, args.list)
    freed = sum(freed_by(row) for _, rows in plans for row in rows) + sum(row["size"] for row in dumps if row["treatment"] == "remove") + sum(row["size"] or 0 for row in sets if row["treatment"] == "go")
    print("\nThe removals free %s, and the compression more." % gigabytes(freed))
    if not args.apply:
        print("A dry run: nothing changed. --apply acts.")
        return 0
    failed = sum(act_on_root(rows) for _, rows in plans)
    failed += act_on_dumps(dumps)
    failed += act_on_sets(sets)
    return 1 if failed else 0


def self_test_sealed_sets(temp, now):
    """W567 part C: the bound on the sealed sets, the pairs of merge_step's refs and the sizes of a WizTree CSV."""
    import datetime
    import json

    sets = os.path.join(temp, "sealed", "mgebuilds")
    made = {}

    def sealed(nir, days, link="a" * 8):
        name = "s-%08x-%s-%s" % (nir, link, "b" * 8)
        os.makedirs(os.path.join(sets, name))
        with open(os.path.join(sets, name, common.MANIFEST), "w", encoding="utf-8") as file:
            json.dump({"made": datetime.datetime.fromtimestamp(now - days * 86400).isoformat()}, file)
        made[name] = days
        return name

    # The current play set and the one before, 26 uncited sets of 10 to 35 days, a young one, and the pair's old set.
    current, before = sealed(1, 1), sealed(2, 2)
    old = [sealed(100 + number, 10 + number) for number in range(26)]
    young = sealed(3, 3)
    paired = sealed(0xabcdef01, 60, link="c" * 8)
    patched = "s-%08x+p%s-%s-%s" % (0xabcdef01, "d" * 8, "c" * 8, "b" * 8)
    os.makedirs(os.path.join(sets, patched))
    other = os.path.join(sets, "f300")
    os.makedirs(other)
    os.utime(other, (now - 40 * 86400, now - 40 * 86400))
    pairs = {("abcdef01", "c" * 8)}
    rows = {row["name"]: row for row in plan_sets(sets, Evidence(""), current, [], now, pairs=pairs)}
    treatments = {name: row["treatment"] for name, row in rows.items()}
    assert "the current" in treatments[current] and "the current" in treatments[before], treatments
    assert "merge-step pair" in treatments[paired], treatments[paired]
    # The newest 20 of the rest stay: the young one and the 19 newest old ones; the 7 oldest go.
    newest = [name for name in [young] + old if "newest %d" % common.SEALED_NEWEST in treatments[name]]
    assert newest == [young] + old[:19], newest
    assert [name for name in old if treatments[name] == "go"] == old[19:], treatments
    assert "not known" in treatments[patched] or "newest" in treatments[patched], treatments[patched]
    # The null: with no pairs, the pair's set is the oldest, and goes.
    assert {row["name"]: row["treatment"] for row in plan_sets(sets, Evidence(""), current, [], now)}[paired] == "go"
    # A cited set stays as cited, and leaves its place among the newest to the next one.
    cited = {row["name"]: row["treatment"] for row in plan_sets(sets, Evidence("see %s" % old[0]), current, [], now, pairs=pairs)}
    assert cited[old[0]] == "stay: cited" and "newest" in cited[old[19]], cited
    # Another kind keeps 30 days by its folder's time; the CSV's later Modified keeps it too.
    assert treatments["f300"] == "go", treatments["f300"]
    csv_path = os.path.join(temp, "sealed", "wiztree.csv")
    stamp = time.strftime("%Y/%m/%d %H:%M:%S", time.localtime(now - 86400))
    with open(csv_path, "w", encoding="utf-8-sig", newline="") as file:
        file.write("Generated by WizTree\n")
        file.write("File Name,Size,Allocated,Modified,Attributes,Files,Folders\n")
        file.write('"%s\\",999,0,%s,0,1,1\n' % (sets, stamp))
        file.write('"%s\\",123000000,0,%s,0,1,0\n' % (os.path.join(sets, old[0]), stamp))
        file.write('"%s\\",5,0,%s,0,1,0\n' % (os.path.join(sets, "f300"), stamp))
        file.write('"%s\\",7,0,%s,0,1,0\n' % (os.path.join(sets, "f300", "deeper"), stamp))
    sizes = read_sizes_csv(csv_path, sets)
    assert set(sizes) == {os.path.normcase(old[0]), "f300"} and sizes[os.path.normcase(old[0])][0] == 123000000, sizes
    # Verdict 613: an export with no banner line reads the same.
    bare_csv = os.path.join(temp, "sealed", "wiztree-bare.csv")
    with open(csv_path, encoding="utf-8-sig") as source, open(bare_csv, "w", encoding="utf-8-sig", newline="") as bare:
        bare.writelines(source.readlines()[1:])
    assert read_sizes_csv(bare_csv, sets) == sizes, read_sizes_csv(bare_csv, sets)
    with_sizes = {row["name"]: row for row in plan_sets(sets, Evidence(""), current, [], now, sizes, pairs)}
    assert with_sizes[old[0]]["size"] == 123000000 and with_sizes[current]["size"] is None and "younger" in with_sizes["f300"]["treatment"], with_sizes["f300"]
    assert set_size(with_sizes[current]) == "size ?" and set_size(with_sizes[old[0]]) == gigabytes(123000000)
    # merge_step's pairs: refs/merge-step/<branch> of each repo with its kept pair in the other.
    repos = os.path.join(temp, "sealed", "repos")
    plugin, mge = os.path.join(repos, "nirender-plugin"), os.path.join(repos, "MGE-XE-G7-render-link")
    commits = {}
    for repo in (plugin, mge):
        os.makedirs(repo)
        subprocess.run(["git", "-C", repo, "init", "-q"], check=True, env=shared.git_env())
        for message in ("one", "two"):
            subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", message],
                           check=True, env=shared.git_env())
            # git_env: in a pre-commit hook GIT_DIR names the hook's repository, and git would answer for it.
            commits[(repo, message)] = subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], capture_output=True, text=True, check=True,
                                                      env=shared.git_env()).stdout.strip()
    run = lambda repo, *args: subprocess.run(["git", "-C", repo, *args], check=True, env=shared.git_env())  # noqa: E731
    run(plugin, "update-ref", "refs/merge-step/master", commits[(plugin, "two")])
    run(mge, "update-ref", "refs/merge-step-pair/plugin/" + commits[(plugin, "two")], commits[(mge, "one")])
    run(mge, "update-ref", "refs/merge-step-pair/plugin/" + commits[(plugin, "one")], commits[(mge, "two")])
    run(mge, "update-ref", "refs/merge-step/feature/x", commits[(mge, "two")])
    run(plugin, "update-ref", "refs/merge-step-pair/mge/" + commits[(mge, "two")], commits[(plugin, "one")])
    found = merge_step_pairs(plugin, mge)
    assert found == {(commits[(plugin, "two")][:8], commits[(mge, "one")][:8]), (commits[(plugin, "one")][:8], commits[(mge, "two")][:8])}, found
    # The null: a pair ref of a commit that no refs/merge-step names is not a pair of the next rounds.
    run(plugin, "update-ref", "-d", "refs/merge-step/master")
    assert merge_step_pairs(plugin, mge) == {(commits[(plugin, "one")][:8], commits[(mge, "two")][:8])}
    assert merge_step_pairs(None, mge) == set()


def write_export(path, root, rows, *, banner=True, age_hours=0.0, files=None):
    """A WizTree CSV export in WizTree 4.33's form (read on its export of a sample folder, 2026-11-23): the banner, the
    header, the root's line first; a folder's name ends with a separator. `rows`: (path under root, size, on disk,
    attributes); a path that ends with a separator is a folder. `files`: the root's count of files, which an export of
    folders only gives too (143930 in the export of E:\\nirender-keep of 2026-11-22); by default the file rows."""
    stamp = "2026/11/22 19:22:10"
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8-sig", newline="") as file:
        if banner:
            file.write("Generated by WizTree 4.33 22/11/2026 7:23:03 PM (You can hide this message by making a donation)\r\n")
        file.write("File Name,Size,Allocated,Modified,Attributes,Files,Folders,DRIVECAPACITY,FREESPACE,USEDSPACE,RESERVEDSPACE\r\n")
        files = sum(not name.endswith("\\") for name, _, _, _ in rows) if files is None else files
        file.write('"%s\\",%d,0,%s,0,%d,0,999036022784,106807623680,892228399104,0\r\n' % (root, sum(size for _, size, _, _ in rows), stamp, files))
        for name, size, disk, attributes in rows:
            file.write('"%s",%d,%d,%s,%d,0,0\r\n' % (os.path.join(root, name), size, disk, stamp, attributes))
    moment = time.time() - age_hours * 3600
    os.utime(path, (moment, moment))


def loaded_evidence(text):
    """An Evidence of the form of `Evidence.load`: its text is read by `read()`, and a question that the read did not
    answer raises common.NotAnswered."""
    return Evidence(None, [], (), [("text", text)], least=0)


def planned_twice(first, second, evidence, change):
    """The order of `clean`: `first` asks its questions inside recording(), read() answers them, `change` makes what
    appears during the cleaning, and `second` makes the plan. Returns (the plan, its output lines)."""
    with evidence.recording(), contextlib.redirect_stdout(io.StringIO()):
        first()
    evidence.read()
    change()
    output = io.StringIO()
    with contextlib.redirect_stdout(output):
        plan = second()
    return plan, output.getvalue().splitlines()


def self_test_not_answered_sets(temp, now):
    """A set that a build makes during the cleaning stays, with a line; the other sets keep their treatments."""
    sets = os.path.join(temp, "not-answered", "mgebuilds")
    for name in ("f100", "f101", "f194", "f195"):
        os.makedirs(os.path.join(sets, name))
        os.utime(os.path.join(sets, name), (now - 40 * 86400, now - 40 * 86400))
    late = "s-4a3cf9c2-11111111-22222222"
    text = "a record names f100"

    def plan():
        return {row["name"]: row["treatment"] for row in plan_sets(sets, evidence, "f195", [], now)}

    evidence = loaded_evidence(text)
    treatments, lines = planned_twice(plan, plan, evidence, lambda: os.makedirs(os.path.join(sets, late)))
    assert treatments[late] == NOT_ANSWERED_SET, treatments
    assert lines == [common.not_answered_line(os.path.join(sets, late))], lines
    # The rules do not change for the sets that the read answered for.
    answered = {row["name"]: row["treatment"] for row in plan_sets(sets, Evidence(text), "f195", [], now)}
    old = ("f100", "f101", "f194", "f195")
    assert {name: treatments[name] for name in old} == {name: answered[name] for name in old}, (treatments, answered)
    assert treatments["f101"] == "go", treatments
    rows = plan_sets(sets, evidence, "f195", [], now)
    assert act_on_sets(rows) == 0, open(common.LOG).read()
    assert os.path.isdir(os.path.join(sets, late)) and not os.path.exists(os.path.join(sets, "f101"))


def self_test_not_answered_runs(temp, now):
    """A run that appears during the cleaning, and an old run that gets a new dump then, stay whole, with a line each;
    neither is in the list of labels. The other runs keep their treatments."""
    def stamp(days):
        return time.strftime("%Y%m%d-%H%M%S", time.localtime(now - days * 86400))

    root = os.path.join(temp, "not-answered", "results")
    names = {"old": stamp(10) + "-old-run", "dumped": stamp(12) + "-gets-a-dump", "late": stamp(0.001) + "-late-label"}
    for name in (names["old"], names["dumped"]):
        os.makedirs(os.path.join(root, name))
        with open(os.path.join(root, name, "a.png"), "w") as out:
            out.write("x" * 100)
    text = "nothing that names a run"

    def change():
        os.makedirs(os.path.join(root, names["late"]))
        with open(os.path.join(root, names["dumped"], "Morrowind.exe.4242.dmp"), "w") as out:
            out.write("x")

    def plan():
        plans = [(root, plan_root(root, evidence, now))]
        return plans, label_names(plans, evidence)

    evidence = loaded_evidence(text)
    (plans, labels), lines = planned_twice(plan, plan, evidence, change)
    treatments = {row["name"]: row["treatment"] for row in plans[0][1]}
    assert treatments[names["dumped"]] == "running" and treatments[names["late"]] == "running", treatments
    assert treatments[names["old"]] == "trim", treatments
    assert labels == [], labels
    assert sorted(lines) == sorted(common.not_answered_line(os.path.join(root, names[kind])) for kind in ("dumped", "late")), lines
    # The rules do not change for the run that the read answered for.
    answered = {row["name"]: row["treatment"] for row in plan_root(root, Evidence(text), now)}
    assert answered[names["old"]] == treatments[names["old"]] and answered[names["dumped"]] == "trim", answered


def self_test_not_answered_dumps(temp, now):
    """A dump that appears during the cleaning, in a new folder, stays, with a line; the other dumps keep their
    treatments."""
    place = os.path.join(temp, "not-answered", "mwdumps")
    os.makedirs(place)
    old = os.path.join(place, "Morrowind.exe.111.dmp")
    with open(old, "w") as out:
        out.write("x" * 100)
    os.utime(old, (now - 40 * 86400, now - 40 * 86400))
    late = os.path.join(place, "late-crash", "Morrowind.exe.4242.dmp")
    text = "nothing that names a dump"

    def change():
        os.makedirs(os.path.dirname(late))
        with open(late, "w") as out:
            out.write("x" * 100)

    def plan():
        return {row["path"]: row["treatment"] for row in plan_dumps([place], evidence, now)}

    evidence = loaded_evidence(text)
    treatments, lines = planned_twice(plan, plan, evidence, change)
    assert treatments[late] == "stay", treatments
    assert lines == [common.not_answered_line(late)], lines
    # The rules do not change for the dump that the read answered for.
    answered = {row["path"]: row["treatment"] for row in plan_dumps([place], Evidence(text), now)}
    assert treatments[old] == answered[old] and treatments[old] != "stay", (treatments, answered)


def self_test_exports(temp, now):
    """D587, W565: the trees of the export places come from WizTree exports, and no tree there is walked."""
    saved = (common.EXPORT_PLACES, common.EXPORT_GLOB, common.EXPORTS)
    place = os.path.join(temp, "e-place")
    exports_glob = os.path.join(temp, "wiztree-*", "*.csv")
    common.EXPORT_PLACES, common.EXPORT_GLOB, common.EXPORTS = [place], exports_glob, None
    try:
        def stamp(days):
            return time.strftime("%Y%m%d-%H%M%S", time.localtime(now - days * 86400))

        old, new = stamp(10) + "-old", stamp(0.5) + "-new"
        # On the disk: the two runs, and in the old one a file that the export does not hold. A walk would see it.
        for name in (old, new):
            os.makedirs(os.path.join(place, "runs", name))
        with open(os.path.join(place, "runs", old, "after-the-export.png"), "w") as out:
            out.write("w" * 5000)
        # No export yet: the place is not walked.
        try:
            files_in(os.path.join(place, "runs", old))
            raise AssertionError("a tree of an export place with no export was walked")
        except common.NotExported:
            pass
        assert walk(os.path.join(place, "runs", old)) == (0, 0, 0.0, [], 1)
        assert plan_dumps([os.path.join(place, "runs")], Evidence(""), now) == [], "the dumps of a place with no export stay unread"
        assert any("no WizTree export of the files of %s" % place in problem for problem in common.export_problems(now))

        # A folders-only export lists no files, and is said.
        write_export(os.path.join(temp, "wiztree-1", "folders.csv"), place, [("runs\\", 7, 0, 16)], age_hours=2, files=5)
        common.EXPORTS = None
        assert common.export_of(os.path.join(place, "runs")) is None and common.exports()[0].folders_only
        folders_line = [problem for problem in common.export_problems(now) if "only an export of its folders" in problem]
        # Verdict 664: the line says what to make, a files export, not the export of folders only that it refuses.
        assert folders_line and "export of files and folders" in folders_line[0] and "/admin=0" in folders_line[0], folders_line

        # A files export, without the banner (verdict 613). The run made after it is not in it.
        link = os.path.join("runs", old, "link\\")
        rows = [("runs\\", 1303, 0, 16), ("runs\\%s\\" % old, 1303, 0, 16), ("runs\\%s\\host-a.png" % old, 300, 4096, 32),
                ("runs\\%s\\progress.log" % old, 3, 0, 32), (link, 0, 0, 1040), (os.path.join(link, "under-the-link.txt"), 999, 0, 32),
                ("runs\\%s\\Morrowind.exe.900.dmp" % old, 1000, 100, 32), ("other\\", 0, 0, 16), ("other\\note.txt", 0, 0, 32)]
        write_export(os.path.join(temp, "wiztree-2", "e-place.csv"), place, rows, banner=False, age_hours=1)
        with open(os.path.join(temp, "wiztree-2", "text.csv"), "w") as out:
            out.write("no export\r\n")
        common.EXPORTS = None
        export = common.export_of(place)
        assert export is not None and not export.folders_only and export.path.endswith("e-place.csv"), common.exports()
        # The newest export of a root wins: the files export replaces the older export of folders only.
        assert common.find_exports(exports_glob) == [os.path.join(temp, "wiztree-2", "e-place.csv")], common.find_exports(exports_glob)
        listed = sorted(os.path.basename(path) for path, _, _ in files_in(os.path.join(place, "runs", old)))
        assert listed == ["Morrowind.exe.900.dmp", "host-a.png", "progress.log"], "the export's files, none of a walk, none through the link: %s" % listed
        size, count, _, links, unread = walk(os.path.join(place, "runs", old))
        assert (size, count, unread) == (1303, 3, 0) and [os.path.basename(path) for path in links] == ["link"], (size, count, links, unread)
        assert common.export_problems(now) == [], common.export_problems(now)

        # The runs: the old one from the export, the new one not in it stays unread.
        plans = {row["name"]: row for row in plan_root(os.path.join(place, "runs"), Evidence(""), now)}
        assert set(plans) == {old} and plans[old]["treatment"] == "trim" and [os.path.basename(f[0]) for f in plans[old]["heavy"]] == ["host-a.png"], plans
        # host-a.png is in the export and not on the disk: the trim has nothing to take there, and no failure.
        assert trim_run(plans[old]) == [] and os.path.exists(os.path.join(place, "runs", old, "after-the-export.png"))
        # The dump's size on the disk is the export's: packed, so it is not packed again.
        dumps = plan_dumps([os.path.join(place, "runs")], Evidence(""), now)
        assert [(row["disk"], row["attribute"], row["treatment"]) for row in dumps] == [(100, False, "stay")], dumps

        # The evidence: the text that the export names is read, and an old export is a problem.
        os.makedirs(os.path.join(place, "other"))
        with open(os.path.join(place, "other", "note.txt"), "w") as out:
            out.write("a record of %s" % new)
        keep_list = os.path.join(temp, "keep-e.txt")
        with open(keep_list, "w") as out:
            out.write("")
        evidence = Evidence.load(folders=[os.path.join(place, "other")], names=[], repos=[], least=0, keep_list=keep_list).read()
        assert evidence.cites_run(new) and evidence.problems == [], evidence.problems
        # The older export of folders only stays older, or it would be the newest of the root.
        os.utime(os.path.join(temp, "wiztree-1", "folders.csv"), (now - 30 * 3600, now - 30 * 3600))
        os.utime(export.path, (now - 25 * 3600, now - 25 * 3600))
        common.EXPORTS = None
        stale = Evidence.load(folders=[os.path.join(place, "other")], names=[], repos=[], least=0, keep_list=keep_list).read()
        assert any("hours old, more than 24" in problem for problem in stale.problems), stale.problems
        # A folder of the place that the export does not hold is no text, and the load says so.
        os.makedirs(os.path.join(place, "later"))
        os.utime(export.path, (now, now))
        common.EXPORTS = None
        later = Evidence.load(folders=[os.path.join(place, "later")], names=[], repos=[], least=0, keep_list=keep_list).read()
        assert any("cannot be read" in problem and "later" in problem for problem in later.problems), later.problems
    finally:
        common.EXPORT_PLACES, common.EXPORT_GLOB, common.EXPORTS = saved


def self_test():
    common.self_test_common()
    assert dump_treatment(40, False, True) == "remove" and dump_treatment(40, True, True) == "compress" and dump_treatment(40, True, False) == "stay"
    assert dump_treatment(5, False, True) == "compress" and dump_treatment(0.5, False, True) == "stay"
    assert needs_compressing(1 << 30, 1 << 29, True) and needs_compressing(1 << 30, 1 << 30, False)
    assert not needs_compressing(1 << 30, 1 << 27, False) and not needs_compressing(1 << 10, 1 << 10, False)
    now = time.time()

    def stamp(days):
        return time.strftime("%Y%m%d-%H%M%S", time.localtime(now - days * 86400))

    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
        common.LOG = os.path.join(temp, "test.log")
        root = os.path.join(temp, "results")
        names = {"running": stamp(0.01) + "-a", "young": stamp(1) + "-b", "trim": stamp(10) + "-c", "expired": stamp(40) + "-d", "cited": stamp(50) + "-e", "kept": stamp(55) + "-k"}
        # A cited run past 2 days trims and does not expire; only the keep list keeps a run whole (D152).
        expected = {kind: "trim" if kind == "cited" else kind for kind in names}
        for name in names.values():
            os.makedirs(os.path.join(root, name, "sub"))
            for file in ("a.png", "b.nircap", "c.txt", "d.dmp", os.path.join("sub", "e.log"), os.path.join("sub", "f.png"), "g.ess"):
                with open(os.path.join(root, name, file), "w") as out:
                    out.write("x" * 100)
        # A folder that is no run, and a run's name that is a link: neither is touched.
        os.makedirs(os.path.join(root, "bench"))
        with open(os.path.join(root, "bench", "keep.png"), "w") as out:
            out.write("y")
        outside = os.path.join(temp, "outside")
        os.makedirs(outside)
        with open(os.path.join(outside, "precious.txt"), "w") as out:
            out.write("z" * 1000)
        link_run = os.path.join(root, stamp(60) + "-link")
        subprocess.run(["cmd", "/c", "mklink", "/J", link_run, outside], capture_output=True, check=True)
        # A junction inside a run that goes: the removal takes the link and leaves its target.
        subprocess.run(["cmd", "/c", "mklink", "/J", os.path.join(root, names["expired"], "results"), outside], capture_output=True, check=True)
        subprocess.run(["cmd", "/c", "mklink", "/J", os.path.join(root, names["trim"], "results"), outside], capture_output=True, check=True)

        evidence = Evidence("see %s in a record" % names["cited"], kept={os.path.join(root, names["kept"]).replace("\\", "/").upper()})
        rows = plan_root(root, evidence, now)
        by_name = {row["name"]: row for row in rows}
        assert len(rows) == 6, rows
        for kind, name in names.items():
            assert by_name[name]["treatment"] == expected[kind], (kind, by_name[name]["treatment"])
        for kind in ("trim", "cited"):
            assert sorted(os.path.basename(file[0]) for file in by_name[names[kind]]["heavy"]) == ["a.png", "b.nircap", "f.png"], kind
            assert freed_by(by_name[names[kind]]) == 300, kind
        assert freed_by(by_name[names["expired"]]) == 700 and freed_by(by_name[names["young"]]) == 0 and freed_by(by_name[names["kept"]]) == 0
        before = {name: sorted(file[0] for file in files_in(os.path.join(root, name))) for name in names.values()}
        assert act_on_root(rows) == 0, open(common.LOG).read()
        assert not os.path.lexists(os.path.join(root, names["expired"]))
        for name in (names["running"], names["young"], names["kept"]):
            assert sorted(file[0] for file in files_in(os.path.join(root, name))) == before[name], name
        for kind, until in (("trim", "until the run expires"), ("cited", "do not expire")):
            trimmed = os.path.join(root, names[kind])
            left = sorted(["c.txt", "d.dmp", os.path.join("sub", "e.log"), "g.ess", "trimmed.txt"])
            assert sorted(os.path.relpath(file[0], trimmed) for file in files_in(trimmed)) == left, kind
            note = open(os.path.join(trimmed, "trimmed.txt")).read()
            assert "a.png" in note and until in note, (kind, note)
        trimmed = os.path.join(root, names["trim"])
        assert os.path.lexists(os.path.join(trimmed, "results")), "a trim leaves a link"
        assert os.path.getsize(os.path.join(outside, "precious.txt")) == 1000
        assert os.path.exists(os.path.join(root, "bench", "keep.png")) and os.path.lexists(link_run)
        # A second pass has nothing to do: the trims are done, and the notes do not grow. The cited run stays
        # trimmed at any age, and the kept run whole.
        notes = {kind: os.path.getsize(os.path.join(root, names[kind], "trimmed.txt")) for kind in ("trim", "cited")}
        assert act_on_root(plan_root(root, evidence, now)) == 0
        assert all(os.path.getsize(os.path.join(root, names[kind], "trimmed.txt")) == size for kind, size in notes.items())
        later = {row["name"]: row["treatment"] for row in plan_root(root, evidence, now + 400 * 86400)}
        assert later[names["cited"]] == "trim" and later[names["kept"]] == "kept" and later[names["trim"]] == "expired", later
        # The null: without its line on the keep list, the kept run is an uncited old run, and goes.
        assert {row["name"]: row["treatment"] for row in plan_root(root, Evidence(""), now)}[names["kept"]] == "expired"

        # W359: the list of uncited runs whose label the text holds leaves out a run of the keep list. Both runs below
        # have their label in the text and no time; only the one off the list is named. The null: the same run without
        # its line on the list is named.
        labelled = {"kept": stamp(70) + "-sky-pair-kept", "other": stamp(71) + "-sky-pair-other"}
        for name in labelled.values():
            os.makedirs(os.path.join(root, name))
        text = "the runs sky-pair-kept and sky-pair-other"
        kept_line = {os.path.join(root, labelled["kept"]).replace("\\", "/").upper()}
        listed = label_names([(root, plan_root(root, Evidence(text, kept=kept_line), now))], Evidence(text, kept=kept_line))
        assert listed == [labelled["other"]], listed
        unlisted = label_names([(root, plan_root(root, Evidence(text), now))], Evidence(text))
        assert unlisted == sorted(labelled.values()), unlisted

        # A dump that a record names cites its old run, though the record does not name the run: the run stays trimmed.
        with_dump = stamp(45) + "-f"
        os.makedirs(os.path.join(root, with_dump))
        with open(os.path.join(root, with_dump, "Morrowind.exe.777.dmp"), "w") as out:
            out.write("d")
        kept_run = {row["name"]: row for row in plan_root(root, Evidence("the file Morrowind.exe.777.dmp"), now)}[with_dump]
        assert kept_run["treatment"] == "trim" and kept_run["cited"], kept_run["treatment"]

        # A real LZX, on a dump in a folder of its own.
        place = os.path.join(temp, "full-dumps-x")
        os.makedirs(os.path.join(place, "cited-sub"))
        big = os.path.join(place, "Morrowind.exe.100.dmp")
        with open(big, "wb") as out:
            out.write(b"\0" * (1 << 21))
        old = now - 3 * 86400
        os.utime(big, (old, old))
        gone = os.path.join(place, "Morrowind.exe.200.dmp")
        kept = os.path.join(place, "Morrowind.exe.300.dmp")
        sub = os.path.join(place, "cited-sub", "Morrowind.exe.400.dmp")
        for path in (gone, kept, sub):
            with open(path, "wb") as out:
                out.write(b"\0" * 10)
            os.utime(path, (now - 40 * 86400, now - 40 * 86400))
        with open(os.path.join(place, "notes.txt"), "w") as out:
            out.write("a note")
        os.utime(os.path.join(place, "notes.txt"), (now - 40 * 86400, now - 40 * 86400))
        rows = plan_dumps([place, os.path.join(temp, "none")], Evidence("Morrowind.exe.300.dmp and the folder cited-sub"), now)
        treatments = {os.path.basename(row["path"]): row["treatment"] for row in rows}
        assert treatments == {"Morrowind.exe.100.dmp": "compress", "Morrowind.exe.200.dmp": "remove", "Morrowind.exe.300.dmp": "stay", "Morrowind.exe.400.dmp": "stay"}, treatments
        assert act_on_dumps(rows) == 0, open(common.LOG).read()
        assert not os.path.exists(gone) and os.path.exists(kept) and os.path.exists(sub) and os.path.exists(os.path.join(place, "notes.txt"))
        assert on_disk(big) < os.path.getsize(big) / 2 and os.path.getsize(big) == 1 << 21, on_disk(big)
        with open(big, "rb") as check:
            assert check.read(16) == b"\0" * 16
        assert not any(row["treatment"] == "compress" for row in plan_dumps([place], Evidence(""), now)), "a dump packed with LZX is left alone"
        # The name of the place itself counts, unless it says only what kind of place it is.
        cited_place = plan_dumps([place], Evidence("full-dumps-x"), now + 40 * 86400)
        assert all(row["treatment"] != "remove" for row in cited_place), cited_place
        plain = os.path.join(temp, "mwdumps")
        os.makedirs(plain)
        shutil.copy2(kept, os.path.join(plain, "Morrowind.exe.500.dmp"))
        assert plan_dumps([plain], Evidence("mwdumps"), now)[0]["treatment"] == "remove"

        # The dumps of the runs on E: go with their runs, by the runs' pointer files.
        assert dump_treatment(40, False, True, "expired") == "remove" and dump_treatment(2, False, True, "expired") == "remove"
        assert dump_treatment(40, True, False, "expired") == "stay"
        assert all(dump_treatment(40, False, False, run) == "stay" for run in ("kept", "running", "young", "trim"))
        assert dump_treatment(40, False, True, "trim") == "compress"
        runs, kept_dumps = os.path.join(temp, "pointer-runs"), os.path.join(temp, "dumps")
        # Each run at its own time of day: a short citation counts by the time alone.
        names = {"expired": stamp(45.01) + "-old", "young": stamp(1.02) + "-new", "cited": stamp(46.03) + "-kept", "trim": stamp(10.04) + "-trim"}
        targets = {}
        for kind, name in names.items():
            os.makedirs(os.path.join(runs, name))
            os.makedirs(os.path.join(kept_dumps, name))
            target = os.path.join(kept_dumps, name, "Morrowind.exe.%d.dmp" % (len(targets) + 10))
            with open(target, "wb") as out:
                out.write(b"\0" * 10)
            os.utime(target, (now - 40 * 86400, now - 40 * 86400))
            with open(os.path.join(runs, name, common.DUMPS_FILE), "w", encoding="utf-8") as out:
                out.write("%s\t10\tC:\\tmp\\mwdumps (Windows Error Reporting)\n" % target.upper())
            targets[kind] = target
        # Two dumps that no pointer names: one in the folder of a cited run that is gone, one of no cited run.
        orphans = {"cited": stamp(50.05) + "-gone", "uncited": stamp(51.06) + "-lost"}
        for kind, name in orphans.items():
            os.makedirs(os.path.join(kept_dumps, name))
            target = os.path.join(kept_dumps, name, "MWSE_MiniDump.dmp")
            with open(target, "wb") as out:
                out.write(b"\0" * 10)
            os.utime(target, (now - 40 * 86400, now - 40 * 86400))
            targets["orphan " + kind] = target
        evidence = Evidence("a record of %s, and the short citation %s" % (names["cited"], orphans["cited"][8:16]))
        plans = [(runs, plan_root(runs, evidence, now))]
        # The cited run is past 2 days: it is trimmed, and its dump stays with it.
        assert {row["name"]: row["treatment"] for row in plans[0][1]} == {names[kind]: "trim" if kind == "cited" else kind for kind in names}, plans
        owners = dump_owners(plans)
        assert set(owners) == {os.path.normcase(targets[kind]) for kind in names}, owners
        rows = {row["path"]: row for row in plan_dumps([kept_dumps], evidence, now, owners)}
        treatments = {kind: rows[target]["treatment"] for kind, target in targets.items()}
        assert treatments == {"expired": "remove", "young": "stay", "cited": "stay", "trim": "stay", "orphan cited": "stay", "orphan uncited": "remove"}, treatments
        assert rows[targets["young"]]["run"] == names["young"] and rows[targets["orphan uncited"]]["run"] is None
        # The null: without the pointers the dumps of the young and the trimmed run would go.
        bare = {row["path"]: row["treatment"] for row in plan_dumps([kept_dumps], evidence, now)}
        assert bare[targets["young"]] == "remove" and bare[targets["trim"]] == "remove" and bare[targets["cited"]] == "stay", bare
        # The runs' dumps are no evidence, and no other folder lists them.
        assert common.KEPT_DUMPS not in common.evidence_folders() and os.path.basename(common.KEPT_DUMPS) in PLAIN_DUMP_ROOTS
        assert common.KEPT_DUMPS in DUMP_PLACES

        # The sets.
        sets = os.path.join(temp, "mgebuilds")
        for name in ("f100", "f101", "f102", "f193", "f194", "f195", "vd-a"):
            os.makedirs(os.path.join(sets, name))
            with open(os.path.join(sets, name, "d3d8.dll"), "w") as out:
                out.write("x")
            os.utime(os.path.join(sets, name, "d3d8.dll"), (now - 40 * 86400, now - 40 * 86400))
        os.utime(os.path.join(sets, "f102", "d3d8.dll"), (now, now))
        subprocess.run(["cmd", "/c", "mklink", "/J", os.path.join(sets, "f101", "link"), outside], capture_output=True, check=True)
        # No set is walked (D587): the age of a set of another kind is its folder's time.
        for name in ("f100", "f101", "f193", "f194", "f195", "vd-a"):
            os.utime(os.path.join(sets, name), (now - 40 * 86400, now - 40 * 86400))
        os.utime(os.path.join(sets, "f102"), (now, now))
        running = [{"pid": 7, "name": "x.exe", "exe": os.path.join(sets, "f193", "x.exe"), "command": "", "cwd": ""}]
        rows = plan_sets(sets, Evidence("a record names f100"), "f195", running, now)
        treatments = {row["name"]: row["treatment"] for row in rows}
        assert treatments["f100"] == "stay: cited" and treatments["f101"] == "go" and "younger" in treatments["f102"], treatments
        assert treatments["f193"] == "stay: in use" and "the one before" in treatments["f194"] and "the one before" in treatments["f195"] and treatments["vd-a"] == "go", treatments
        # A current set with no number stays by its name. With no current set known, no set goes.
        by_name_rows = {row["name"]: row["treatment"] for row in plan_sets(sets, Evidence(""), "vd-a", [], now)}
        assert "the current" in by_name_rows["vd-a"] and "the current" in by_name_rows["f195"] and by_name_rows["f100"] == "go", by_name_rows
        for unknown in (None, "f999"):
            assert all(row["treatment"].startswith("stay") for row in plan_sets(sets, Evidence(""), unknown, [], now)), unknown
        # A set on the keep list stays, and the others go as before.
        listed = {row["name"]: row["treatment"] for row in plan_sets(sets, Evidence("a record names f100", kept={os.path.join(sets, "vd-a")}), "f195", running, now)}
        assert listed["vd-a"] == "stay: on the keep list" and listed["f101"] == "go", listed
        assert all(row["size"] is None for row in rows) and "of no known size" in known_sizes(rows), rows
        assert act_on_sets(rows) == 0, open(common.LOG).read()
        assert not os.path.exists(os.path.join(sets, "f101")) and not os.path.exists(os.path.join(sets, "vd-a")) and os.path.exists(os.path.join(sets, "f100"))
        assert os.path.getsize(os.path.join(outside, "precious.txt")) == 1000
        self_test_sealed_sets(temp, now)
        self_test_exports(temp, now)
        self_test_not_answered_sets(temp, now)
        self_test_not_answered_runs(temp, now)
        self_test_not_answered_dumps(temp, now)

        # A file that cannot go is said, and what could go is gone.
        tree = os.path.join(temp, "held")
        os.makedirs(tree)
        with open(os.path.join(tree, "b.txt"), "w") as out:
            out.write("x")
        held = os.path.join(tree, "a.txt")
        with open(held, "w") as out:
            out.write("x")
            links, failures = remove_tree(tree)
        assert links == [] and any("a.txt" in path for path, _ in failures), failures
        assert os.path.exists(held) and not os.path.exists(os.path.join(tree, "b.txt"))
    print("clean_results self-test: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
