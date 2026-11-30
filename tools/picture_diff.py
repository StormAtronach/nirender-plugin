"""Compares two pictures of the same size and prints how different they are.

    python tools/picture_diff.py a.png b.png [--sheet sheet.png] [--mask x,y,w,h ...]

The numbers: the part of the pixels that are different at all, the part that are different by
more than 2, 8 and 32 of 255 in a colour, the mean difference, and the largest one. `--sheet`
saves the two pictures and their difference, made 8 times stronger, side by side. `--mask`
leaves a rectangle out of the comparison: a clock, a frame counter.

The exit code is 0. A caller reads the numbers with `compare`.
"""
import argparse
import sys

import numpy
import os

# Pillow of OSGeo4W needs the DLLs of C:/OSGeo4W/bin. A shell of OSGeo4W gives them; a child
# process of another script does not (2026-10-16).
if os.name == "nt" and os.path.isdir(r"C:\OSGeo4W\bin"):
    os.add_dll_directory(r"C:\OSGeo4W\bin")
from PIL import Image


def load(path):
    return numpy.asarray(Image.open(path).convert("RGB"), dtype=numpy.int16)


def compare(a, b, masks=()):
    """Returns the numbers of the comparison of two pictures as a dict."""
    if a.shape != b.shape:
        return {"problem": "sizes %s and %s" % (a.shape[1::-1], b.shape[1::-1])}
    difference = numpy.abs(a - b).max(axis=2)
    keep = numpy.ones(difference.shape, dtype=bool)
    for x, y, w, h in masks:
        keep[y:y + h, x:x + w] = False
    values = difference[keep]
    pixels = values.size
    return {
        "pixels": int(pixels),
        "different": float((values > 0).sum()) / pixels,
        "over2": float((values > 2).sum()) / pixels,
        "over8": float((values > 8).sum()) / pixels,
        "over32": float((values > 32).sum()) / pixels,
        "mean": float(numpy.abs(a - b).mean(axis=2)[keep].mean()),
        "largest": int(values.max()) if pixels else 0,
    }


def one_step(a, b):
    """The rule of W704 (the owner's D871): the text of two picture files that differ by one brightness step of 255 at
    most in each channel, with the number of changed pixels, which has no limit. None for equal pictures, for a larger
    difference and for another size. A picture that cannot be read raises, as in `load`. Such a picture passes, but it is
    never called equal.

    Only three comparisons call it: the accepted pictures of the replay gate (main, hooks and tour), the light fade, and
    the base against the build under test of the instance A/B. The accepted pictures are not replaced, so the steps of
    the replay gate cannot add up. The other two compare with the base build, so each merge can add one more step there.
    Every other comparison is exact."""
    numbers = compare(load(a), load(b))
    if "problem" in numbers or numbers["largest"] != 1:
        return None
    return "within one brightness step: %d changed pixels, largest difference %d" % (round(numbers["different"] * numbers["pixels"]), numbers["largest"])


def step_cases(colour):
    """For the self-tests of the callers of `one_step`: (steps, changed pixels, picture) of 8 x 8 pictures of `colour`:
    the equal one, and one channel moved by 1 or 2 steps, up and down, in one pixel and in each. In the last one, each
    pixel moves by 1 step and one of them by 2."""
    cases = [(0, 0, Image.new("RGB", (8, 8), colour))]
    for channel in range(3):
        for steps in (1, -1, 2, -2):
            changed = tuple(value + steps * (index == channel) for index, value in enumerate(colour))
            one = Image.new("RGB", (8, 8), colour)
            one.putpixel((3, 5), changed)
            cases += [(steps, 1, one), (steps, 64, Image.new("RGB", (8, 8), changed))]
    mixed = Image.new("RGB", (8, 8), tuple(value + 1 for value in colour))
    mixed.putpixel((3, 5), (colour[0] + 2, colour[1], colour[2]))
    return cases + [(2, 64, mixed)]


def text(numbers):
    if "problem" in numbers:
        return numbers["problem"]
    return "different %.3f %%, over 2: %.3f %%, over 8: %.3f %%, over 32: %.3f %%, mean %.3f, largest %d" % (
        numbers["different"] * 100, numbers["over2"] * 100, numbers["over8"] * 100, numbers["over32"] * 100, numbers["mean"],
        numbers["largest"])


def sheet(a, b, path):
    """Saves a, b and their difference side by side, at half size."""
    difference = numpy.clip(numpy.abs(a - b) * 8, 0, 255)
    row = numpy.concatenate([a, b, difference], axis=1).astype(numpy.uint8)
    image = Image.fromarray(row)
    image.resize((image.width // 2, image.height // 2)).save(path)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("a")
    ap.add_argument("b")
    ap.add_argument("--sheet")
    ap.add_argument("--mask", action="append", default=[], help="x,y,w,h of a rectangle to leave out")
    args = ap.parse_args()
    a, b = load(args.a), load(args.b)
    masks = [tuple(int(v) for v in mask.split(",")) for mask in args.mask]
    print(text(compare(a, b, masks)))
    if args.sheet and a.shape == b.shape:
        sheet(a, b, args.sheet)
    return 0


if __name__ == "__main__":
    sys.exit(main())
