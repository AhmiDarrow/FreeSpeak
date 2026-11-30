# Contributing to FreeSpeak

FreeSpeak is AGPL-3.0-or-later. There is no Contributor License Agreement (CLA)
and there will not be one. A CLA that allowed relicensing would be incompatible
with the project's "untouchable" rule: no outside party should be able to take
the code proprietary.

Inbound license equals outbound license. By contributing, you license your work
under AGPL-3.0-or-later (or, for protocol specifications and test vectors under
`docs/` that are marked otherwise, MIT or CC0 as stated in the file).

## Keeping worktrees in sync

Use the GitHub repository as `origin`. Before starting a change, fetch the
current branch tips and create a topic branch from the updated main branch.

```sh
git fetch --prune origin
git switch -c my-topic --no-track origin/main
```

A linked worktree shares fetched references with the other worktrees, but
its checkout stays at its own commit. Before opening a PR, fetch again,
integrate any changes from `origin/main`, and test the combined tree.
After merging the PR, return to the primary checkout and fast-forward it.

```sh
git switch main
git pull --ff-only origin main
```

If the fast-forward fails, inspect the local commits and working changes
before switching branches. Keep unpublished work on a topic branch.

## Developer Certificate of Origin

Every commit must be signed off with a `Signed-off-by` line, certifying the
Developer Certificate of Origin (DCO) 1.1 below. Example:

    Signed-off-by: Your Name <you@example.com>

Use `git commit -s` to add it. Pull requests without a valid sign-off will not
be merged.

```
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.

Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same open source license (unless I am
    permitted to submit under a different license), as indicated
    in the file; or

(c) The contribution was provided directly to me by some other
    contributor who certified (a), (b) or (c) and I have not
    modified it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off)
    is maintained indefinitely and may be redistributed consistent
    with this project or the open source license(s) involved.
```

## Measuring voice latency

Changes to the voice path (capture, encode, jitter buffer, playout) should be
measured, not judged by ear. The benchmark talks for ten seconds per network
profile over a real host and prints a table of average, p50 and p95 latency,
where the delay settled, and how many frames were concealed or lost:

```
FREESPEAK_VOICE_BENCH=1 cargo test --release -p freespeak-core --test voice_latency -- --nocapture
```

Add `FREESPEAK_VOICE_BENCH_ONLY=<profile>` to run one profile, and
`FREESPEAK_VOICE_TRACE=1` to print every playout decision (start, back-off,
catch-up, skipped frames) to stderr. Run it with nothing else heavy on the
machine (including CI runners on it): CPU contention shows up as latency.

## Practical notes

- Do not add telemetry, accounts, or a central service.
- Do not add third-party dependencies without an explicit architecture
  discussion. The allowed set is listed in `docs/architecture.md`.
- Sign commits. Do not use `--no-signoff`.
