"""The stage "mwse start" of an MWSE round of merge_step.py (W736): two short starts of the game, the base set and then
the round's set, and a check of each start's MWSE.log against the other.

    python -I tools/mwse_start.py run --base-build <set> --now-build <set> --tag <commit10>
    python -I tools/mwse_start.py compare <base run folder> <now run folder>   # the check of two runs: no start
    python -I tools/mwse_start.py --self-test    # the tests of the pure parts: no game

The replay gate cannot see an MWSE change: it replays captures with numidium.exe, and MWSE.dll is in no replay. This
stage loads the MWSE.dll of each set in a real game. Each start is one run of tools/run_own_device.py from this tree:
the main menu, the load of quiksave.ess, and the one step "exterior" at Seyda Neen, at 12 o'clock in clear weather,
with a budget of 200 s. Not a timing run. Each run folder is a folder of this tree's results, and the output names both.

Why two starts: the test install logs the Lua errors of other mods with any MWSE (the W723 night's MWSE.log has 39 such
lines, for example "Error in event callback: .\\Data Files\\MWSE\\mods\\mer\\shoparound\\common.lua:60: attempt to index
a nil value"). So the rule is not "no error", but "no error that the base start does not have".

The check:
- The runner's exit code of each start is 0 (DONE within the budget). A base start with another code is NOT RUN (exit
  code 5): the stage cannot judge with no base. A start of the round with another code fails; exit code 5 of the runner
  (a crash at the close after DONE) is exactly the kind of fault that an MWSE change can add.
- MWSE.log of the round's start has no line with "is not installed": MWSE's refusals of its own patches
  (MWSE/PatchUtil.cpp). This rule is absolute.
- The error kinds: each line of MWSE.log with the word "error" or "errors" (any case) or "stack traceback", with the
  times and the hex addresses put to "N" and the spaces made one. A Lua place ("common.lua:60") stays as it is, so a new
  error at another line of a file that logs one already is a new kind. A kind of the round's start that the base start
  does not have fails, with its first line. A kind of the base only is a line, not a failure.

Exit codes: 0 PASS, 1 FAIL, 5 NOT RUN (a "NOT RUN: <reason>" line; common.NOT_RUN_EXIT, as merge_step.py reads it).

Limits: an error of a later part of the game (a menu, a far cell) does not show in a short start. A kind that comes by
chance (the time of an event) can show in one start and not in the other: the line names it, and a person judges it
(merge_step.py --hand-pass, D673). The starts run MWSE only, so a change of CSSE alone gets no check here.
"""
import argparse
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import NOT_RUN_EXIT  # noqa: E402
from make_play_set import SmokeFailed, newest_run, say, wait_clean  # noqa: E402

TREE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PASS_EXIT, FAIL_EXIT = 0, 1
# The start of each run: the runner's own start, then one exterior step.
START_ARGS = ("--no-build", "--steps", "exterior", "--exterior", "Seyda Neen", "--hour", "12", "--weather", "0")
BUDGET_SECONDS = 200
LABELS = {"base": "mwse-start-base-%s", "now": "mwse-start-now-%s"}
MWSE_LOG = "MWSE.log"
# The runner's exit codes (run_own_device.py, EXIT_*), for the lines of a failed start.
RUNNER_ENDINGS = {1: "no DONE within the budget, or a fault", 2: "a usage fault", 3: "ended by hand", 4: "the plain game: MGE XE fell back",
                  5: "a crash at the close after DONE", 6: "a fault of the stage shaders", 7: "the distant land was built again",
                  8: "the GPU device was lost"}
ERROR_LINE = re.compile(r"\berrors?\b|stack traceback", re.IGNORECASE)
NOT_INSTALLED = "is not installed"
# A time of a log line: 00:03.623, 12:34:56, 12:34:56.789.
TIME = re.compile(r"(?<![\w.:])\d{1,2}:\d{2}(?::\d{2})?(?:\.\d+)?(?![\w:])")
# A hex address: 0x6a9d83, or 8 hex digits alone (0700FF68).
HEX_ADDRESS = re.compile(r"\b0x[0-9a-fA-F]+\b|\b[0-9a-fA-F]{8}\b")


def kind_of(line):
    """The error kind of a log line: the times and the hex addresses put to N, and the spaces made one."""
    text = TIME.sub("N", line.strip())
    text = HEX_ADDRESS.sub("N", text)
    return " ".join(text.split())


def error_kinds(lines):
    """{kind: the first line of that kind} of the error lines of a log, in their order."""
    kinds = {}
    for line in lines:
        if ERROR_LINE.search(line):
            kinds.setdefault(kind_of(line), line.strip())
    return kinds


def not_installed_lines(lines):
    """MWSE's refusals of its own patches: the lines with "is not installed"."""
    return [line.strip() for line in lines if NOT_INSTALLED in line]


def judge(base_lines, now_lines):
    """(exit code, lines) of the check of the two MWSE.log files, as lists of lines."""
    base, now = error_kinds(base_lines), error_kinds(now_lines)
    new = [line for kind, line in now.items() if kind not in base]
    base_only = [line for kind, line in base.items() if kind not in now]
    refused = not_installed_lines(now_lines)
    lines = ["error kinds: base %d, now %d; new %d, base only %d" % (len(base), len(now), len(new), len(base_only))]
    lines += ["NEW error kind: %s" % line for line in new]
    lines += ["base only (no failure): %s" % line for line in base_only]
    lines += ["NOT INSTALLED: %s" % line for line in refused]
    if new or refused:
        why = []
        if new:
            why.append("%d new error kind(s)" % len(new))
        if refused:
            why.append("%d patch(es) of MWSE not installed" % len(refused))
        return FAIL_EXIT, lines + ["FAIL mwse start: %s" % ", ".join(why)]
    return PASS_EXIT, lines + ["PASS mwse start: no new error kind, no patch refused"]


def read_lines(path):
    """The lines of a log; a log can hold NUL bytes, which stay."""
    with open(path, encoding="utf-8", errors="replace") as file:
        return file.read().splitlines()


def ending_of(code):
    return RUNNER_ENDINGS.get(code, "an unknown ending")


def compare(base_run, now_run):
    """(exit code, lines) of the check of two run folders."""
    for run in (base_run, now_run):
        if not os.path.isfile(os.path.join(run, MWSE_LOG)):
            return NOT_RUN_EXIT, ["NOT RUN: %s has no %s" % (run, MWSE_LOG)]
    return judge(read_lines(os.path.join(base_run, MWSE_LOG)), read_lines(os.path.join(now_run, MWSE_LOG)))


def start(which, build, tag):
    """One start of the set `build`: (the runner's exit code, the run folder). The folder of a start that made none is
    None, with its line."""
    label = LABELS[which] % tag
    wait_clean()
    # The runner refuses a --log in a folder that is not there. A worktree has no results folder until its first run; in
    # the main checkout it is the junction to E:.
    results = os.path.join(TREE, "results")
    os.makedirs(results, exist_ok=True)
    log = os.path.join(results, label + ".txt")
    command = [sys.executable, "tools/run_own_device.py", "--label", label, "--mge-build", build, *START_ARGS,
               "--budget", str(BUDGET_SECONDS), "--log", log]
    say("start %s: %s" % (which, subprocess.list2cmdline(command)))
    began = time.time()
    code = subprocess.run(command, cwd=TREE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL).returncode
    try:
        run = newest_run(TREE, label, began)
    except SmokeFailed as error:
        say("start %s: exit code %d (%s), %s" % (which, code, ending_of(code), error))
        return code, None
    say("start %s: exit code %d%s; the run: %s" % (which, code, "" if code == 0 else " (%s)" % ending_of(code), run))
    return code, run


def run(base_build, now_build, tag):
    """Both starts and their check: the exit code of the stage."""
    try:
        base_code, base_run = start("base", base_build, tag)
        if base_code != 0 or base_run is None:
            say("NOT RUN: the base start did not end with DONE (exit code %d, %s), so there is nothing to compare with" % (base_code, ending_of(base_code)))
            return NOT_RUN_EXIT
        now_code, now_run = start("now", now_build, tag)
    except SmokeFailed as error:
        say("NOT RUN: %s" % error)
        return NOT_RUN_EXIT
    if now_code != 0 or now_run is None:
        say("FAIL mwse start: the start of the round's set gave exit code %d (%s)" % (now_code, ending_of(now_code)))
        return FAIL_EXIT
    code, lines = compare(base_run, now_run)
    for line in lines:
        say(line)
    return code


def self_test():
    # The kinds: times and hex addresses go, a Lua place stays.
    assert kind_of("[Crafting | a.lua | ERROR | 00:03.623] x") == "[Crafting | a.lua | ERROR | N] x"
    assert kind_of("free of 0700FF68 at 0x6a9d83  failed") == "free of N at N failed"
    assert kind_of("Error in event callback: .\\mods\\shop\\common.lua:60: attempt to index a nil value") == \
        "Error in event callback: .\\mods\\shop\\common.lua:60: attempt to index a nil value"
    assert kind_of("at 12:34:56.789 error") == "at N error"
    # The error lines: a word, not a part of a word ("staffterror" is a name of an object).
    lines = ["[LuaManager] ERROR: Failed to run mod initialization script 'x.main':", "stack traceback:",
             "Found existing craftable ab_w_resinstaffterror, merging", "2 errors in the file", "plain line"]
    assert list(error_kinds(lines)) == [lines[0], lines[1], lines[3]], error_kinds(lines)
    base = ["Error in event callback: common.lua:60: attempt to index a nil value", "[x | ERROR | 00:01.000] a"]
    # Equal kinds with other times: PASS.
    code, out = judge(base, ["[x | ERROR | 00:09.500] a", "Error in event callback: common.lua:60: attempt to index a nil value"])
    assert code == PASS_EXIT and out[-1].startswith("PASS"), out
    # The same file at another Lua line: a new kind, FAIL (the Reviewer, design v2).
    code, out = judge(base, base + ["Error in event callback: common.lua:61: attempt to index a nil value"])
    assert code == FAIL_EXIT and any(line.startswith("NEW error kind:") and "common.lua:61" in line for line in out), out
    # A kind of the base only: a line, no failure.
    code, out = judge(base, base[:1])
    assert code == PASS_EXIT and any(line.startswith("base only") for line in out), out
    # A patch that MWSE refused: FAIL, also with no new error kind.
    refused = "[MWSE] The free mouse patch is not installed: the code of the mouse read at 0x4066EE is not the expected code."
    code, out = judge(base, base + [refused])
    assert code == FAIL_EXIT and any(line.startswith("NOT INSTALLED:") for line in out), out
    # The endings of the runner's codes.
    assert ending_of(5) == "a crash at the close after DONE" and ending_of(99) == "an unknown ending"
    # compare with no MWSE.log: NOT RUN.
    missing = os.path.join(TREE, "target", "mwse-start-self-test-missing")
    code, out = compare(missing, missing)
    assert code == NOT_RUN_EXIT and out[0].startswith("NOT RUN:"), out
    say("self-test: PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="the tests of the pure parts: no game")
    sub = parser.add_subparsers(dest="command")
    run_parser = sub.add_parser("run", help="both starts and their check")
    run_parser.add_argument("--base-build", required=True, help="the base set: the installs' MWSE with the round's nirender and render-link")
    run_parser.add_argument("--now-build", required=True, help="the round's set")
    run_parser.add_argument("--tag", required=True, help="a part of the run labels: the round's MWSE commit, 10 digits")
    compare_parser = sub.add_parser("compare", help="the check of two run folders: no start")
    compare_parser.add_argument("base_run")
    compare_parser.add_argument("now_run")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if args.command == "run":
        return run(args.base_build, args.now_build, args.tag)
    if args.command == "compare":
        code, lines = compare(args.base_run, args.now_run)
        for line in lines:
            say(line)
        return code
    parser.error("give run, compare or --self-test")


if __name__ == "__main__":
    sys.exit(main())
