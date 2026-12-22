"""Writes the file that describes a PBR texture set, from the set's own textures.

    python -I tools/pbr_set.py <folder of the set> --name "MET-PBR" --green smoothness --blue unused
        [--normal _n] [--spec _spec] [--out <file.toml>]

The file goes into `Data Files/shaders/pbr-sets` of the game, or into that folder of the set's
mod. It says what the green and the blue of the set's spec maps hold, how its maps are named, and
which textures it has: every texture with a spec map in the folder. MGE XE's `mge-config`
(`pbr_sets.rs`) reads it.

--green roughness (OpenMW-PBR) or smoothness (zesterer's shaders); --blue occlusion or unused.
--normal: the end of the names of the normal maps, once for each end, the first one first.
"""
import argparse
import os
import sys


def names(folder, spec):
    """The textures of `folder` that have a spec map: their paths in the `textures` folder, in
    small letters, without the end of the map and the extension."""
    found = set()
    end = f"{spec.lower()}.dds"
    for root, _, files in os.walk(folder):
        parts = os.path.relpath(root, folder).lower().split(os.sep)
        if "textures" in parts:
            parts = parts[parts.index("textures") + 1:]
        elif os.path.basename(os.path.normpath(folder)).lower() != "textures":
            continue
        parts = [part for part in parts if part != "."]
        found.update("/".join(parts + [name.lower()[:-len(end)]]) for name in files if name.lower().endswith(end))
    return sorted(found)


def quoted(text):
    """A basic string of TOML."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder")
    parser.add_argument("--name", required=True)
    parser.add_argument("--green", choices=["roughness", "smoothness"], default="roughness")
    parser.add_argument("--blue", choices=["occlusion", "unused"], default="occlusion")
    parser.add_argument("--normal", action="append")
    parser.add_argument("--spec", default="_spec")
    parser.add_argument("--out")
    args = parser.parse_args()
    textures = names(args.folder, args.spec)
    if not textures:
        sys.exit(f"no texture *{args.spec}.dds in a `textures` folder of {args.folder}")
    lines = [
        f"name = {quoted(args.name)}",
        f"green = {quoted(args.green)}",
        f"blue = {quoted(args.blue)}",
        f"normal = [{', '.join(quoted(end) for end in args.normal or ['_nh', '_n'])}]",
        f"spec = {quoted(args.spec)}",
        "textures = [",
        *(f"    {quoted(name)}," for name in textures),
        "]",
    ]
    text = "\n".join(lines) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8", newline="\n") as file:
            file.write(text)
        print(f"{args.out}: {len(textures)} textures")
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
