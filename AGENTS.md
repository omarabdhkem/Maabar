# Starting from a clone

Read this first, then the file it points at. Nothing here restates what another
page owns; the point of this file is the route.

| to find | read |
| --- | --- |
| the gate, and how long it takes | `scripts/check.sh` - format, clippy, tests in both profiles, about 40 s cold. `CONTRIBUTING.md` says what it proves |
| where the work is, what closed, what is open | `docs/STATE.md`, newest section first |
| what building against the engine turned up, each finding attributed to a Barzek commit | `docs/ENGINE-FINDINGS.md` |
| the milestone being built and its authority | `docs/MILESTONE-<n>.md`, and `docs/STATE.md` for which one is current |
| how the image is produced and what it must print | `docs/IMAGE.md` |
| the rules: versions, commits, the gate, what a passing test has to be | `CONTRIBUTING.md` |
| the seam between this repository and the engine | `docs/SEAM.md` |

## Invariants, one line each, with the file that owns them

- **The engine is a dependency, not a copy.** `Cargo.toml` pins Barzek by revision; an engine fix lands in Barzek and this repository moves the pin.
- **A passing test is only evidence if it could have failed.** `CONTRIBUTING.md`, rule 2.
- **A check that quietly stops happening is the failure the gate exists to catch** - no gate line is allowed to skip. `docs/STATE.md`, "The gate, as it stands".
- **A number carries its population, its input set and its commit.** `CONTRIBUTING.md`, rule 4 - prose only today.
- **The guest fixtures are built by the tests**, so the toolchain needs `aarch64-unknown-none`. `scripts/check.sh` header.

## What this file is not

It is not a plan and not a status page: `docs/STATE.md` is the status and the
milestone documents are the plan. It carries no `file:line` reference, because
those decay every time the code moves.

A shared file has an expected hash. A change to one either lands on that hash in every repository that carries it, or says in its commit message why it does not. A description of what a file should contain is not checkable; the hash is, and it is what told us that six copies had drifted apart while each one looked right on its own.
