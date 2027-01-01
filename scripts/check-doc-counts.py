#!/usr/bin/env python3
"""Fail when a count stated in README.md disagrees with the tree it describes.

`scripts/test-census.sh` compares the census with the tree. Nothing compared the
numbers the documents state with either, so a count in a page was checked by
whoever last read it - and a number nothing reads is a number that drifts, which
is the failure the census exists to catch one layer down. This is the same idea
for the page a newcomer reads first.

Two claims are checked, both about the tree at HEAD:

- how many guest fixtures there are, against the names `scripts/build-guest.sh`
  builds - the script is the population, because an image that is not built is
  not a fixture;
- how many tests the census holds, against the lines of
  `crates/maabar-tests/census.txt`.

Only README.md is read, and that is deliberate. The dated sections of
`docs/STATE.md` and the milestone documents are measurements of a head, not of this
tree: "census 190" is what milestone 16 measured, and the census lists 239 today.
Comparing a past measurement with today's tree fails forever and teaches everyone
to skip this check, so those sections carry their own provenance instead - the
method that produced each number, and the head it was taken on where that head is
still in the history. A number about the tree as it stands belongs in README, which
is what this reads.

A claim that is missing is a failure too: a check with nothing to compare is not
a pass, it is a page that stopped stating the thing the check was written for.

Usage: scripts/check-doc-counts.py
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
README = ROOT / "README.md"
BUILD = ROOT / "scripts" / "build-guest.sh"
CENSUS = ROOT / "crates" / "maabar-tests" / "census.txt"


def fixture_names():
    """The fixture names `scripts/build-guest.sh` builds, in the order it lists."""
    text = BUILD.read_text()
    listed = re.search(r"for name in(.*?);\s*do", text, re.S)
    if listed is None:
        sys.exit(
            "scripts/build-guest.sh has no `for name in ...; do` list: this check "
            "reads the fixtures from that list and cannot count what it cannot find."
        )
    names = listed.group(1).replace("\\", " ").split()
    if not names:
        sys.exit("scripts/build-guest.sh lists no fixtures: nothing was counted.")
    duplicates = sorted({name for name in names if names.count(name) > 1})
    if duplicates:
        sys.exit(f"scripts/build-guest.sh builds {', '.join(duplicates)} twice.")
    return names


def census_names():
    """The test names the census lists, one per line."""
    names = [line.strip() for line in CENSUS.read_text().splitlines() if line.strip()]
    if not names:
        sys.exit(
            "crates/maabar-tests/census.txt is empty: an empty census is a listing "
            "that went wrong, not a tree with no tests."
        )
    return names


# what, the phrasing that states it, what counts, and how the count is read
CLAIMS = (
    (
        "guest fixtures",
        r"\b(\d+) (?:AArch64 )?(?:test images|fixtures)\b",
        "scripts/build-guest.sh builds",
        fixture_names,
    ),
    (
        "tests in the census",
        r"\b(\d+) test names\b",
        "crates/maabar-tests/census.txt lists",
        census_names,
    ),
)


def main():
    readme = README.read_text().splitlines()
    failed = False

    for what, phrasing, source, read in CLAIMS:
        actual = len(read())
        stated = [
            (number, line, int(count))
            for number, line in enumerate(readme, start=1)
            for count in re.findall(phrasing, line)
        ]
        if not stated:
            print(
                f"README.md no longer states how many {what} there are.\n\n"
                f"This check compares that number with the tree, and with the claim "
                f"gone there is nothing to compare - which is not a pass. State it "
                f"again in the wording this reads ({phrasing!r}), or change the check "
                f"in the same commit and say why.",
                file=sys.stderr,
            )
            failed = True
            continue
        for line_number, line, count in stated:
            if count == actual:
                print(f"README.md:{line_number}: {count} {what}, and {source} {actual}")
            else:
                print(
                    f"README.md:{line_number}: says {count} {what}, and {source} "
                    f"{actual}",
                    file=sys.stderr,
                )
                failed = True

    if failed:
        print(
            "\nA count in README is a claim about this tree. Change the number in the "
            "same commit as the change that moved it, and if the count moved for a "
            "reason worth knowing, say what it was in the commit message.",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
