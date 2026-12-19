# AGENTS.md

How work gets done here, for an agent - human or otherwise - picking the
project up cold. The user-facing README is the picture ("How it's built");
the map of every module is "What is where", below; the
and the rules the e2e harness was built on are in its plan file (see
*What is where*). This file is the one thing neither states: **the order
things happen in.**

It is short because 0.11.0 proved it needs to be. That release went
straight from "the gate is green" to "tagged and published". Nobody
looked at the running app: the harness posts a menu command's id
directly, so it never once opened the File menu, never read the row it
had just added, never pressed its shortcut. A day at the keyboard would
have caught the tidying that shipped one release too late. The gate
says the tree is *sound*; only a person using the app can say it is
*right*.

## The loop

```
      +------------------------------------------------------------+
      |                                                            |
      v                                                            |
   do it  ->  gate it  ->  test it locally  ->  polish it  --+--> release it
                                                         |
      (polish changed code: around again, so the soak      |
       sees the polished build)  <-------------------------+
```

Every change goes around the loop, however small. "It is only a
comment" is how a stale comment ships.

### 1. Do it

- **Go slow. Small edits, small iterations.** One edit, then one
  check - never a batch of patches. When an edit does not apply,
  **look at the file** (`repr` of the line, `git ls-files --eol`)
  instead of guessing at the text again: a miss is information,
  not noise. The rule was learned the hard way - a dozen iterations
  on three one-line edits, each a guess at text that `cargo fmt` had
  re-wrapped and CRLF had re-terminated in between.
- **Before any new feature, review the e2e harness** -
  `tests/e2e.rs` and `tests/support/` - and add scenarios as
  necessary, **before** writing the feature. Ask: which existing
  scenario is closest, which `App` helpers does it use, and what
  would a user *see* that proves this feature? The harness is the
  only thing that looks at the real window; a feature with no
  scenario is a feature nobody has seen. (0.11.0 shipped a menu row
  no scenario ever read.)
- **Branch off `trunk`**, one branch per change, named for the change
  (`save-as`, not `feature/save-as-2`). Trunk is released, never
  landed on directly: a half-finished change there is a half-finished
  release candidate.
- **Test first, and prove the test red.** A test that has never failed
  is a hope. Write it, watch it fail **by name** - the failure message
  says what it was waiting for - then make it pass. For a scenario in
  `tests/e2e.rs`, "red" means against the *previous* binary, before the
  feature exists. Anything a user can see gets a scenario; anything
  pure gets a unit test. The suite is the arbiter at every step - run
  the narrow test after each edit, the whole suite before each commit.
- **Prove the green, too.** Sabotage the implementation - route the
  command to the wrong handler, drop the accelerator, skip the rename -
  and confirm the test that owns that claim fails by name. A test that
  passes under sabotage is measuring nothing (harness rule 9). Put the
  sabotages you ran in the commit message.
- **App first, floor second.** A command is data in `app/command.rs`
  (id, shortcut, menu row), becomes an `Effect` in `app/mod.rs`, and the
  floor (`win/airlock.rs`) only executes it. If the app layer cannot
  *state* the behaviour as a pure function with a unit test, the design
  is not finished. The layering rule: `app` decides, `win` acts, and the
  compiler holds the line (`#![forbid(unsafe_code)]` in `app/`). The short
  form: `app` never names a window, `win` never words a message.
- **The conventions are lints.** `undocumented_unsafe_blocks` and
  `panic_in_result_fn` are errors; `unwrap_used` and `expect_used` are
  warnings the gate makes fatal. Every `unsafe` block says why it is
  sound, at the block. A new `[PAIN] n` gets the next number and is
  written at the exact line that hurt. The numbering is shared with
  `win32-boilerplate`: its README tables #1-#51, this repo's appendix
  (README, "Appendix: [PAIN] points") tables #53-#58, and the comments
  cite them - so take `max(both repos' highest) + 1`, never `+1` from
  what the file you are editing happens to mention. Today that is #59.

### 2. Gate it

```
powershell -File tools/gate.ps1              # fmt, clippy -D warnings, test, release build, e2e
powershell -File tools/gate.ps1 -SkipE2E     # the fast path, mid-change
```

The gate is the **only** definition of "sound": not `cargo build`, not
"the tests passed earlier". Its steps are ordered to fail fast, and
step 4 builds the `target/release` binary that step 5 drives and that
step 3 hands on - so a green gate always leaves a current exe in its
wake. If the desktop is locked the e2e step cannot run (see
*Harness*, below); say so rather than quietly shipping on `-SkipE2E`.

### 3. Test it locally

Two halves. The split is not a formality: each half proves what the
other cannot.

**The agent's half - the real window, read back.** The harness drives
the window from outside the process and may only do what a user could
do to a stranger's window: post messages, read pixels, enumerate
children. It does **not** send synthetic keystrokes or click a menu -
that fights whoever is at the keyboard for the foreground, and a test
that steals focus is a test that gets switched off. So "I added a menu
row / a shortcut" is claimed like this:

- the **menu the window actually carries**, read with
  `GetMenuItemInfoW` and compared to `app::MENU` - id, order, and the
  shortcut hint after the tab;
- the **accelerator table**, read back in-crate with
  `CopyAcceleratorTableW` and checked entry by entry: each command's
  shortcut is in the table exactly once, under that command's own id.
  (Not "the table has N entries" - that passes with every entry
  wrong.)

Both exist: `win::menu_rows` and the scenario `menu_matches_the_data`
in `tests/e2e.rs`, and `every_shortcut_is_in_the_table_under_its_own_id`
in `win/menu.rs`. Extend them rather than adding a parallel check.

Anything a posted message cannot reach is stated as untested, in the
commit and the changelog. The shortcut *firing* on a real keypress is
one of those; the human's half covers it.

**The human's half - the soak.** The maintainer builds and uses it:

```
cargo build --release
copy target\release\rusty-notepad.exe C:\utilities\      # on PATH; the exe runs from anywhere
```

then drives it for a day or two - real editing, real files, the
keyboard shortcuts, the things only a user notices. The agent's job is
to make that easy and then **stop and wait**:

- hand over the exe's path and version, and a short checklist of what
  changed that a keyboard would notice - "Ctrl+S should save without a
  box; Ctrl+Shift+S should open one, pre-filled with the current name";
- list what was *not* tested, so the soak knows where to look;
- do not start the release. The soak is the gate for step 5; a finding
  goes back to step 1 and the loop runs again. Several times is normal.

A release that carries an installer (`tools/gate.ps1 -Installer`) also
gets a hand install/uninstall cycle here - the harness cannot drive an
installer, and that cycle is what found `[PAIN] #57`.

### 4. Polish it

Before a release, everything on the "worth your attention" list is
either **fixed here** or **deferred with a reason, in writing**. Nothing
ships and is mentioned afterwards. The questions to ask, every time:

- Does it *read* the way its neighbours do? A new id, row, or handler
  goes where the pattern puts it, not where there was a gap - ids in
  menu order, Exit last.
- Is anything **spelled twice** that could be **imported once**? The
  palette is read from `app::LIGHT` by the harness, not copied; command
  ids should reach the harness the same way (`Command::id()` is a
  `const fn`), not through a hand-mirrored table that can drift.
- Do the comments still tell the truth? A comment that says "no Save As
  dialog yet" next to a Save As dialog is worse than none.
- README, CHANGELOG, the scenario count, "What is next" below. A reader
  who trusts a doc and finds it stale trusts nothing after.

Polish changes code, so it **goes around the loop again**: gate, then
the soak sees the polished build, not the pre-polish one. This is the
step 0.11.0 skipped, and the reason this file exists.

### 5. Release it

Only from a tree that passed the gate, was soaked, and had its findings
polished - and gated again.

```
# 1. Bump Cargo.toml (major.minor.patch: minor for a user-visible change, patch for a fix).
#    cargo updates Cargo.lock on the next build; commit both.
# 2. CHANGELOG.md: turn "## [Unreleased]" into "## [x.y.z] - YYYY-MM-DD", one line on what
#    the release IS, then the sections. Keep a Changelog format; name commits, not PRs.
# 3. Gate with the installer - this is also what builds the release artifacts:
powershell -File tools/gate.ps1 -Installer
# 4. Commit ("Release x.y.z - <what>"), tag, merge to trunk, push. The pre-push hook
#    runs the gate once more on the way out; let it.
git commit -am "Release x.y.z - <what>"
git tag -a vx.y.z -m "Rusty NotePad x.y.z - the <what> release"
git switch trunk && git merge --ff-only <branch>
git push origin trunk <branch> vx.y.z
# 5. Publish, with both artifacts, as every release since 0.10.0 has:
gh release create vx.y.z --title "Rusty NotePad x.y.z" --verify-tag \
    --notes-file <notes.md> \
    target/release/rusty-notepad-x.y.z.0-setup.exe target/release/rusty-notepad.exe
```

- The release notes are the changelog section plus a **Downloads** block
  and the SmartScreen note (the binaries are not code-signed; say so).
  Model them on `gh release view v<last> --json body --jq .body`.
- The setup.exe's version comes **from the exe's VERSIONINFO**, which
  `build.rs` writes from `Cargo.toml` - so bump first, build second,
  and the three cannot disagree.
- The commit message records the gate's numbers: windowless tests, e2e
  scenarios, binary sizes, and any `RUSTY_REPEAT` run.

## What is where

| Path | What it is |
|---|---|
| `src/app/` | The OS-blind state machine. `#![forbid(unsafe_code)]`. Pure functions: state in, `Effect` out. |
| `src/win/` | The floor. The only tree that names `windows::Win32`. `airlock.rs` is the WndProc seam; `execute` is where an `Effect` becomes a call. |
| `tests/e2e.rs` + `tests/support/` | The harness. `#[ignore]`d; drives `target/release`. One `App` per scenario. |
| `tests/versioninfo.rs` | Windowless. Reads the built exe's VERSIONINFO back (`GetFileVersionInfoW`) - the license and version, as Properties > Details shows them. The pattern for any claim about the binary: read it off the binary. |
| `tools/gate.ps1`, `.githooks/pre-push` | Sound, defined. One script, run by hand and by the hook. |
| `installer/setup.iss` | Inno Setup 7. Needs `-Installer`, and the tool, which the crate does not have. |
| `README.md` | The user-facing picture: features, install, usage, how it's built. The `[PAIN]` appendix is the only development material in it. |
| `CHANGELOG.md` | Keep a Changelog. Versions follow the tag. |
| `.plans/` | Session plans, untracked (`.gitignore`) - so nothing in the tracked docs may be the only pointer to them. `.plans/rust-harness/plan.md` is the harness's full design, 13 numbered rules; the six that a change trips over are in *Harness, in one screen*, below, and that section is the tracked home. |

## Harness, in one screen

The rules a change is most likely to trip over - only these; this is
not a description of the harness (the README has that) and not its
history (the plan has that). When a new scenario teaches a rule, it
goes here, in one line, and nowhere else twice.

- **A desktop is required.** The e2e suite needs a visible, **unlocked**
  desktop - a locked one composites nothing, and every pixel check reads
  black. If a capture looks wrong, look at the desktop before the code.
- **Wait for a condition, never for time.** `wait_for(what, timeout,
  predicate)`, and the failure names what it was waiting for. The only
  sleeps allowed are the ones that are *about* time.
- **A fence proves "the handler ran", not "nothing followed".** `sync()`
  returns from inside a MessageBox's loop. A negative ("no dialog
  appeared") needs time, and the sleep says why it is there.
- **Nothing outlivives the scenario.** `App`, `Second`, `Scratch` all
  kill or delete on drop. A stray app holds the single-instance mutex
  and fails every scenario after it.
- **A timing-shaped claim is N of N, written down.**
  `RUSTY_REPEAT=10 cargo test --test e2e -- --ignored`. "It passed a
  few times" is not a claim.
- **Run against the current binary.** The harness drives
  `target/release`; a restored `src/` beside a stale exe is a sabotage
  still running. Gate it, or `cargo build --release`, first.

## What is next

The README's "Not yet" line is the user-facing version; this is the
working one. In the order the need will be felt:

- **Undo/redo.** The next editing primitive; every caret move already
  goes through one `move_caret(to, extend)`, which is where the history
  hook goes.
- **A scrollbar control, and horizontal scroll** (nothing to scroll
  horizontally until text stops wrapping).
- **An HTTP fetcher** — the server-knowledge bridge: an async runtime,
  an event bridge over the message pump, the UI thread never blocking.
  The smallest app that demonstrates the whole circle.
- **Backport the Rust harness to `win32-boilerplate`.** Owed since the
  harness plan's rule 6; its `tests/smoke.rs` is a network test, not
  the window harness. A session of its own.

## For an AI agent, specifically

- **Do not push without being asked.** The pre-push hook runs the gate,
  which is slow and takes the desktop; pushing is the human's call.
  Commit locally and say so. `--no-verify` is not yours to use.
- **Do not release.** Steps up to and including the hand-over in
  *test it locally* are yours; the soak, the call to release, the tag,
  and `gh release` are the human's, unless they say otherwise in as many
  words.
- **CRLF.** The repo is checked out with `core.autocrlf=true`; the
  working tree is CRLF and git stores LF. Edit through tools that
  preserve this (`cargo fmt` does). A "LF will be replaced by CRLF"
  warning on a file you just wrote is git telling you it will normalise
  it - harmless, but check `git diff --stat` shows only the lines you
  meant.
- **Windows paths in scripts.** A heredoc is not a place for a path -
  `\t` in `"C:\target"` is a tab. Use raw strings, or build paths from
  parts (`[PAIN] #58`).
- **Say what you did not test.** The honest report ends with the list
  of claims a posted message could not make.
