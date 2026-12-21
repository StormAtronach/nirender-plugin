"""Checks the stream's record sizes and tag numbers: the plugin's writer (`src/capture.rs`) against
the helper's reader (`host/src/tag.rs`), and the tags of `src/stream_records.rs` against the other
branches.

    python tools/check_stream_tags.py              # the check
    python tools/check_stream_tags.py --list       # also each record's parts and their lengths
    python tools/check_stream_tags.py --self-test  # the tests of the parsing, with the nulls

1. The tags (retired, batch 2 of the renderer simplification audit, A2/E3): the tags and the words
   of the records' heads have one home, the module `tag` of `src/stream_records.rs`, which both
   crates read (`capture::tag` of the plugin is it, and the helper's `tag.rs` takes its names), so
   the two sides cannot differ. The helper's test `every_tag_constant_is_known` holds `KNOWN` to
   the module.
2. The sizes: for each tag that tag.rs `least_length` gives a length other than 0, the fixed part
   of each record that capture.rs writes with that tag (`write`, `write_record`, and the
   `records.push` of the frame end) has that length. The fixed part is the sum of the parts
   whose length the source fixes:
   - `words(&[a, b, c])`: 4 bytes for each item;
   - `words(x)`, `words(&x)` or `&x`, where `x` is an array: a parameter or a local with an array
     type, an array literal, a field of a struct, or the result of a function of capture.rs with
     an array type; the length may be a constant of capture.rs or of stream_records.rs (the heads
     of `tag`);
   - `words(&x.map(..))` of such an array; `bytes_of(x)` of a struct of `src/link.rs` with a size
     assertion; `x.to_le_bytes()` of an integer; `[a, b].concat()` of such parts;
   - a part of a local list of parts (`tables[i]`, `vec![..]`, `[..]`).
   Any other part is variable. A record of RUN_TIME (a tag and the function that writes it) is
   not compared; the check prints why.
   A variable part adds 0 to the fixed part. So the check does not find an extra part that it
   cannot read (for example a call `&crate::link::four()`) in the record of a fixed-length tag:
   that record still passes.
   A tag that capture.rs writes and least_length does not name is not compared: the reader
   takes the whole record with its own check. An arm of least_length may name the head
   constants of `tag` (`SHAPE_HEAD_WORDS * 4`): the check reads them from stream_records.rs.
   This part stays: most fixed parts (a scene, a light, a texture) have no head constant that
   both sides share, so a writer's part and the reader's length can still differ.

3. The numbers (W862): no two tags of the module `tag` have one number. A new tag of this tree (one that
   MAIN_BRANCH does not have with that number) takes a number that no other local branch uses
   under another name. The other branches are those that HEAD does not hold (`git for-each-ref
   --no-merged=HEAD`), each read from git at its tip: a merged or removed branch drops out by
   itself. Two branches that take one number for two tags fail here before their merges meet
   (2026-12-16: W723's GEOMETRY_FORGET and W437's MAP_MARKS took 52). When git cannot tell, the
   check prints why and does not fail.

The exit code is 1 when a check fails.
"""
import argparse
import ast
import operator
import os
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import REPO, git_env  # noqa: E402

WRITER = os.path.join(REPO, "src", "capture.rs")
LINK = os.path.join(REPO, "src", "link.rs")
READER = os.path.join(REPO, "host", "src", "tag.rs")
# The one home of the tags and of the words of the records' heads (the module `tag`).
RECORDS = os.path.join(REPO, "src", "stream_records.rs")
# The branch whose tags are not new, and the files of each branch that hold tags (W862): the tags
# were in tag.rs and in capture.rs before their one home in stream_records.rs.
MAIN_BRANCH = "master"
BRANCH_FILES = ("host/src/tag.rs", "src/capture.rs", "src/stream_records.rs")
# The constants that least_length names by path, and their files.
READER_MODULES = {"crate::effect_turn": os.path.join(REPO, "host", "src", "effect_turn.rs")}

# The records whose fixed part the writer takes from a value made at run time, by the tag and the
# function of capture.rs that writes it, so this check cannot read it; the reader checks each.
RUN_TIME = {
    ("HEADER", "tee"): "the header that the state keeps: header_record made it, and the check reads header_record",
    ("GAMMA_RAMP", "write_kept"): "the ramp that gamma_ramp kept: gamma_ramp takes it as [u8; GAMMA_RAMP_BYTES]",
    ("EFFECT_CHAIN", "effect_chain"): "the chain of effect_chain.rs read_chain, of a length of its links; effect_turn.rs of the "
                                      "helper checks the head, the links and the model",
}
# The tags whose reader takes a head of a fixed length, and the rest by a word of that head (a
# kind, a flag, a count) with its own check: a record of such a tag may be longer than
# least_length, never shorter.
LONGER = {
    "HEADER": "the stream format and the build id after the abilities: the handshake reads them by the record's length",
    "FRAME_EVENT": "the player reads the kind and the first value; the second is for the file tools",
    "OBJECT": "the player reads the kind and the class; the flags and the handles are for the file tools",
    "INSTANCE_DRAW": "the count of the lights follows the effects and the fog of the flags: tag::needed reads it",
    "CALL": "the arguments after the head of a call: tag::needed takes them by the kind of the call",
}
INTEGER_BYTES = {"u8": 1, "i8": 1, "u16": 2, "i16": 2, "u32": 4, "i32": 4, "f32": 4, "u64": 8, "i64": 8, "f64": 8, "usize": 4}


def without_comments(text):
    """`text` without `//` comments (doc comments too); string literals with `//` are kept."""
    out = []
    for line in text.split("\n"):
        at, quoted = 0, False
        while at < len(line):
            if line[at] == '"' and (at == 0 or line[at - 1] != "\\"):
                quoted = not quoted
            elif not quoted and line.startswith("//", at):
                line = line[:at]
                break
            at += 1
        out.append(line)
    return "\n".join(out)


def closing(text, at):
    """The index of the bracket that closes the one at `at`."""
    pairs = {"(": ")", "[": "]", "{": "}"}
    stack = []
    for i in range(at, len(text)):
        c = text[i]
        if c in pairs:
            stack.append(pairs[c])
        elif c in ")]}":
            if not stack or stack.pop() != c:
                raise ValueError("unbalanced at %d" % i)
            if not stack:
                return i
    raise ValueError("no close for %d" % at)


def split_top(text):
    """The items of a comma list, split at the commas outside brackets."""
    items, depth, start = [], 0, 0
    for i, c in enumerate(text):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            items.append(text[start:i].strip())
            start = i + 1
    last = text[start:].strip()
    if last:
        items.append(last)
    return items


def evaluate(expression, names):
    """The value of an integer expression of numbers, `names` and + - * /."""
    operations = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul, ast.FloorDiv: operator.floordiv, ast.Div: operator.floordiv}

    def value(node):
        if isinstance(node, ast.Constant) and isinstance(node.value, int):
            return node.value
        if isinstance(node, ast.Name) and node.id in names:
            return names[node.id]
        if isinstance(node, ast.BinOp) and type(node.op) in operations:
            return operations[type(node.op)](value(node.left), value(node.right))
        raise ValueError("not a number: %s" % ast.dump(node))
    text = re.sub(r"(\d)_(\d)", r"\1\2", expression)
    text = re.sub(r"\b(\d+)(?:u8|u16|u32|u64|usize|i32)\b", r"\1", text)
    text = re.sub(r"core::mem::size_of::<(\w+)>\(\)", lambda m: str(INTEGER_BYTES[m.group(1)]), text)
    return value(ast.parse(text.strip(), mode="eval").body)


def constants(text, kind="usize|u32"):
    """{name: value} of the `const NAME: usize = EXPR;` of `text` that evaluate."""
    found = {}
    for name, expression in re.findall(r"\bconst (\w+): (?:%s) = ([^;]+);" % kind, text):
        try:
            found[name] = evaluate(expression, found)
        except (ValueError, SyntaxError, KeyError):
            pass
    return found


# The reader.

def reader_tags(text):
    """{name: number} of the top-level tag constants of a tag.rs of a branch older than the one
    home of the tags (W862)."""
    return {name: int(value) for name, value in re.findall(r"^pub const (\w+): u32 = (\d+);", text, re.M)}


def least_lengths(text, modules, bare=None):
    """{tag name: length} of the arms of tag.rs `least_length`; `modules` maps a module path to
    the text of its file, for the constants an arm names by path; `bare` ({name: value}) are the
    constants an arm names alone (the heads of `tag`)."""
    body_at = text.index("pub fn least_length")
    open_at = text.index("match tag {", body_at) + len("match tag ")
    body = without_comments(text[open_at + 1:closing(text, open_at)])
    names = {}
    for path, module in modules.items():
        for name, value in constants(module).items():
            names["%s::%s" % (path, name)] = value
    lengths = {}
    for arm in split_top(body):
        tag, expression = [part.strip() for part in arm.split("=>", 1)]
        if tag == "_":
            continue
        for path in sorted(names, key=len, reverse=True):
            expression = expression.replace(path, str(names[path]))
        lengths[tag] = evaluate(expression, bare or {})
    return lengths


# The writer.

def tag_module(text):
    """The text of the module `tag` of `text` (stream_records.rs, or the capture.rs of an older
    branch)."""
    at = text.index("pub mod tag {") + len("pub mod tag ")
    return text[at:closing(text, at) + 1]


def writer_tags(text):
    """{name: number} of the tags of the module `tag` of `text`."""
    return {name: int(value) for name, value in re.findall(r"pub const (\w+): u32 = (\d+);", tag_module(text))}


def record_tags(records, writer=""):
    """{name: number} of the tags of stream_records.rs, or of capture.rs before their one home (an
    older commit, tools/capture_ab.py)."""
    return writer_tags(records if "pub mod tag {" in records else writer)


class Source:
    """capture.rs with what its parts need: its constants, its functions, its structs, and the
    sizes of the structs of link.rs.

    A part's length is the least that it holds: a `concat` counts its known parts, and a local
    list of parts counts its items. With `strict`, a part's length is its whole length or None:
    a `concat` with a variable part is variable, and so is a local list of parts that the
    function pushes to or extends (tools/capture_ab.py, for the tags whose records have a fixed
    length)."""

    def __init__(self, text, link, strict=False, records=""):
        self.strict = strict
        self.text = without_comments(text)
        # The constants of stream_records.rs (the heads of `tag`), then those of capture.rs.
        self.constants = constants(without_comments(records))
        self.constants.update(constants(self.text))
        self.structs = {}
        for name, body in re.findall(r"struct (\w+)(?:<[^>]*>)? \{([^}]*)\}", self.text):
            self.structs[name] = dict(re.findall(r"(\w+): ([^,]+),", body + ","))
        self.returns = dict(re.findall(r"fn (\w+)\([^)]*\) -> (\[[^\]]+\])", self.text))
        self.functions = []
        for match in re.finditer(r"\bfn (\w+)\s*(?:<[^>]*>)?\(", self.text):
            at = closing(self.text, match.end() - 1)
            body = self.text.find("{", at)
            if body < 0 or ";" in self.text[at:body]:
                continue
            self.functions.append((match.start(), closing(self.text, body), self.text[match.end():at], match.group(1), body))
        self.link_sizes = {name: int(size) for name, size in re.findall(r"assert!\(size_of::<(\w+)>\(\) == (\d+)\);", link)}

    def function_at(self, at):
        """(start, end, parameters, name, body) of the innermost function around `at`."""
        around = [f for f in self.functions if f[0] <= at <= f[1]]
        return max(around, key=lambda f: f[0])

    def tail_length(self, name, depth):
        """The bytes of the value that the function `name` of capture.rs ends with (its last
        expression), or None."""
        found = [f for f in self.functions if f[3] == name]
        if len(found) != 1:
            return None
        _, end, _, _, body = found[0]
        statements = split_top(self.text[body + 1:end].replace(";", ","))
        return self.part_length(statements[-1], end, depth + 1) if statements else None

    def array_length(self, text):
        """The bytes of an array type `[T; N]` (with `&`), or None. N may name a constant of
        capture.rs or stream_records.rs by a path (`tag::SHAPE_HEAD_WORDS`)."""
        match = re.fullmatch(r"&?(?:'\w+ )?\[(\w+); ([^\]]+)\]", text.strip())
        if not match or match.group(1) not in INTEGER_BYTES:
            return None
        try:
            length = re.sub(r"\b(?:\w+::)+(\w+)", r"\1", match.group(2))
            return INTEGER_BYTES[match.group(1)] * evaluate(length, self.constants)
        except (ValueError, SyntaxError):
            return None

    def binding(self, name, at):
        """What `name` is bound to before `at` in its function: ("type", text) or ("value", text),
        or None."""
        start, _, parameters, _, _ = self.function_at(at)
        scope = self.text[start:at]
        found = None
        for match in re.finditer(r"\blet (?:mut )?%s\b\s*(?::\s*([^=]+?))?\s*=\s*" % re.escape(name), scope):
            end = match.end()
            depth = 0
            while end < len(scope) and not (scope[end] == ";" and depth == 0):
                depth += scope[end] in "([{"
                depth -= scope[end] in ")]}"
                end += 1
            found = ("type", match.group(1)) if match.group(1) else ("value", scope[match.end():end].strip())
        for match in re.finditer(r"\blet (\w+) \{([^}]*)\} = (\w+)\(", scope):
            fields = [field.strip() for field in match.group(2).split(",")]
            returned = re.search(r"fn %s\([^)]*\) -> (\w+)" % match.group(3), self.text)
            if name in fields and returned and returned.group(1) in self.structs:
                found = ("type", self.structs[returned.group(1)][name].strip())
        if found:
            return found
        for parameter in split_top(parameters):
            if ":" in parameter and parameter.split(":", 1)[0].strip() == name:
                return ("type", parameter.split(":", 1)[1].strip())
        return None

    def name_length(self, name, at, item_bytes, depth=0):
        """The bytes that `name` holds before `at` (`item_bytes` for each item of a literal
        without a type), or None. A `vec![..]` counts its items: the least it holds."""
        bound = self.binding(name, at)
        if not bound or depth > 8:
            return None
        kind, text = bound
        if self.strict and self.grown(name, at):
            return None
        if kind == "type":
            return self.array_length(text)
        literal = re.fullmatch(r"(?:vec!)?\[(.*)\]", text, re.S)
        if literal:
            repeat = re.fullmatch(r"(\d+)(u8|u16|u32|u64|f32)?\s*;\s*(.+)", literal.group(1).strip(), re.S)
            if repeat:
                each = INTEGER_BYTES[repeat.group(2)] if repeat.group(2) else item_bytes
                return each * evaluate(re.sub(r"\b(?:\w+::)+(\w+)", r"\1", repeat.group(3)), self.constants)
            return item_bytes * len(split_top(literal.group(1)))
        call = re.fullmatch(r"(\w+)\(.*\)", text, re.S)
        if call and call.group(1) in self.returns:
            return self.array_length(self.returns[call.group(1)])
        return self.part_length(text, at, depth + 1)

    def part_length(self, part, at, depth=0):
        """The bytes of a part of a record, or None when the part is variable."""
        part = re.sub(r"\.to_vec\(\)$", "", part.strip())
        if depth > 8:
            return None
        words = re.fullmatch(r"words\((.*)\)", part, re.S)
        if words:
            inner = words.group(1).strip()
            literal = re.fullmatch(r"&\[(.*)\]", inner, re.S)
            if literal and not re.search(r";", literal.group(1)):
                return 4 * len(split_top(literal.group(1)))
            mapped = re.fullmatch(r"&(\w+)\.map\(.*\)", inner, re.S)
            if mapped:
                return self.name_length(mapped.group(1), at, 4, depth)
            name = re.fullmatch(r"&?(\w+)", inner)
            return self.name_length(name.group(1), at, 4, depth) if name else self.part_length(inner, at, depth + 1)
        bytes_of = re.fullmatch(r"bytes_of\(&?(\w+)\)", part)
        if bytes_of:
            bound = self.binding(bytes_of.group(1), at)
            struct = bound and re.fullmatch(r"&(\w+)", bound[1].strip())
            return self.link_sizes.get(struct.group(1)) if struct else None
        integer = re.fullmatch(r"(\w+)\.to_le_bytes\(\)", part)
        if integer:
            bound = self.binding(integer.group(1), at)
            return INTEGER_BYTES.get(bound[1].strip()) if bound and bound[0] == "type" else None
        concat = re.fullmatch(r"\[(.*)\]\.concat\(\)", part, re.S)
        if concat:
            # The least length of the joined parts: a variable part adds nothing.
            lengths = [self.part_length(p, at, depth + 1) for p in split_top(concat.group(1))]
            if self.strict and None in lengths:
                return None
            return sum(length or 0 for length in lengths)
        call = re.fullmatch(r"&?(\w+)\(.*\)", part, re.S)
        if call:
            if call.group(1) in self.returns:
                return self.array_length(self.returns[call.group(1)])
            return self.tail_length(call.group(1), depth)
        name = re.fullmatch(r"&?(\w+)", part)
        if name:
            return self.name_length(name.group(1), at, 1, depth)
        return None

    def grown(self, name, at):
        """Whether the function around `at` pushes to the local list `name` or extends it."""
        start = self.function_at(at)[0]
        return re.search(r"\b%s\s*\.\s*(?:push|extend|extend_from_slice|append|insert)\(" % re.escape(name), self.text[start:at]) is not None

    def parts(self, expression, at):
        """The parts of the record that `expression` gives `write`: a list literal, a local list
        of parts, or one part; each a (text, bytes or None)."""
        expression = expression.strip()
        literal = re.fullmatch(r"&\[(.*)\]", expression, re.S)
        if literal:
            items = split_top(literal.group(1))
        else:
            name = re.fullmatch(r"&?(\w+)", expression)
            bound = self.binding(name.group(1), at) if name else None
            listed = bound and bound[0] == "value" and re.fullmatch(r"(?:vec!)?\[(.*)\]", bound[1], re.S)
            items = split_top(listed.group(1)) if listed else [expression]
            if listed and self.strict and self.grown(name.group(1), at):
                items.append("%s, grown" % name.group(1))
        resolved = []
        for item in items:
            index = re.fullmatch(r"(\w+)\[(\d+)\]", item)
            bound = self.binding(index.group(1), at) if index else None
            listed = bound and bound[0] == "value" and re.fullmatch(r"\[(.*)\]", bound[1], re.S)
            if listed:
                item = split_top(listed.group(1))[int(index.group(2))]
            resolved.append((item, self.part_length(item, at)))
        return resolved

    def records(self):
        """[(tag, line, function, parts)] of each record that capture.rs writes."""
        found = []
        for match in re.finditer(r"\b(?:write|write_record)\(\s*tag::(\w+)\s*,|records\.push\(\(\s*tag::(\w+)\s*,", self.text):
            tag = match.group(1) or match.group(2)
            open_at = match.start() + match.group(0).index("(")
            if match.group(2):
                open_at += 1
            items = split_top(self.text[open_at + 1:closing(self.text, open_at)])
            line = self.text.count("\n", 0, match.start()) + 1
            found.append((tag, line, self.function_at(match.start())[3], self.parts(items[1], match.start())))
        return found


# The other branches (W862).

def names_by_number(tags):
    """{number: [names]} of {name: number}."""
    by_number = {}
    for name, number in sorted(tags.items()):
        by_number.setdefault(number, []).append(name)
    return by_number


def tags_of(reader_text, writer_text, records_text=""):
    """{name: number} of the tag constants of tag.rs, of the module `tag` of capture.rs and of the
    module `tag` of stream_records.rs: a branch has the tags in one or two of them (before their
    one home: in tag.rs and capture.rs; an old branch may lack the module)."""
    tags = reader_tags(reader_text) if reader_text else {}
    for text in (writer_text, records_text):
        if text and "pub mod tag {" in text:
            tags.update(writer_tags(text))
    return tags


def git_in(repo, *args, data=None):
    """The output of git in `repo`, with `common.git_env`: a commit hook's GIT_DIR must not
    point git at the hook's repo (2026-12-16: a first version of the self-test, without it, wrote
    core.bare = true into the shared config of nirender's main checkout)."""
    return subprocess.run(["git", "-C", repo, *args], input=data, capture_output=True, check=True, env=git_env()).stdout


def branch_tags(repo):
    """{branch: {name: number}} of the local branches that HEAD does not hold, each read at its
    tip; {name: number} of MAIN_BRANCH; and {name: number} of the merge base of HEAD and
    MAIN_BRANCH. Each file is read from git once for each blob. Raises
    subprocess.CalledProcessError or OSError when git cannot tell."""
    def git(*args, data=None):
        return git_in(repo, *args, data=data)

    branches = git("for-each-ref", "--no-merged=HEAD", "--format=%(refname:short)", "refs/heads").decode().split()
    base = git("merge-base", "HEAD", MAIN_BRANCH).decode().strip()
    refs = [base, MAIN_BRANCH] + [branch for branch in branches if branch != MAIN_BRANCH]
    keys = [(ref, path) for ref in refs for path in BRANCH_FILES]
    request = "".join("%s:%s\n" % key for key in keys)
    blob_of = {}
    for key, line in zip(keys, git("cat-file", "--batch-check", data=request.encode()).decode().splitlines()):
        # "<blob> blob <size>", or "<ref>:<path> missing" for a branch without the file.
        fields = line.split()
        if len(fields) == 3 and fields[1] == "blob":
            blob_of[key] = fields[0]

    blobs = sorted(set(blob_of.values()))
    out = git("cat-file", "--batch", data="".join(blob + "\n" for blob in blobs).encode())
    text_of, at = {}, 0
    for blob in blobs:
        end = out.index(b"\n", at)
        size = int(out[at:end].split()[2])
        text_of[blob] = out[end + 1:end + 1 + size].decode("utf-8", "replace")
        at = end + 1 + size + 1

    def tags(ref):
        return tags_of(*(text_of.get(blob_of.get((ref, path)), "") for path in BRANCH_FILES))
    return {branch: tags(branch) for branch in refs[2:]}, tags(MAIN_BRANCH), tags(base)


def clashes(here, main, branches, base):
    """The problems of the new tags of `here` ({name: number}), those that `main` does not have
    with that number: `main` or another branch of `branches` ({branch: {name: number}}) has that
    number under another name. A tag of `main` that `base` (the merge base) has with that number
    and `here` no longer has does not count: this branch renamed or removed it."""
    problems = []
    in_use = set(here.values()) | set(main.values()) | {n for tags in branches.values() for n in tags.values()}
    free = max(in_use, default=0) + 1
    new = {name: number for name, number in here.items() if main.get(name) != number}
    for name, number in sorted(new.items(), key=lambda item: (item[1], item[0])):
        taken = [other for other in names_by_number(main).get(number, [])
                 if other != name and not (base.get(other) == number and other not in here)]
        if taken:
            problems.append("tag %s takes %d, and %s has %s = %d: take a number that no branch uses (the next free "
                            "number: %d)" % (name, number, MAIN_BRANCH, " and ".join(taken), number, free))
        for branch, tags in sorted(branches.items()):
            others = [other for other in names_by_number(tags).get(number, []) if other != name]
            if others:
                problems.append("tag %s takes %d, and the local branch %s has %s = %d: take a number that no branch "
                                "uses (the next free number: %d)" % (name, number, branch, " and ".join(others), number, free))
    return problems


def problems_of(writer_text, link_text, reader_text, records_text, modules, listing=False, run_time=None, longer=None):
    """The problems of the tags and the sizes, and the lines of `--list`; `run_time` and `longer`
    in place of RUN_TIME and LONGER (the self-test)."""
    run_time = RUN_TIME if run_time is None else run_time
    longer = LONGER if longer is None else longer
    problems, lines = [], []
    written = writer_tags(records_text)
    for number, names in sorted(names_by_number(written).items()):
        if len(names) > 1:
            problems.append("tag number %d has the names %s in stream_records.rs" % (number, " and ".join(names)))
    least = least_lengths(reader_text, modules, constants(without_comments(tag_module(records_text))))
    for name in least:
        if name not in written:
            problems.append("least_length names %s, which is no tag of stream_records.rs" % name)
    source = Source(writer_text, link_text, records=records_text)
    records = source.records()
    for tag, line, function, parts in records:
        fixed = sum(length for _, length in parts if length is not None)
        shown = "; ".join("%s = %s" % (re.sub(r"\s+", " ", text), "variable" if length is None else length) for text, length in parts)
        if listing:
            lines.append("capture.rs:%d %s (%s): fixed %d: %s" % (line, tag, function, fixed, shown))
        want = least.get(tag, 0)
        if want == 0:
            continue
        if (tag, function) in run_time:
            lines.append("%s of %s (capture.rs:%d) not compared: %s" % (tag, function, line, run_time[(tag, function)]))
            continue
        if fixed < want or (fixed > want and tag not in longer):
            problems.append("capture.rs:%d (%s) writes %s with a fixed part of %d bytes, and least_length of tag.rs is %d (the parts: %s)" % (
                line, function, tag, fixed, want, shown))
    for tag, function in run_time:
        if (tag, function) not in {(t, f) for t, _, f, _ in records}:
            problems.append("RUN_TIME names %s of %s, and capture.rs writes no such record" % (tag, function))
    for tag, length in least.items():
        if length and tag not in {t for t, _, _, _ in records}:
            problems.append("least_length gives %s %d bytes, and capture.rs writes no record of it" % (tag, length))
    return problems, lines, len(written), len(records)


def self_test():
    records = """
pub mod tag {
    /// two words
    pub const PAIR: u32 = 1;
    pub const PAIR_WORDS: usize = 2;
    pub const HEAD: u32 = 2;
    pub const HEAD_WORDS: usize = 3;
    pub const SCENE: u32 = 3;
    pub const LIST: u32 = 4;
    pub const END: u32 = 5;
    pub const CALL: u32 = 9;
    pub const HEADER: u32 = 11;
}
pub mod shape {
    pub const FOG: u32 = 32;
}
"""
    writer = """
pub use crate::stream_records::tag;
struct Parts<'a> {
    head: [u32; 2],
    rest: &'a [u8],
}
fn parts_of() -> Parts<'static> { todo!() }
fn picture() -> [u32; 5] { [0; 5] }
pub unsafe fn pair(a: u32, b: u32) {
    write(tag::PAIR, &[words(&[a, b]), bytes]);
}
pub unsafe fn head(head: &[u32; tag::HEAD_WORDS], name: &[u8]) {
    write(tag::HEAD, &[words(head), name]);
}
fn header_record(width: u32) -> Vec<u8> {
    let mut header = words(&[width, 1, 2, 3, 4]).to_vec();
    header.extend_from_slice(&id_bytes());
    header
}
pub unsafe fn start(width: u32) {
    let header = header_record(width);
    write(tag::HEADER, &[&header]);
}
pub unsafe fn tee() {
    let header = {
        s.header.clone()
    };
    write(tag::HEADER, &[&header]);
}
pub unsafe fn call(index: u32, args: &[u32]) {
    let mut head = vec![index, 0, 0, args.len() as u32];
    head.extend_from_slice(args);
    write(tag::CALL, &[words(&head), words(&[1, 2])]);
}
pub unsafe fn scene(scene: &SceneV2) {
    write(tag::SCENE, &[bytes_of(scene)]);
}
pub unsafe fn list(ids: &[u32]) {
    let size = [0u8; 12];
    let head = [1, 2];
    let tables = [words(&head), words(ids)];
    let Parts { head: own, rest } = parts_of();
    write(tag::LIST, &[tables[0], tables[1], &size]);
    write_record(tag::LIST, &[words(&picture()), rest], true);
}
pub unsafe fn end(start: u32, end: u32) {
    records.push((tag::END, [start.to_le_bytes(), end.to_le_bytes()].concat()));
}
"""
    link = "const _: () = assert!(size_of::<SceneV2>() == 88);\n"
    reader = """
pub use crate::stream_records::tag::*;
pub const KNOWN: [u32; 7] = [PAIR, HEAD, SCENE, LIST, END, CALL, HEADER];
pub fn least_length(tag: u32) -> usize {
    match tag {
        // the words
        PAIR => PAIR_WORDS * 4,
        HEAD => (crate::m::WORDS + 1) * 4,
        SCENE => 88,
        LIST => 20,
        END => 8,
        CALL => 16,
        HEADER => 16,
        _ => 0,
    }
}
"""
    modules = {"crate::m": "pub const WORDS: usize = 2;\n"}
    run_time = {("HEADER", "tee"): "the kept header"}
    longer = {"CALL": "the arguments", "HEADER": "the format"}

    def check(writer_text=writer, link_text=link, reader_text=reader, records_text=records, run=run_time, more=longer):
        return problems_of(writer_text, link_text, reader_text, records_text, modules, True, run, more)
    problems, lines, tags, written = check()
    assert problems == [], problems
    assert (tags, written) == (7, 9), (tags, written)
    assert len([line for line in lines if line.startswith("HEADER of tee (") and line.endswith("not compared: the kept header")]) == 1, lines
    # HEADER of start: 20 (header_record's last value, the words before .to_vec(); the build id
    # is not counted); CALL: 16 of vec![..], then 8.
    assert any("HEADER (start): fixed 20" in line for line in lines) and any("CALL (call): fixed 24" in line for line in lines), lines

    # The strict mode (tools/capture_ab.py): the default keeps the least lengths above; strict
    # makes a grown list and the concat of a variable part variable, and keeps the whole lengths.
    def lengths(strict):
        return {(tag, function): [length for _, length in parts] for tag, _, function, parts in Source(writer, link, strict, records).records()}
    least, whole = lengths(False), lengths(True)
    assert least[("HEADER", "start")] == [20] and whole[("HEADER", "start")] == [None], (least, whole)
    assert least[("CALL", "call")] == [16, 8] and whole[("CALL", "call")] == [None, 8], (least, whole)
    for record in (("END", "end"), ("SCENE", "scene")):
        assert least[record] == whole[record] and None not in whole[record], (record, least, whole)
    shown = "[words(&[ids.len() as u32]), words(ids)].concat()"
    for strict, want in ((False, 4), (True, None)):
        source = Source(writer, link, strict, records)
        assert source.part_length(shown, source.text.index("write(tag::LIST")) == want, (strict, want)

    # The nulls: each must fail with its line.
    def fails(want, **changes):
        found = check(**changes)[0]
        assert found and want in found[0], (want, found)
    # The head words of stream_records.rs: the writer's array of HEAD_WORDS, and the reader's arm
    # PAIR_WORDS * 4.
    fails("(head) writes HEAD with a fixed part of 16 bytes", records_text=records.replace("HEAD_WORDS: usize = 3", "HEAD_WORDS: usize = 4"))
    fails("(pair) writes PAIR with a fixed part of 8 bytes, and least_length of tag.rs is 12", records_text=records.replace("PAIR_WORDS: usize = 2", "PAIR_WORDS: usize = 3"))
    fails("least_length names GONE, which is no tag of stream_records.rs", reader_text=reader.replace("        END => 8,\n", "        END => 8,\n        GONE => 4,\n"))
    fails("(pair) writes PAIR with a fixed part of 12 bytes", writer_text=writer.replace("words(&[a, b])", "words(&[a, b, a])"))
    fails("(scene) writes SCENE with a fixed part of 92 bytes", link_text=link.replace("88", "92"))
    fails("(list) writes LIST with a fixed part of 19 bytes", writer_text=writer.replace("let size = [0u8; 12];", "let size = [0u8; 11];"))
    fails("(list) writes LIST with a fixed part of 24 bytes", writer_text=writer.replace("-> [u32; 5]", "-> [u32; 6]"))
    fails("(end) writes END with a fixed part of 12 bytes", writer_text=writer.replace("start: u32", "start: u64"))
    # A longer record of a tag that is not on the list, a shorter one of a tag that is, a record
    # written at run time that is not on its list, and a list entry with no record.
    fails("(call) writes CALL with a fixed part of 24 bytes", more={"HEADER": "the format"})
    fails("(start) writes HEADER with a fixed part of 12 bytes", writer_text=writer.replace("[width, 1, 2, 3, 4]", "[width, 1, 2]"))
    fails("(tee) writes HEADER with a fixed part of 0 bytes", run={})
    fails("RUN_TIME names HEADER of gone", run={("HEADER", "tee"): "kept", ("HEADER", "gone"): "no such writer"})
    twin = check(records_text=records.replace("    pub const HEADER", "    pub const TWIN: u32 = 5;\n    pub const HEADER"))[0]
    assert "tag number 5 has the names END and TWIN in stream_records.rs" in twin, twin
    # The tags of a branch: tag.rs and capture.rs before the one home, stream_records.rs after it;
    # a module of another name (the flags) has no tags.
    old_reader, old_writer = "pub const A: u32 = 1;\n", "pub mod tag {\n    pub const B: u32 = 2;\n}\n"
    assert tags_of(old_reader, old_writer) == {"A": 1, "B": 2}
    assert tags_of(reader, writer, records) == writer_tags(records) and "FOG" not in tags_of("", "", records)
    assert record_tags(records, writer) == record_tags("", records) == writer_tags(records)

    # The numbers of the other branches (W862). A new tag whose number another branch has under
    # another name fails; the same name, a tag that main already has, and no branch pass.
    main = {"A": 1, "B": 2}
    assert clashes({"A": 1, "B": 2, "NEW": 3}, main, {"other": {"A": 1, "B": 2, "MARKS": 3}}, main) == [
        "tag NEW takes 3, and the local branch other has MARKS = 3: take a number that no branch uses "
        "(the next free number: 4)"], clashes({"A": 1, "B": 2, "NEW": 3}, main, {"other": {"MARKS": 3}}, main)
    assert clashes({"A": 1, "B": 2, "NEW": 3}, main, {"same": {"NEW": 3}, "none": {}}, main) == []
    assert clashes({"A": 1, "B": 2}, main, {"old": {"GONE": 2}}, main) == []
    assert clashes({"A": 1, "B": 2, "NEW": 3}, main, {}, main) == []
    # The numbers of main (verdict 1267 C1). A branch older than main's FORGET fails with MARKS on
    # its number; a rename of this branch passes; the null of the rename: OLD is still here.
    assert clashes({"A": 1, "MARKS": 3}, {"A": 1, "FORGET": 3}, {}, {"A": 1}) == [
        "tag MARKS takes 3, and master has FORGET = 3: take a number that no branch uses (the next free number: 4)"]
    assert clashes({"A": 1, "B": 3}, {"A": 1, "OLD": 3}, {}, {"A": 1, "OLD": 3}) == []
    assert clashes({"A": 1, "OLD": 5, "B": 3}, {"A": 1, "OLD": 3}, {}, {"A": 1, "OLD": 3}) != []

    # The reader of the branches, in a scratch repo: main has A; the branch "marks" takes 3 for
    # MARKS; HEAD, the branch "forget", takes 3 for FORGET; the branch "merged" is in HEAD.
    # GIT_DIR names another scratch repo meanwhile, as a commit hook names its repo: the git calls
    # must leave that repo as it was (the null of git_in).
    with tempfile.TemporaryDirectory() as outer, tempfile.TemporaryDirectory() as repo, \
            tempfile.TemporaryDirectory() as no_hooks:
        git_in(outer, "init", "-q")
        hook_dir = os.environ.get("GIT_DIR")
        os.environ["GIT_DIR"] = os.path.join(outer, ".git")
        try:
            scratch_branches(repo, no_hooks)
        finally:
            if hook_dir is None:
                del os.environ["GIT_DIR"]
            else:
                os.environ["GIT_DIR"] = hook_dir
        bare = git_in(outer, "config", "--get", "core.bare").decode().strip()
        refs = git_in(outer, "for-each-ref", "--format=%(refname)").decode().split()
        assert bare == "false" and refs == [], (bare, refs)
    print("check_stream_tags self-test: ok")


def scratch_branches(repo, no_hooks):
    """The part of the self-test that reads branches, in the scratch repo `repo`; `no_hooks` is an
    empty folder, the hooks of its commits (verdict 1267 N2)."""
    def tag_rs(tags):
        return "".join("pub const %s: u32 = %d;\n" % item for item in tags.items())

    def git(*args):
        git_in(repo, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=" + no_hooks,
               "-c", "commit.gpgsign=false", *args)

    def commit(tags, message, records=False):
        """A commit of the tags in tag.rs, as a branch before their one home had them, or with
        `records` in the module `tag` of src/stream_records.rs."""
        path = "src/stream_records.rs" if records else "host/src/tag.rs"
        text = "pub mod tag {\n%s}\n" % tag_rs(tags).replace("pub", "    pub") if records else tag_rs(tags)
        os.makedirs(os.path.dirname(os.path.join(repo, path)), exist_ok=True)
        with open(os.path.join(repo, path), "w", encoding="ascii", newline="\n") as file:
            file.write(text)
        git("add", path)
        git("commit", "-q", "-m", message)
    git("init", "-q", "-b", MAIN_BRANCH)
    commit({"A": 1}, "main")
    git("switch", "-q", "-c", "marks")
    commit({"A": 1, "MARKS": 3}, "marks", records=True)
    git("switch", "-q", "-c", "merged", MAIN_BRANCH)
    commit({"A": 1, "B": 2}, "merged")
    git("switch", "-q", "-c", "forget")
    commit({"A": 1, "B": 2, "FORGET": 3}, "forget")
    branches, main_tags, base_tags = branch_tags(repo)
    assert (sorted(branches), main_tags, base_tags) == (["marks"], {"A": 1}, {"A": 1}), (branches, main_tags, base_tags)
    found = clashes({"A": 1, "B": 2, "FORGET": 3}, main_tags, branches, base_tags)
    assert len(found) == 1 and found[0].startswith("tag FORGET takes 3, and the local branch marks has MARKS = 3"), found
    # The null: with MARKS on 4, the same reader finds no clash.
    git("switch", "-q", "marks")
    commit({"A": 1, "MARKS": 4}, "marks on 4", records=True)
    git("switch", "-q", "forget")
    branches, main_tags, base_tags = branch_tags(repo)
    assert clashes({"A": 1, "B": 2, "FORGET": 3}, main_tags, branches, base_tags) == [], branches
    # Main moves on after the fork: its LATE = 5 is not in the merge base, so EARLY = 5 fails.
    git("switch", "-q", MAIN_BRANCH)
    commit({"A": 1, "LATE": 5}, "late")
    git("switch", "-q", "forget")
    branches, main_tags, base_tags = branch_tags(repo)
    assert (main_tags, base_tags) == ({"A": 1, "LATE": 5}, {"A": 1}), (main_tags, base_tags)
    found = clashes({"A": 1, "B": 2, "FORGET": 3, "EARLY": 5}, main_tags, branches, base_tags)
    assert found and found[0].startswith("tag EARLY takes 5, and master has LATE = 5"), found


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--list", action="store_true", help="print each record's parts and their lengths")
    ap.add_argument("--self-test", action="store_true", help="the tests of the parsing, with the nulls")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    read = lambda path: open(path, encoding="utf-8").read()  # noqa: E731
    modules = {path: read(file) for path, file in READER_MODULES.items()}
    writer, reader, shared = read(WRITER), read(READER), read(RECORDS)
    problems, lines, tags, records = problems_of(writer, read(LINK), reader, shared, modules, args.list)
    try:
        branches, main_tags, base_tags = branch_tags(REPO)
        problems += clashes(tags_of(reader, writer, shared), main_tags, branches, base_tags)
        lines.append("numbers: %d tags against %s and %d local branches that HEAD does not hold" % (
            tags, MAIN_BRANCH, len(branches)))
    except (subprocess.CalledProcessError, OSError, ValueError, IndexError) as error:
        lines.append("numbers: the other branches are not checked: git cannot tell (%s)" % error)
    for line in lines:
        print(line)
    for problem in problems:
        print("FAIL: " + problem)
    if not problems:
        print("stream tags ok: %d tags of stream_records.rs, %d records of capture.rs against tag.rs" % (tags, records))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
