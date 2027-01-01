# Contributing to Maabar

Maabar is user-mode emulation of AArch64 programs on x86_64, built on the Barzek
translation engine. This file is the rules; the state of the work is in
[`docs/STATE.md`](docs/STATE.md), and what building against the engine turned up is
in [`docs/ENGINE-FINDINGS.md`](docs/ENGINE-FINDINGS.md).

## The gate

```sh
scripts/check.sh          # format, clippy, tests in both profiles
scripts/check.sh --fast   # the same, debug profile only
```

That is the whole gate: the three gate lines in `crates/maabar-tests` are inside
`cargo test`, so there is no second command to remember. CI runs the same script
on every pull request.

It needs `rustc` with the `aarch64-unknown-none` target, because the tests build
the guest fixtures themselves: `rustup target add aarch64-unknown-none`. Without
it they fail on `guest fixture build failed`, which is a toolchain problem, not a
repository problem.

## Where the documents live

| question | file |
| --- | --- |
| where the work is, what closed, what is open | [`docs/STATE.md`](docs/STATE.md) |
| what building against the engine turned up | [`docs/ENGINE-FINDINGS.md`](docs/ENGINE-FINDINGS.md) |
| the rules, the gate, the commit and version conventions | this file |
| the route for an agent starting from a clone | [`AGENTS.md`](AGENTS.md) |

**`AGENTS.md` and `CLAUDE.md` are tracked**, so a clone carries them, and
`.gitattributes` keeps them out of release archives with `export-ignore`. That is
the settled rule in all three repositories - **tracked, never shipped.** A
gitignored file is in neither the clone nor the release, which is the wrong trade
for a document.

## Rules this repository keeps

**A rule that is not enforced by a script in CI is not a rule.** Where a rule below
has no check behind it, that is stated rather than implied.

1. **One command, and it is `scripts/check.sh`.** If knowing whether the repository
   is sound takes more than a minute, whoever is working on it is guessing.
2. **A passing test is only evidence if it could have failed.** A new test is shown
   red before it is believed.
3. **The gate lines answer different questions** - our run against our record, our
   run against the kernel's recorded answer, and the record against a kernel that
   is running. None replaces another, and none is allowed to skip silently: a check
   that stops happening is the failure those lines exist to catch.
4. **Every number carries its population, its input set and the commit it was
   measured at**, and a coverage figure says whether it counts Lowered, Entered &
   Returned, or Matched qemu. **The counts that can be read off the tree are enforced by a
   script**: `scripts/check-doc-counts.py` compares the fixture and census counts README
   states with `scripts/build-guest.sh` and the census. The rest of it - a number's
   population, its input set and its commit - is still enforced by review, because Maabar
   has no claims register yet.
5. **Versions follow SemVer.** A break bumps MAJOR, backward-compatible
   functionality bumps MINOR, a fix bumps PATCH. Under `0.x` anything may change.
   The tag starts with `v` and the crate version does not, and the two match
   exactly. **The bump and the tag land in the same commit.**
6. **Commit messages follow Conventional Commits**: `feat:`, `fix:`, `feat!:` with
   what broke in the body, `docs:`, `style:`, `ci:`, `refactor:`, `test:`.
   **Rules 5 and 6 are prose only**: this repository has no `check-version.py` and
   no commit-message check yet. That is the debt, written down.
7. **The engine is a dependency, not a copy.** Maabar pins Barzek by revision; a
   finding about the engine goes in `docs/ENGINE-FINDINGS.md` attributed to the
   Barzek commit it was measured at, and an engine change that fixes it lands in
   Barzek.
8. **A hash in a document resolves in a named repository, or it is not there.** A
   commit id is evidence only if a reader can look it up, and a reader who looks for
   an engine commit in Maabar and does not find it concludes the document is wrong.
   A measurement of a head that no longer exists in any history is recorded as a
   date and a method, not as a hash, and the number keeps the milestone it belongs
   to. **Enforced by review**: a script cannot tell which repository a bare hash
   belongs to, so naming the repository at each citation is what would make this
   checkable, and that is the work it would take.
