# Pley

The instructions for coding agents, Claude Code included, are in AGENTS.md:

@AGENTS.md

## Trav_build: the test builds from this branch

`experiment/apple_test_release` is built as `Trav_build_<version>`, and has
all of EMSTrav's work: every feature, fix and extra he made or asked for.
This section and `scripts/trav` are on this branch only, and go in no pull
request.

- Before you hand over a build, or say what is in one, fetch the fork and run
  `bun scripts/trav/check-build.mjs HEAD`. Hand over nothing while it fails.
  Say what it printed, never "everything is in" from memory.
- It fails on a branch of the fork that isn't in the build and isn't listed in
  `scripts/trav/branches.json`. Merge that branch. List one as `left out` only
  when EMSTrav said so, or it isn't his work, and tell him.
- A new feature gets a line under `features` there, in the commit that brings
  it in: a file and words in it that are gone when the feature is.
