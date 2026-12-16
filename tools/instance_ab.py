"""The A/B stages of the merge step that need the data of a game instance, such as the grass of Outlander-test.

    python -I tools/instance_ab.py run --stage grass --baseline DIR --base-build DIR --now-build DIR --out DIR --render-link TREE
    python -I tools/instance_ab.py --self-test    # the tests of the pure parts: no build, no game

The replay gate (validate_retained.py baseline) replays captures of the testing instance, which holds one grass place,
so no grass code runs in it. A stage of this tool replays a capture of an instance that does hold grass, with the data
of that instance (the distant land, the game folder) and a COPY of its mgeXE.toml. It holds no accepted pictures: the
data of the instance changes at each full regeneration (D128, D129), and a picture of the day before would fail every
merge. The stage compares two builds on the same data, on the same day:

- the BASE set (--base-build), the sealed set of tools/build_set.py of the base pair of both repos, which the merge step
  makes in its round (the stage "base set"). Its manifest names its commits;
- the set UNDER TEST (--now-build), the round's set, which the replay gate replays too (W521).

The replays read the post shaders of the chain of the stage's mgeXE.toml as .wgsl files only (W609 step 5): from the
set, or from the game folder. The instance's Stock Game Folder holds none, as MO2 gives the files of its mods to the game
only. So a stage pins the pack files of its chain that the set does not hold (`packs`; grass: tools/instance-packs.txt,
the form of gate-packs.txt), and the stage replays with a game folder of tools/gate_game.py: links of the stage's game
folder, and the pinned files, read from the render-link commit of the set under test in the --render-link tree with the
list's md5. Without --render-link such a stage is NOT RUN; a pin with another md5, or a fault of the folder, is a FAIL.
The folder is `<out>/gate-game-instance-<stage>`, and the stage removes it at its end. The same folder holds the
placed textures of the stage (`textures`; grass: tools/instance-textures.txt, W800): the grass textures of the
instance's mods, which the Stock Game Folder does not hold either, each at its path under `Textures` from its keep copy
on E: with the list's md5. Without them the helper draws the grass white. Each replay's line prints the helper's line of
white textures ("distant statics: N textures are white"), or says that it printed none.

`run` replays the capture with the base, with the build under test and with the base again, in that order, each with
`--frames-at`. Each picture of the build under test must equal the picture of the base or be within one brightness step
of it (`picture_diff.one_step`, W704, the owner's D871: a line of its own, and never called equal), or within the noise
limit of the owner's D1337 (at most 10 changed pixels, largest difference 2; W851; `picture_step`). The second replay of
the base is the null test, with the same rule (W800, the owner's ruling of 2026-12-14 on a pixel of frame 29 that is not
the same in two replays): each picture of the base must equal its picture of the second replay or be within one
brightness step or the noise limit of it (D1393), with a line of its own; a larger difference, or another hash line, is "noise", and the stage
fails. The base is the build before the merge, so each merge can add one more step. The hash lines of its grass calls
(`MGE_XE_GRASS_HASH=1`: the records in the order of the draw and as a set) must equal those of the base. A picture does
not show the order of the draws; the ordered hash does. When the base prints no hash line, the stage judges the pictures
and prints "hash NOT RUN (base has no hash line)": a FAIL when a picture differs by more than one step, else NOT RUN,
never a PASS.

A stage prints NOT RUN, and exits with code 5, when it cannot judge:

- an input is missing (the capture, the config copy, the distant land, the game folder, a set);
- the game slot is held or reserved for a run that names the instance (the game start regenerates the distant land), its
  status is not "game: free" or "game: held ... by", or a Morrowind.exe from the instance's folder runs;
- a file that the generator writes (`generation_report.toml`, `generation_state.bin`) changed its time or size between the
  first replay and the last;
- the base prints hash lines and none of them holds a grass record (the capture does not reach the code);
- the base prints no hash line, and no picture differs by more than one step (the order of the draws is not judged).

When the base refuses the capture with a format code of the helper (10 the stream format, 11 the extension format), the
build under test replays the same capture. If it plays it, the two builds read two formats: the stage prints "NOT RUN
<stage>: FORMAT CHANGE (...)" and exits with code 6 (FORMAT_CHANGE_EXIT of common.py), which merge_step.py judges with an
evidence file. If it does not, the stage FAILs.

Exit code 0 is a PASS, 1 a FAIL, 5 NOT RUN, 6 a FORMAT CHANGE, 7 a FAIL whose build under test differs from the base
(its pictures by more than one step, or its hash lines) while the base equals itself (DIFFERS_EXIT of common.py). The
inputs of a stage are in `<baseline>/instance/<stage>/`: the capture and `mgeXE.toml`, a copy of the instance's file;
the accepted baseline folder serves when the named one holds none. A planned change of the grass fails the A/B with
code 7, and the Coordinator judges
it from the numbers, as for any planned new look; merge_step.py passes it as JUDGED only with that evidence file (W574).
Noise, an empty hash line, a build under test with no hash line and a replay that does not play stay code 1: no evidence
passes them. A picture in one arm only counts as a replay that does not play (verdict 615).
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field, replace

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import gate_game  # noqa: E402  (the game folder with the pinned packs, W609 step 5)
from common import (BUILD_PARTS, DIFFERS_EXIT, FORMAT_CHANGE_EXIT, NOT_RUN_EXIT, REFUSED_FORMAT_EXITS, build_missing,  # noqa: E402
                    capture_format_in, docs_place, docs_root, format_change, local, missing_docs_text)

PASS, FAIL, NOT_RUN, DIFFERS = 0, 1, NOT_RUN_EXIT, DIFFERS_EXIT
HASH_PREFIX = "grass hash frame "


@dataclass(frozen=True)
class InstanceStage:
    """One capture of a game instance, and what its replay reads."""

    name: str
    capture: str
    config: str
    distant_land: str
    game_dir: str
    frames: str
    # Files of the distant land that the generator writes, checked before the first replay and after the last.
    guard: tuple
    # The variables of the replays.
    env: dict = field(default_factory=dict)
    # The instance's name, as the label of a game run names it, and its folder.
    instance: str = ""
    instance_dir: str = ""
    # The profile of the instance, whose mod list names its resting distant land mod.
    profile: str = ""
    # The pinned post files of the replays' game folder (the form of gate-packs.txt), for the chain shaders of its
    # mgeXE.toml that the game folder does not hold: run_stage makes the folder with tools/gate_game.py. "" for none.
    packs: str = ""
    # The placed textures of that folder (the form of tools/instance-textures.txt, `gate_game.read_placed`), for the
    # textures that the distant land asks for and that the game folder does not hold. "" for none; needs `packs`.
    textures: str = ""

    def land(self):
        """The distant land of the replays: `distant_land` when the stage names one (a test), else the distantland folder
        of the instance's resting mod, the marked mod that is on in its mod list (W521 step 4, `distant_land.py`). With
        no such mod the path names that, and `inputs_missing` lists it."""
        if self.distant_land:
            return self.distant_land
        import distant_land
        try:
            with open(os.path.join(self.instance_dir, "profiles", self.profile, "modlist.txt"), encoding="utf-8", errors="replace") as file:
                name = distant_land.resting_mod(self.instance_dir, file.read().splitlines())
        except (OSError, distant_land.Problem):
            name = None
        return os.path.join(distant_land.mods_folder(self.instance_dir), name or "(no distant land mod is on)", distant_land.DATA)


OUTLANDER = "D:/Modlists/Outlander-test"
GRASS = InstanceStage(name="grass", capture="outlander-pelagiad.nircap", config="mgeXE.toml",
                      distant_land="",
                      game_dir=local("outlander_game_dir", OUTLANDER + "/Stock Game Folder"),
                      frames="1,15,29", guard=("generation_report.toml", "generation_state.bin"),
                      env={"MGE_XE_GRASS_HASH": "1"}, instance="Outlander-test", instance_dir=local("outlander_dir", OUTLANDER),
                      profile="Outlander", packs=os.path.join(HERE, "instance-packs.txt"),
                      textures=os.path.join(HERE, "instance-textures.txt"))
STAGES = {stage.name: stage for stage in (GRASS,)}


# --- the pure parts ------------------------------------------------------------------------

def stage_folder(baseline, stage):
    """The folder of the inputs of a stage in a baseline folder."""
    return os.path.join(baseline, "instance", stage.name)


def inputs_missing(stage, folder):
    """The inputs of a stage that are not there, as paths."""
    wanted = [os.path.join(folder, stage.capture), os.path.join(folder, stage.config), stage.land(), stage.game_dir]
    wanted += [os.path.join(stage.land(), name) for name in stage.guard]
    return [path for path in wanted if not os.path.exists(path)]


def file_state(paths):
    """The time and size of each file, or None for a file that is not there."""
    state = {}
    for path in paths:
        try:
            info = os.stat(path)
            state[path] = (info.st_mtime_ns, info.st_size)
        except OSError:
            state[path] = None
    return state


def guard_problem(before, after):
    """Why the data changed between two reads of `file_state`, as a text, or None."""
    changed = [os.path.basename(path) for path in before if before[path] != after.get(path)]
    if changed:
        return "%s changed between the first replay and the last: a game start regenerates the distant land" % ", ".join(changed)
    return None


def game_blocker(lines, instance):
    """Why the game slot stops a stage, as a text, or None. `lines` are the lines of the slot's status for the game: the
    first one says "game: free" or "game: held (timing) by <the holder>" ("held (not timing)", D297), and a reservation
    follows on a line of its own. Any other
    first line (a fault, a lease that ended) stops the stage, as the tool cannot tell who runs. A run or a reservation on
    another instance does not touch this one's data; a holder whose label names no instance is seen by `process_blocker`."""
    if not instance:
        return None
    first = lines[0] if lines else ""
    if re.match(r"game: held (\((not )?timing\) )?by ", first):
        if instance.lower() in first.lower():
            return "the game slot is held by a run on %s: %s" % (instance, first)
    elif not first.startswith("game: free"):
        return "the game slot is neither free nor held: %s" % (first or "no status line")
    for line in lines[1:]:
        if line.strip().startswith("reserved by") and instance.lower() in line.lower():
            return "the game slot is reserved for a run on %s: %s" % (instance, line.strip())
    return None


def is_inside(path, folder):
    """The path is the folder or in it, as Windows reads names."""
    path, folder = os.path.normcase(os.path.abspath(path)), os.path.normcase(os.path.abspath(folder))
    return path == folder or path.startswith(folder + os.sep)


def process_blocker(paths, folders):
    """Why a running Morrowind.exe stops a stage, as a text, or None. `paths` are the exe paths of the running
    Morrowind.exe processes; a game from the instance's folder rewrites its distant land, whatever its slot label says."""
    for path in paths:
        if any(folder and is_inside(path, folder) for folder in folders):
            return "a Morrowind.exe of the instance runs: %s" % path
    return None


def process_listing():
    """The exe paths of the running Morrowind.exe processes. It raises when the list cannot be read."""
    command = ["powershell", "-NoProfile", "-NonInteractive", "-Command",
               "Get-CimInstance Win32_Process -Filter \"Name='Morrowind.exe'\" | ForEach-Object { $_.ExecutablePath }"]
    done = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=60)
    if done.returncode != 0:
        raise RuntimeError("the process list failed: %s" % done.stderr.strip()[:200])
    return [line.strip() for line in done.stdout.splitlines() if line.strip()]


def hash_lines(output):
    """The hash lines of a replay's output, in order, each from its prefix to the end of the line."""
    lines = []
    for line in output.splitlines():
        at = line.find(HASH_PREFIX)
        if at >= 0:
            lines.append(line[at:].strip())
    return lines


def hash_records(lines):
    """The records that the hash lines count, all calls together."""
    total = 0
    for line in lines:
        _, _, rest = line.partition(": ")
        count, _, _ = rest.partition(" records")
        total += int(count) if count.isdigit() else 0
    return total


# The ordered hash of a list with no record: the start value of the hash.
EMPTY_ORDERED = "cbf29ce484222325"


def empty_hash_lines(lines):
    """The hash lines that count records and show the ordered hash of an empty list: a hash that hashes nothing."""
    found = []
    for line in lines:
        _, _, rest = line.partition(": ")
        if hash_records([line]) > 0 and ("ordered " + EMPTY_ORDERED) in rest:
            found.append(line)
    return found


def hash_summary(lines):
    """What the hash lines hold, as a text: the calls, the records, and the different ordered hashes."""
    ordered = {line.partition("ordered ")[2].partition(",")[0] for line in lines if "ordered " in line}
    return "%d calls, %d records, %d different ordered hashes" % (len(lines), hash_records(lines), len(ordered))


def line_differences(a, b, what="hash line", limit=3):
    """The differences between two lists of lines, as texts: the length, and the first lines that differ."""
    found = []
    if len(a) != len(b):
        found.append("%d %ss against %d" % (len(a), what, len(b)))
    for index, (one, other) in enumerate(zip(a, b)):
        if one != other:
            found.append("%s %d: %s | %s" % (what, index, one, other))
            if len(found) > limit:
                break
    return found


NO_PICTURE = "no picture in "  # the start of the text of a picture that is in one folder only


def picture_differences(folder_a, folder_b, compare):
    """The pictures of the two folders that differ or are in one folder only, as texts. `compare(a_path, b_path)`
    returns None for equal pictures, else a text of the numbers."""
    found = []
    names_a, names_b = [sorted(name for name in os.listdir(folder) if name.endswith(".png")) if os.path.isdir(folder) else [] for folder in (folder_a, folder_b)]
    if not names_a:
        return [NO_PICTURE + folder_a]
    for name in sorted(set(names_a) | set(names_b)):
        if name not in names_a:
            found.append("%s: %s%s" % (name, NO_PICTURE, folder_a))
            continue
        other = os.path.join(folder_b, name)
        if not os.path.isfile(other):
            found.append("%s: %s%s" % (name, NO_PICTURE, folder_b))
            continue
        text = compare(os.path.join(folder_a, name), other)
        if text:
            found.append("%s: %s" % (name, text))
    return found


def ab_differences(base, now, compare, step):
    """The pictures of the base against those of the build under test: (the differences as `picture_differences` gives
    them, the pictures within one brightness step or the noise limit, the number of equal pictures). `step(base_path,
    now_path)` returns the text of such a picture, else None (`picture_step`: W704 and D1337). Such a picture is no
    difference, and it is not equal. The null test (base against base) uses it too, with the same rule (W800)."""
    steps, equal = [], []

    def compare_or_step(a, b):
        text = compare(a, b)
        within = step(a, b) if text else None
        if within:
            steps.append("%s: %s" % (os.path.basename(a), within))
        elif not text:
            equal.append(a)
        return None if within else text

    return picture_differences(base, now, compare_or_step), steps, len(equal)


def judge(null_pictures, null_hash, pictures, hashes, base_hash, now_hash, steps=(), equal=0, null_steps=()):
    """The verdict of a stage: (code, lines). The first four arguments are the lists of differences of the null test
    (base against base) and of the A/B (base against the build under test); `base_hash` and `now_hash` are the hash lines
    of the base and of the build under test. `steps` are the pictures of the A/B within one brightness step or the noise
    limit of D1337, and `equal` is the number of its equal pictures (`ab_differences`). `null_steps` are such pictures of
    the null test: no noise, with a line of their own."""
    if null_pictures or null_hash:
        return FAIL, ["FAIL noise: the base differs from itself, so the stage cannot judge the build under test"] + ["       " + line for line in null_pictures + null_hash]
    null_lines = ["       the base against itself: " + line for line in null_steps]
    if null_steps:
        null_lines.append("the base against itself: %d pictures %s" % (len(null_steps), WITHIN))
    code, lines = judge_ab(pictures, hashes, base_hash, now_hash, steps, equal)
    if null_steps and lines[0].startswith(("PASS", "NOT RUN")):
        lines[0] = lines[0].replace("the base equal to itself", "the base against itself %s" % WITHIN)
        lines[0] = lines[0].replace("the base equals itself", "the base against itself is %s" % WITHIN)
    return code, lines[:1] + null_lines + lines[1:]


def judge_ab(pictures, hashes, base_hash, now_hash, steps, equal):
    """The verdict of a stage whose null test passed: the A/B of `judge`."""
    for who, found in (("base", empty_hash_lines(base_hash)), ("build under test", empty_hash_lines(now_hash))):
        if found:
            return FAIL, ["FAIL a hash line of the %s counts records and hashes none: %s" % (who, found[0])]
    missing = [line for line in pictures if line.startswith(NO_PICTURE) or (": " + NO_PICTURE) in line]
    if missing:
        # A picture in one arm only: a replay that did not play all of its frames, not a difference that evidence passes.
        return FAIL, ["FAIL a picture is in one arm only, so a replay did not play"] + ["       " + line for line in missing]
    if base_hash and hash_records(base_hash) == 0:
        return NOT_RUN, ["NOT RUN: the base prints hash lines and none holds a grass record: the capture does not reach the grass code"]
    lines = ["       " + line for line in steps]
    if steps:
        lines.append("%d pictures equal to the base, %d more %s" % (equal, len(steps), WITHIN))
    failures = list(pictures)
    if not base_hash:
        lines.append("hash NOT RUN (base has no hash line)")
    elif not now_hash:
        # No hash line of the build under test proves nothing of its grass: a FAIL that no evidence passes.
        failures.append("the build under test prints no hash line, and the base prints %d" % len(base_hash))
        return FAIL, ["FAIL the build under test differs from the base"] + ["       " + line for line in failures] + lines
    else:
        failures += hashes
        if not hashes:
            lines.append("hash lines equal: %d calls, %d records" % (len(base_hash), hash_records(base_hash)))
    if failures:
        # A difference of the pictures or of the hash lines, with the base equal to itself: DIFFERS, which merge_step.py
        # passes only as a planned change with an evidence file (W574).
        return DIFFERS, ["FAIL the build under test differs from the base"] + ["       " + line for line in failures] + lines
    if not base_hash:
        # The pictures do not show the order of the draws: without the base's hash the stage judged only a part.
        pictures_say = "each picture is equal to the base or " + WITHIN if steps else "the pictures equal the base"
        return NOT_RUN, ["NOT RUN: the order of the grass draws is not judged; %s, and the base equals itself" % pictures_say] + lines
    pictures_say = "each picture equal to the base or " + WITHIN if steps else "pictures equal to the base"
    return PASS, ["PASS %s, and the base equal to itself" % pictures_say] + lines


def named(line, name):
    """A verdict line with the stage's name after its verdict word."""
    for word in ("PASS", "FAIL", "NOT RUN"):
        if line.startswith(word):
            return "%s %s%s" % (word, name, line[len(word):])
    return line


# --- the replays ---------------------------------------------------------------------------

def clear_files(folder):
    """Removes the files of `folder`, one by one."""
    if os.path.isdir(folder):
        for entry in os.scandir(folder):
            if entry.is_file(follow_symlinks=False):
                os.remove(entry.path)


def picture_compare(a, b):
    """None for two equal pictures, else the numbers as a text."""
    import picture_diff

    numbers = picture_diff.compare(picture_diff.load(a), picture_diff.load(b))
    if "problem" in numbers:
        return numbers["problem"]
    if numbers["different"] == 0:
        return None
    return "%.2f %% different, mean %.3f, largest %d" % (numbers["different"] * 100, numbers["mean"], numbers.get("largest", 0))


NOISE_PIXELS = 10
NOISE_LEVELS = 2
# The summary lines count the pictures of `picture_step`: one brightness step and the noise limit (verdict 1225 F3).
WITHIN = "within one brightness step or the noise limit of D1337"


def picture_step(a, b):
    """The text of two pictures within one brightness step (the shared rule of W704), or within the noise limit of the
    owner's D1337 (at most NOISE_PIXELS changed pixels, largest difference at most NOISE_LEVELS; W851), else None. Such
    a picture passes with a line of its own, and it is never called equal."""
    import picture_diff

    within = picture_diff.one_step(a, b)
    if within:
        return within
    numbers = picture_diff.compare(picture_diff.load(a), picture_diff.load(b))
    if "problem" in numbers:
        return None
    changed = round(numbers["different"] * numbers["pixels"])
    if 0 < changed <= NOISE_PIXELS and numbers["largest"] <= NOISE_LEVELS:
        return "within the noise limit of D1337: %d changed pixels, largest difference %d" % (changed, numbers["largest"])
    return None


def replay(stage, folder, build, out, tag):
    """One replay of the capture with `build`: (exit code, output, folder of the pictures). Its mgeXE.toml is a copy that
    the helper may rewrite."""
    pictures = os.path.join(out, tag)
    config = os.path.join(out, tag + "-config")
    os.makedirs(pictures, exist_ok=True)
    os.makedirs(config, exist_ok=True)
    clear_files(pictures)
    shutil.copyfile(os.path.join(folder, stage.config), os.path.join(config, stage.config))
    command = [sys.executable, os.path.join(HERE, "replay.py"), os.path.join(folder, stage.capture), os.path.join(pictures, "p"),
               "--frames-at", stage.frames, "--mge-build", build, "--config-root", config, "--distant-land", stage.land(),
               "--game-dir", stage.game_dir]
    done = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL, env=dict(os.environ, **stage.env))
    return done.returncode, done.stdout + done.stderr, pictures


HARNESS_PATH = ("docs", "scripts", "test-harness-2026-10-03")


def harness_folder():
    """The folder of slot.py, in the docs checkout of the tools (common.docs_place)."""
    folder = docs_place(*HARNESS_PATH)
    if not os.path.isfile(os.path.join(folder, "slot.py")):
        raise RuntimeError(missing_docs_text(docs_root(), HARNESS_PATH + ("slot.py",)))
    return folder


def slot_lines():
    """The lines of the slot status of the game."""
    sys.path.insert(0, harness_folder())
    import slot

    return slot.slot_status("game", time.time())


def base_refused(stage, folder, args, out, base_code, base_output):
    """The verdict of a stage whose base refused the capture with a format code of the helper: the replay of the build
    under test of the same capture decides. It plays: the two builds read two formats, a FORMAT CHANGE (exit code
    FORMAT_CHANGE_EXIT), which merge_step.py judges with an evidence file. Any other end is a FAIL of that replay."""
    for line in base_output.splitlines()[-6:]:
        out("       " + line)
    began = time.time()
    code, output, _ = replay(stage, folder, args.now_build, args.out, "now")
    out("replay now: exit code %d, %d s" % (code, time.time() - began))
    kind = format_change(base_code, code)
    if kind:
        out("NOT RUN %s: FORMAT CHANGE (the base refuses the capture with code %d, the %s format; the tip plays it)" % (stage.name, base_code, kind))
        return FORMAT_CHANGE_EXIT
    for line in output.splitlines()[-6:]:
        out("       " + line)
    third = " (the capture is of a third format: neither build reads it)" if code in REFUSED_FORMAT_EXITS else ""
    out("FAIL %s: the base refuses the capture with code %d, and the replay of the build under test exited with code %d%s" % (stage.name, base_code, code, third))
    return FAIL


def run_stage(args, out=print, lines_of_game=slot_lines, compare=picture_compare, processes=process_listing):
    stage = STAGES[args.stage]
    folder = stage_folder(args.baseline, stage)
    if inputs_missing(stage, folder):
        # The accepted baseline folder serves when a named one holds no inputs.
        from make_play_set import BASELINE

        out("the named baseline %s holds no inputs of %s: the accepted folder serves" % (args.baseline, stage.name))
        folder = stage_folder(BASELINE, stage)
    out("inputs of %s from %s" % (stage.name, folder))
    missing = inputs_missing(stage, folder)
    for build, what in ((args.base_build, "base set"), (args.now_build, "set under test")):
        if build_missing(build):
            missing.append("%s %s" % (what, build))
    if missing:
        out("NOT RUN %s: missing: %s" % (stage.name, ", ".join(missing)))
        return NOT_RUN
    try:
        blocker = game_blocker(lines_of_game(), stage.instance) or process_blocker(processes(), (stage.game_dir, stage.instance_dir))
    except Exception as error:  # noqa: BLE001 - any fault of the slot tool or the process list means the same: the stage cannot tell
        out("NOT RUN %s: the game slot or the game processes cannot be read: %s" % (stage.name, error))
        return NOT_RUN
    if blocker:
        out("NOT RUN %s: %s" % (stage.name, blocker))
        return NOT_RUN

    made, problem = pack_folder(stage, args, out)
    if problem:
        code, line = problem
        out("%s %s: %s" % ("NOT RUN" if code == NOT_RUN else "FAIL", stage.name, line))
        return code
    if made:
        # The replays read the folder in place of the game folder; the checks above read the instance's own folder.
        stage = replace(stage, game_dir=made)
    try:
        return replays_and_judge(stage, folder, args, out, compare)
    finally:
        if made:
            try:
                gate_game.remove(made)
            except (OSError, gate_game.GateGameError) as error:
                out("FAULT: the game folder %s with the packs is not removed: %s" % (made, error))


def pack_folder(stage, args, out):
    """The game folder of the replays of a stage that pins pack files (`stage.packs`, the form of gate-packs.txt): the
    folder of tools/gate_game.py, made from the stage's game folder, with the pinned post files read from the render-link
    commit of the set under test in the --render-link tree. Returns (folder, None), (None, None) for a stage with no
    pins, or (None, (exit code, line)): NOT RUN without --render-link, a FAIL when a pin or the folder is at fault."""
    if not stage.packs:
        return None, None
    tree = getattr(args, "render_link", None)
    if not tree:
        return None, (NOT_RUN, "the stage pins the pack files of %s and needs --render-link" % os.path.basename(stage.packs))
    folder = os.path.join(args.out, gate_game.NAME_START + "instance-" + stage.name)
    try:
        entries = gate_game.read_list(stage.packs)
        placed = gate_game.read_placed(stage.textures) if stage.textures else []
        files = gate_game.pinned_files(entries, tree, gate_game.render_link_commit(args.now_build))
        gate_game.make(folder, stage.game_dir, files, gate_game.pinned_textures(entries), gate_game.placed_textures(placed))
        problems = gate_game.check(folder, stage.game_dir, entries, [args.now_build, args.base_build], placed)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, gate_game.GateGameError) as error:
        return None, (FAIL, "the game folder with the packs of %s: %s" % (os.path.basename(stage.packs), error))
    if problems:
        gate_game.remove(folder)
        return None, (FAIL, "the game folder with the packs of %s: %s" % (os.path.basename(stage.packs), "; ".join(problems)))
    out("game folder: %s, links to %s, with the pinned files of %s: %s" % (
        folder, stage.game_dir, os.path.basename(stage.packs), ", ".join(name for name, _, _ in gate_game.posts_of(entries))))
    if placed:
        out("game folder: %d placed textures of %s" % (len(placed), os.path.basename(stage.textures)))
    return folder, None


WHITE_LINE = "textures are white"


def white_lines(output):
    """The helper's lines of the textures that it draws white (statics.rs: "distant statics: N textures are white")."""
    return [line.strip() for line in output.splitlines() if WHITE_LINE in line]


def replays_and_judge(stage, folder, args, out, compare):
    """The three replays of a stage and the verdict, after the checks of run_stage."""
    guarded = [os.path.join(stage.land(), name) for name in stage.guard]
    before = file_state(guarded)
    runs = {}
    for tag, build in (("base", args.base_build), ("now", args.now_build), ("base-again", args.base_build)):
        began = time.time()
        code, output, pictures = replay(stage, folder, build, args.out, tag)
        out("replay %s: exit code %d, %d s, %d hash lines" % (tag, code, time.time() - began, len(hash_lines(output))))
        for line in white_lines(output) or ["the helper printed no line of white textures"]:
            out("       %s: %s" % (tag, line))
        if tag == "base" and code in REFUSED_FORMAT_EXITS:
            return base_refused(stage, folder, args, out, code, output)
        other_format = capture_format_in(output)
        if code != 0 and other_format:
            # The capture is from a build of another format: this stage cannot judge the two builds with it.
            for line in output.splitlines()[-6:]:
                out("       " + line)
            out("NOT RUN %s: the replay of the %s: %s" % (stage.name, tag, other_format))
            return NOT_RUN
        if code != 0:
            out("FAIL %s: the replay of the %s exited with code %d" % (stage.name, tag, code))
            for line in output.splitlines()[-6:]:
                out("       " + line)
            return FAIL
        runs[tag] = (pictures, hash_lines(output))
        out("       %s: %s" % (tag, hash_summary(runs[tag][1])))
    problem = guard_problem(before, file_state(guarded))
    if problem:
        out("NOT RUN %s: %s" % (stage.name, problem))
        return NOT_RUN

    pictures, steps, equal = ab_differences(runs["base"][0], runs["now"][0], compare, picture_step)
    null_pictures, null_steps, _ = ab_differences(runs["base"][0], runs["base-again"][0], compare, picture_step)
    code, lines = judge(null_pictures,
                        line_differences(runs["base"][1], runs["base-again"][1]),
                        pictures,
                        line_differences(runs["base"][1], runs["now"][1]),
                        runs["base"][1], runs["now"][1], steps, equal, null_steps)
    out(named(lines[0], stage.name))
    for line in lines[1:]:
        out(line)
    return code


# --- the tests -----------------------------------------------------------------------------

def self_test_one_step(run, root, hashed, other_hash):
    """W704: the whole stage g on planted replays with real pictures (no build, no replay). `run(out)` runs the stage.
    One brightness step passes between the base and the build under test, and between the base and itself (W800). The
    hash lines stay exact. The caller puts `replay` back."""
    global replay
    import picture_diff

    cases = picture_diff.step_cases((10, 20, 30))
    equal, one = cases[0][2], cases[1][2]

    def stage(now=equal, again=equal, hashes=(hashed, hashed)):
        """(code, lines): frame 1 is equal in each replay, and the last frame is `now` in the build under test and `again`
        in the base's second replay (None: no picture; bytes: no picture file). `hashes` are the base's and the build's."""
        global replay
        arms = {"base": (equal, hashes[0]), "now": (now, hashes[1]), "base-again": (again, hashes[0])}

        def planted(_stage, _folder, _build, _out, tag):
            picture, line = arms[tag]
            pictures = os.path.join(root, "step-" + tag)
            os.makedirs(pictures, exist_ok=True)
            clear_files(pictures)
            equal.save(os.path.join(pictures, "p-00001.png"))
            last = os.path.join(pictures, "p-00029.png")
            if isinstance(picture, bytes):
                with open(last, "wb") as file:
                    file.write(picture)
            elif picture:
                picture.save(last)
            return 0, line + "\n", pictures

        replay = planted
        said = []
        return run(said.append), said

    for steps, pixels, picture in cases:
        line = "       p-00029.png: within one brightness step: %d changed pixels, largest difference 1" % pixels
        if abs(steps) == 2 and pixels <= NOISE_PIXELS:
            # D1337 (W851): up to NOISE_PIXELS pixels at up to NOISE_LEVELS levels pass in both comparisons.
            line = "       p-00029.png: within the noise limit of D1337: %d changed pixels, largest difference 2" % pixels
            code, said = stage(picture)
            assert code == PASS and line in said and "1 pictures equal to the base, 1 more " + WITHIN in said, said
            code, said = stage(again=picture)
            assert code == PASS and "       the base against itself: " + line[len("       "):] in said, said
            continue
        code, said = stage(picture)
        if steps == 0:
            assert code == PASS and "PASS g pictures equal to the base, and the base equal to itself" in said and "brightness step" not in " ".join(said), said
        elif abs(steps) == 1:
            assert code == PASS and "PASS g each picture equal to the base or %s, and the base equal to itself" % WITHIN in said, said
            assert line in said and "1 pictures equal to the base, 1 more " + WITHIN in said, said
            # A difference of the hash lines is a difference beside it. With no hash line of the base, the stage is NOT RUN.
            code, said = stage(picture, hashes=(hashed, other_hash))
            assert code == DIFFERS and line in said and any(text.startswith("       hash line 0: ") for text in said), said
            code, said = stage(picture, hashes=("", ""))
            assert code == NOT_RUN and line in said and any("is not judged; each picture is equal to the base or " + WITHIN in text for text in said), said
        else:
            assert code == DIFFERS and "FAIL g the build under test differs from the base" in said and "brightness step" not in " ".join(said), said
        if steps:
            # The base against itself, with the build under test equal to the first replay (W800): one step passes with
            # a line of its own, and more is noise.
            code, said = stage(again=picture)
            if abs(steps) == 1:
                assert code == PASS and "PASS g pictures equal to the base, and the base against itself %s" % WITHIN in said, said
                assert "       the base against itself: " + line[len("       "):] in said, said
                assert "the base against itself: 1 pictures " + WITHIN in said, said
                # The null within one step and the build under test within one step: each has its line.
                code, said = stage(picture, again=picture)
                assert code == PASS and "PASS g each picture equal to the base or %s, and the base against itself %s" % (WITHIN, WITHIN) in said, said
                assert line in said and "1 pictures equal to the base, 1 more " + WITHIN in said, said
                # With no hash line of the base, the stage is NOT RUN, and its line says the same of the null.
                code, said = stage(again=picture, hashes=("", ""))
                assert code == NOT_RUN and any("and the base against itself is " + WITHIN in text for text in said), said
            else:
                assert code == FAIL and any(text.startswith("FAIL g noise") for text in said) and "brightness step" not in " ".join(said), said
    # Verdict 1225 F2: the edges of the noise limit, in the A/B and in the null. The numbers are those of the owner's
    # D1337, not the constants: 10 pixels at 2 levels pass; one pixel more, or one level more, fails.
    for pixels, levels in ((10, 2), (11, 2), (1, 3)):
        edge = equal.copy()
        for index in range(pixels):
            edge.putpixel((index % 8, index // 8), (10 + levels, 20, 30))
        code, said = stage(edge)
        null_code, null_said = stage(again=edge)
        if (pixels, levels) == (10, 2):
            line = "p-00029.png: within the noise limit of D1337: %d changed pixels, largest difference %d" % (pixels, levels)
            assert code == PASS and "       " + line in said, said
            assert null_code == PASS and "       the base against itself: " + line in null_said, null_said
        else:
            assert code == DIFFERS and "FAIL g the build under test differs from the base" in said, (pixels, levels, said)
            assert null_code == FAIL and any(text.startswith("FAIL g noise") for text in null_said), (pixels, levels, null_said)
    # Another size and a missing picture still fail, and a picture that cannot be read raises.
    code, said = stage(picture_diff.Image.new("RGB", (9, 8), (10, 20, 30)))
    assert code == DIFFERS and any(text.startswith("       p-00029.png: sizes ") for text in said), said
    code, said = stage(None)
    assert code == FAIL and "FAIL g a picture is in one arm only, so a replay did not play" in said, said
    try:
        stage(b"no picture")
        raise AssertionError("a picture that cannot be read was judged")
    except OSError:
        pass
    assert picture_compare(os.path.join(root, "step-base", "p-00001.png"), os.path.join(root, "step-base", "p-00029.png")) is None
    one.save(os.path.join(root, "step-base", "p-00029.png"))
    assert "largest 1" in picture_compare(os.path.join(root, "step-base", "p-00001.png"), os.path.join(root, "step-base", "p-00029.png")), "the exact compare"


def self_test():
    with tempfile.TemporaryDirectory() as root:
        # The folder of the inputs, and what is missing.
        stage = InstanceStage("t", "c.nircap", "m.toml", os.path.join(root, "dl"), os.path.join(root, "game"), "1", ("a.toml", "b.bin"))
        folder = stage_folder(os.path.join(root, "base"), stage)
        assert folder == os.path.join(root, "base", "instance", "t")
        assert len(inputs_missing(stage, folder)) == 6
        os.makedirs(folder)
        os.makedirs(stage.land())
        os.makedirs(stage.game_dir)
        for path in (os.path.join(folder, "c.nircap"), os.path.join(folder, "m.toml"), os.path.join(stage.land(), "a.toml"), os.path.join(stage.land(), "b.bin")):
            open(path, "w").write("x")
        assert inputs_missing(stage, folder) == []
        os.remove(os.path.join(folder, "m.toml"))
        assert inputs_missing(stage, folder) == [os.path.join(folder, "m.toml")]

        # The race guard: a change of time or size of a generated file, and a file that appears or goes.
        guarded = [os.path.join(stage.land(), name) for name in stage.guard]
        before = file_state(guarded)
        assert guard_problem(before, file_state(guarded)) is None
        open(guarded[0], "w").write("longer")
        assert "a.toml changed" in guard_problem(before, file_state(guarded))
        before = file_state(guarded)
        os.utime(guarded[1], ns=(1, 1))
        assert "b.bin changed" in guard_problem(before, file_state(guarded))
        before = file_state(guarded)
        os.remove(guarded[1])
        assert "b.bin changed" in guard_problem(before, file_state(guarded))

        # The game slot: a run on the instance stops the stage, a run elsewhere and a free slot do not.
        assert game_blocker(["game: free"], "Outlander-test") is None
        assert game_blocker(["game: held (timing) by Ryker: grass capture on Outlander-test, since t"], "Outlander-test").startswith("the game slot is held by a run on Outlander-test")
        assert game_blocker(["game: held (not timing) by Rob: tour on Morrowind75testing, since t"], "Outlander-test") is None
        assert game_blocker(["game: held by Rob: tour on Morrowind75testing, since t"], "Outlander-test") is None
        # Any other first line stops the stage; a reservation is read; a Morrowind.exe from the instance's folder stops it.
        assert "neither free nor held" in game_blocker(["game: CORRUPT: x. The checks pass"], "Outlander-test")
        assert "neither free nor held" in game_blocker(["game: LEASE ENDED 3 min ago, holder x."], "Outlander-test")
        assert "no status line" in game_blocker([], "Outlander-test")
        assert game_blocker(["game: free", "  reserved by Ryker: grass on Outlander-test until t"], "Outlander-test").startswith("the game slot is reserved for a run on Outlander-test")
        assert game_blocker(["game: free", "  reserved by Rob: tour on Morrowind75testing until t"], "Outlander-test") is None
        assert game_blocker(["game: CORRUPT"], "") is None
        inside = os.path.join(root, "inst", "Stock Game Folder", "Morrowind.exe")
        assert process_blocker(["D:/other/Morrowind.exe", inside], (os.path.join(root, "inst", "Stock Game Folder"), "")) == "a Morrowind.exe of the instance runs: %s" % inside
        assert process_blocker(["D:/other/Morrowind.exe"], (os.path.join(root, "inst"), "")) is None and process_blocker([], (root,)) is None
        assert not is_inside(os.path.join(root, "inst2", "x"), os.path.join(root, "inst")) and is_inside(os.path.join(root, "INST", "x"), os.path.join(root, "inst"))

        # The hash lines, and the records they count.
        one = "grass hash frame 1 main: 3 records, cut false, ordered 00000000000000aa, unordered 00000000000000bb"
        two = "grass hash frame 2 view: 0 records, cut false, ordered 00000000000000cc, unordered 0000000000000000"
        output = "other line\n[host] " + one + "\nmore\n" + two + "\n"
        assert hash_lines(output) == [one, two] and hash_lines("nothing") == []
        white = "distant statics: 97 textures are white: grass\\az\\a.dds: no file"
        assert white_lines("x\n  " + white + "\ny\n") == [white] and white_lines(output) == []
        assert hash_summary([one, two]) == "2 calls, 3 records, 2 different ordered hashes" and hash_summary([]) == "0 calls, 0 records, 0 different ordered hashes"
        assert hash_records([one, two]) == 3 and hash_records([two]) == 0 and hash_records([]) == 0
        assert line_differences([one], [one]) == [] and "2 hash lines against 1" in line_differences([one, two], [one])[0]
        assert "hash line 0" in line_differences([one], [two])[0]

        # The pictures: equal, different, missing; and no picture at all.
        a, b = os.path.join(root, "a"), os.path.join(root, "b")
        os.makedirs(a)
        os.makedirs(b)
        for name, text in (("p-1.png", "x"), ("p-2.png", "y")):
            open(os.path.join(a, name), "w").write(text)
            open(os.path.join(b, name), "w").write(text)
        same = lambda x, y: None if open(x).read() == open(y).read() else "differs"  # noqa: E731
        assert picture_differences(a, b, same) == []
        open(os.path.join(b, "p-2.png"), "w").write("z")
        assert picture_differences(a, b, same) == ["p-2.png: differs"]
        os.remove(os.path.join(b, "p-1.png"))
        assert picture_differences(a, b, same)[0].startswith("p-1.png: no picture")
        assert picture_differences(os.path.join(root, "none"), b, same) == ["no picture in %s" % os.path.join(root, "none")]
        # A picture that only the second folder holds is a difference too: the base with one frame and the build with two.
        open(os.path.join(b, "p-1.png"), "w").write("x")
        open(os.path.join(b, "p-29.png"), "w").write("x")
        assert picture_differences(a, b, same) == ["p-2.png: differs", "p-29.png: no picture in %s" % a]

        # The verdict. The null test comes first; a base with no hash line gives "hash NOT RUN" and the stage NOT RUN
        # (the plant), never a PASS: equal pictures say nothing of the order of the draws.
        code, lines = judge([], [], [], [], [], [])
        assert code == NOT_RUN and lines[0].startswith("NOT RUN: the order of the grass draws is not judged; the pictures equal") and lines[-1] == "hash NOT RUN (base has no hash line)"
        assert named(lines[0], "grass").startswith("NOT RUN grass: the order")
        code, lines = judge([], [], [], [], [one], [one])
        assert code == PASS and "hash lines equal: 1 calls, 3 records" in lines[-1] and "NOT RUN" not in " ".join(lines)
        code, lines = judge(["p-1.png: differs"], [], [], [], [one], [one])
        assert code == FAIL and "noise" in lines[0]
        code, lines = judge([], ["hash line 0: x"], [], [], [one], [one])
        assert code == FAIL and "noise" in lines[0]
        # A null within one brightness step: no noise, a line of its own, and still noise beside another hash line.
        code, lines = judge([], [], [], [], [one], [one], null_steps=["p-1.png: within one brightness step: 1 changed pixels, largest difference 1"])
        assert code == PASS and lines[0] == "PASS pictures equal to the base, and the base against itself " + WITHIN, lines
        assert lines[1] == "       the base against itself: p-1.png: within one brightness step: 1 changed pixels, largest difference 1", lines
        assert lines[2] == "the base against itself: 1 pictures " + WITHIN, lines
        code, lines = judge([], ["hash line 0: x"], [], [], [one], [one], null_steps=["p-1.png: within"])
        assert code == FAIL and "noise" in lines[0]
        code, lines = judge([], [], ["p-1.png: differs"], [], [one], [one], null_steps=["p-2.png: within"])
        assert code == DIFFERS and lines[0] == "FAIL the build under test differs from the base" and "the base against itself: p-2.png: within" in lines[1], lines
        # A difference of the build under test, with the base equal to itself: DIFFERS (W574), never a plain FAIL. The
        # nulls stay FAIL (1): noise above, no hash line of the build under test and the empty hash lines below.
        code, lines = judge([], [], ["p-1.png: differs"], [], [], [])
        assert code == DIFFERS and lines[-1] == "hash NOT RUN (base has no hash line)"
        code, lines = judge([], [], [], ["hash line 0: a | b"], [one], [two])
        assert code == DIFFERS and any("hash line 0" in line for line in lines)
        code, lines = judge([], [], ["p-1.png: differs"], ["hash line 0: a | b"], [one], [two])
        assert code == DIFFERS and lines[0] == "FAIL the build under test differs from the base"
        code, lines = judge([], [], [], [], [one], [])
        assert code == FAIL and "prints no hash line" in " ".join(lines)
        code, lines = judge([], [], ["p-1.png: differs"], [], [one], [])
        assert code == FAIL and "prints no hash line" in " ".join(lines)
        # A picture in one arm only (a replay of the build under test that exits 0 with fewer pictures, or none) is a
        # FAIL, with and without a hash difference (verdict 615). The null: "p-1.png: differs" above is DIFFERS.
        now = os.path.join(root, "now")
        for pictures_found in (["p-2.png: " + NO_PICTURE + now], [NO_PICTURE + now], ["p-1.png: differs", "p-2.png: " + NO_PICTURE + now]):
            for hashes_found, now_hash in (([], [one]), (["hash line 0: a | b"], [two])):
                code, lines = judge([], [], pictures_found, hashes_found, [one], now_hash)
                assert code == FAIL and lines[0] == "FAIL a picture is in one arm only, so a replay did not play", (pictures_found, lines)
        assert picture_differences(a, os.path.join(root, "none"), same)[0] == "p-1.png: " + NO_PICTURE + os.path.join(root, "none")
        empty = "grass hash frame 3 main: 4 records, cut false, ordered cbf29ce484222325, unordered 0000000000000000"
        assert empty_hash_lines([one, two, empty]) == [empty]
        code, lines = judge([], [], [], [], [one], [empty])
        assert code == FAIL and "build under test counts records and hashes none" in lines[0]
        code, lines = judge([], [], [], [], [empty], [empty])
        assert code == FAIL and "base counts records" in lines[0]
        code, lines = judge([], [], [], [], [two], [two])
        assert code == NOT_RUN and "none holds a grass record" in lines[0]

        # The verdict word comes first, then the stage.
        assert named("PASS pictures equal", "grass") == "PASS grass pictures equal" and named("NOT RUN: x", "grass") == "NOT RUN grass: x"
        assert named("FAIL noise: x", "grass") == "FAIL grass noise: x" and named("other", "grass") == "other"

        # The stage with its replays stubbed: the order of the runs is base, build under test, base again.
        stage_args = argparse.Namespace(stage="grass", baseline=root, base_build=os.path.join(root, "bb"), now_build=os.path.join(root, "nb"), out=os.path.join(root, "o"))
        said = []
        assert run_stage(stage_args, said.append, lambda: ["game: free"], same) == NOT_RUN and any("missing" in line for line in said) and any(line.startswith("inputs of grass from") for line in said) and said[0].startswith("the named baseline")

        # A game slot that cannot be read is a NOT RUN, with the reason (a stage with its inputs in place).
        full = InstanceStage("g", "c.nircap", "m.toml", stage.land(), stage.game_dir, "1", ())
        STAGES["g"] = full
        try:
            os.makedirs(os.path.join(root, "base", "instance", "g"), exist_ok=True)
            for name in ("c.nircap", "m.toml"):
                open(os.path.join(root, "base", "instance", "g", name), "w").write("x")
            for build in ("bb", "nb"):
                for part in BUILD_PARTS:
                    os.makedirs(os.path.dirname(os.path.join(root, build, part)), exist_ok=True)
                    open(os.path.join(root, build, part), "w").write("x")

            def unreadable():
                raise RuntimeError("no slot.py")

            said = []
            gargs = argparse.Namespace(stage="g", baseline=os.path.join(root, "base"), base_build=os.path.join(root, "bb"), now_build=os.path.join(root, "nb"), out=os.path.join(root, "o"))
            assert run_stage(gargs, said.append, unreadable, same) == NOT_RUN and any("cannot be read: no slot.py" in line for line in said), said

            # A free slot and a Morrowind.exe in the game folder: the process list stops the stage before any replay.
            said = []
            running = os.path.join(full.game_dir, "Morrowind.exe")
            assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: [running]) == NOT_RUN and any("a Morrowind.exe of the instance runs: %s" % running in line for line in said), said
            assert not any(line.startswith("replay ") for line in said), said

            # The format of the capture, by the exit codes of the replays alone (W527). The plant: the base refuses with
            # 11 and the build under test plays the same capture: a FORMAT CHANGE (exit 6), whatever the text says. The
            # nulls: both refuse (a third format) is a FAIL of the build under test; the base plays and the build under
            # test refuses with replay.py's line is NOT RUN, as before.
            global replay
            real_replay = replay
            stale = "CAPTURE FORMAT: c.nircap was made by d3d8.dll (MGE-XE G7 Fork v0.21.0 99c8b62-dirty), which writes the extension format 1; x"

            def replays(codes, text=""):
                return lambda stage, folder, build, out, tag: (codes[tag], text, root)

            try:
                replay = replays({"base": 11, "now": 0}, "a panic\n")
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == FORMAT_CHANGE_EXIT, said
                assert said[-1] == "NOT RUN g: FORMAT CHANGE (the base refuses the capture with code 11, the extension format; the tip plays it)", said
                replay = replays({"base": 10, "now": 0})
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == FORMAT_CHANGE_EXIT and "the stream format" in said[-1], said
                replay = replays({"base": 11, "now": 11}, "make the capture again with this build\n" + stale + "\n")
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == FAIL, said
                assert said[-1] == "FAIL g: the base refuses the capture with code 11, and the replay of the build under test exited with code 11 (the capture is of a third format: neither build reads it)", said
                replay = replays({"base": 11, "now": 1})
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == FAIL and said[-1].endswith("exited with code 1"), said
                replay = replays({"base": 0, "now": 11}, "make the capture again with this build\n" + stale + "\n")
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == NOT_RUN, said
                assert "NOT RUN g: the replay of the now: " + stale in said and not any(line.startswith("FAIL") for line in said), said
                replay = replays({"base": 12, "now": 0}, "a panic\n")
                said = []
                assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == FAIL, said
                assert "FAIL g: the replay of the base exited with code 12" in said, said

                self_test_one_step(lambda out: run_stage(gargs, out, lambda: ["game: free"], picture_compare, lambda: []), root, one, two)

                # W609 step 5: a stage that pins pack files. Without --render-link it is NOT RUN before any replay. With
                # it, each replay reads the gate folder as its game folder, the pinned file is in it, and the folder is
                # gone at the end, also after a FAIL; the game's file behind a link stays. The null: a pin with another
                # md5 is a FAIL, and no replay runs.
                os.makedirs(os.path.join(full.game_dir, "Data Files"), exist_ok=True)
                with open(os.path.join(full.game_dir, "Data Files", "Morrowind.esm"), "w") as file:
                    file.write("x")
                data = b"//! interface: mge-xe-wgsl 1\n"
                listed = os.path.join(root, "packs.txt")
                with open(listed, "w", encoding="utf-8") as file:
                    file.write("pk\tports/P/shaders/XEshaders/pk.wgsl\t%s\n" % gate_game.md5_of(data))
                STAGES["g"] = replace(full, packs=listed)
                seen = []

                def seeing(stage, folder, build, out, tag):
                    pinned = os.path.join(stage.game_dir, "Data Files", "shaders", "XEshaders", "pk.wgsl")
                    seen.append((tag, stage.game_dir, os.path.isfile(pinned)))
                    return 1, "", root

                replay = seeing
                real_commit, real_pinned = gate_game.render_link_commit, gate_game.pinned_files
                gate_game.render_link_commit = lambda _set: "c0ffee"
                gate_game.pinned_files = lambda entries, tree, commit: real_pinned(entries, tree, commit, show=lambda _t, _c, _p: data)
                try:
                    said = []
                    assert run_stage(gargs, said.append, lambda: ["game: free"], same, lambda: []) == NOT_RUN and not seen, (said, seen)
                    assert said[-1] == "NOT RUN g: the stage pins the pack files of packs.txt and needs --render-link", said
                    packed = argparse.Namespace(render_link=os.path.join(root, "rl"), **vars(gargs))
                    made = os.path.join(gargs.out, gate_game.NAME_START + "instance-g")
                    said = []
                    assert run_stage(packed, said.append, lambda: ["game: free"], same, lambda: []) == FAIL, said
                    assert seen == [("base", made, True)], seen
                    assert not os.path.lexists(made), "the folder stays after the stage"
                    assert os.path.isfile(os.path.join(full.game_dir, "Data Files", "Morrowind.esm")), "the remover went through a link"
                    with open(listed, "w", encoding="utf-8") as file:
                        file.write("pk\tports/P/shaders/XEshaders/pk.wgsl\t%s\n" % ("0" * 32))
                    seen.clear()
                    said = []
                    assert run_stage(packed, said.append, lambda: ["game: free"], same, lambda: []) == FAIL and not seen, (said, seen)
                    assert said[-1].startswith("FAIL g: the game folder with the packs of packs.txt: the pack file") and not os.path.lexists(made), said
                finally:
                    gate_game.render_link_commit, gate_game.pinned_files = real_commit, real_pinned
            finally:
                replay = real_replay
        finally:
            del STAGES["g"]
    # W521 step 4: the stage's distant land is the instance's resting mod, the marked mod that is on. The null: with no
    # marked mod on, the path names that, and inputs_missing lists it.
    import distant_land
    with tempfile.TemporaryDirectory() as instance:
        os.makedirs(os.path.join(instance, "profiles", "P"))
        stage = InstanceStage("g", "c.nircap", "m.toml", "", "G", "1", (), instance_dir=instance, profile="P")
        key = distant_land.Key("own-0badf00d", "own-0badf00d", "base")
        mod, _ = distant_land.ensure_mod(instance, key, "c0ffee")
        for state, expected in (("-", os.path.join(instance, "mods", "(no distant land mod is on)", "distantland")),
                                ("+", os.path.join(mod, "distantland"))):
            with open(os.path.join(instance, "profiles", "P", "modlist.txt"), "w", encoding="utf-8") as file:
                file.write("%s%s\n" % (state, key.mod_name))
            assert stage.land() == expected, (state, stage.land())
        assert stage.land() in inputs_missing(stage, instance)
    print("instance_ab self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", nargs="?", choices=("run",))
    parser.add_argument("--out")
    parser.add_argument("--stage", choices=sorted(STAGES))
    parser.add_argument("--baseline")
    parser.add_argument("--base-build", help="the base set: a sealed set of tools/build_set.py")
    parser.add_argument("--now-build", help="the set under test")
    parser.add_argument("--render-link", help="the render-link tree that has the commit of the set under test: the pinned pack files of a stage")
    parser.add_argument("--self-test", action="store_true", help="the tests of the pure parts: no build, no game")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if args.command == "run":
        if not all((args.stage, args.baseline, args.base_build, args.now_build, args.out)):
            parser.error("run needs --stage, --baseline, --base-build, --now-build and --out")
        return run_stage(args)
    parser.error("it needs a command, or --self-test")


if __name__ == "__main__":
    sys.exit(main())
