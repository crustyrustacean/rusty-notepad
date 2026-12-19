# rusty-notepad

The **flagship learning vehicle** — a Notepad built on native Win32 in Rust,
growing on the skeleton laid down by
[`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate).

The boilerplate is the maintained starter: minimal, periodically revisited,
never allowed to grow into a framework. This repo is where actual app
development happens. The two share patterns, [PAIN] numbering, and commentary —
**when one learns, the other is updated.**

```
cargo run --release     # opens a window; click it to focus; type; File menu saves/loads
powershell -File tools/gate.ps1   # the gate: fmt, clippy, test, build, e2e
                                  # (the pre-push hook runs it; -SkipE2E for the fast path)
```

---

## Installing

**As a user:** download `rusty-notepad-<version>-setup.exe` from the
[releases](https://github.com/crustyrustacean/rusty-notepad/releases) page
and run it. Per-user - no admin, no UAC - into `%LocalAppData%\Programs`.
It appears in Add/Remove Programs and the Start menu, offers itself under
"Open with" for `.txt` files (without taking over the default), and
uninstalls without leaving a key behind. The bare `rusty-notepad.exe` is
also attached, for people who want a file, not an installer.

**Expect SmartScreen on first run.** The binaries are not code-signed -
a certificate is the one thing money buys, and a hobby project does not
have one. "Windows protected your PC" > *More info* > *Run anyway* is
the honest path; the README saying so is the alternative to a cert.

**To build the installer:** [Inno Setup 7](https://jrsoftware.org/isinfo.php)
(free for non-commercial use; a per-user install is fine), then
`powershell -File tools/gate.ps1 -Installer`, or `iscc installer\setup.iss`
on its own. The script reads the version **from the exe's own
VERSIONINFO** - which `build.rs` generates from `Cargo.toml` - so the
installer cannot disagree with the binary inside it. The install and
uninstall cycle is a hand check (the harness cannot drive an installer);
`installer/setup.iss`'s comments record the one thing it caught.

## What this is

A native Windows Notepad in Rust with no framework, no wrapper crate and
no web stack — just Microsoft's [`windows` crate](https://crates.io/crates/windows)
and the Win32 API underneath. It is a real editor: a caret you can click
into the middle of text, selection with Shift, drag and double-click,
Cut / Copy / Paste / Paste Clean, scroll, a status bar, light / dark /
High Contrast palettes that follow the system live, Open and Save As
through the real dialogs, a UTF-8 / BOM / CRLF file policy, and the
Save / Don't save / Cancel question on New, Open and Exit. One instance
at a time; a second launch hands its file to the first. Rendering is
Direct2D + DirectWrite. `src/win/` is the only tree that may name `windows::Win32`;
the whole `app` tree is `#![forbid(unsafe_code)]`, so the architecture is a
compiler-checked fact rather than a convention.

It is deliberately a **learning vehicle**: every architectural decision is
commented at the line it shaped, and every new friction point gets a `[PAIN]`
marker at the exact line that caused it. The next thing on the list is an
HTTP fetcher - an async runtime bridged over the message pump.

## Bugs found since (and what they taught)

The seven that changed how the code is written, one line each. The
narrative is in the commit that fixed it; the lesson is in the comment
at the line it shaped.

- **Selection not drawn** (`d2d.rs`): `HitTestTextRange` *reports* the
  rectangle count by failing the sizing call with `E_INSUFFICIENT_BUFFER`
  - by design; `?` turned the protocol into "no rectangles". A sizing
  call's error can be the answer.
- **The goal column that wasn't** (`edit.rs`): the sticky value was
  captured from where the caret *landed*, not where it *started*. Tests
  written from the code's mental model confirm the model, not the
  behaviour.
- **The catch-all that looked like a constant**: an unimported name in a
  `match` pattern is a *binding*, so `WM_MOUSEWHEEL =>` swallowed every
  message and only warned "unreachable pattern". Never `#[allow]` that
  warning.
- **The invisible repaint storm** ([PAIN] #12): `BeginPaint` validates the
  update region as a side effect; `BeginDraw` does not. ~90 paints/second
  showed up as a "stuck" About box. Count messages, not symptoms.
- **The quit that never was**: `DefWindowProcW` never posts `WM_QUIT`;
  the refactor that moved the state free moved `PostQuitMessage` out of
  `WM_DESTROY` with it. Refactors move behaviour, not just code.
- **The empty-buffer crash** (`0xC000041D`): `DrawTextW` faults on zero
  UTF-16 units with `DT_WORDBREAK` - and a notepad's first paint is
  always empty. Read the Remarks before first use.
- **The phantom File item**: `AppendMenuW`'s first argument is *which
  list*; a "File" row under Exit was targeting the dropdown, not the bar.

## [PAIN] points minted here

`[PAIN] #n` marks a Win32 or tooling surprise at the exact line it
caused, and the numbers are shared with
[`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate),
whose README holds the table for **#1-#51**. The ones this repo minted
after that, in its own words:

| # | The surprise | Where |
|---|---|---|
| 53 | `PrintWindow` is filed under `Storage::Xps` in the `windows` crate - the SDK's header grouping, not Win32's - and needs the `Win32_Storage_Xps` feature. A user32 call about windows. | `tests/support/win.rs` |
| 54 | The file-name Edit of the Explorer-style file dialog is id `0x3E9`, not the documented `0x480` the old-style dialog uses. Found by enumerating the children. | `tests/support/win.rs` |
| 55 | "no dialog appeared" cannot be fenced: a handler that opens a `MessageBox` pumps messages, so `sync()` returns from *inside* the box. A negative needs time - the harness's one sleep that is about time. | `tests/e2e.rs` |
| 56 | Without a `VERSIONINFO` resource the exe is anonymous to Explorer, Add/Remove Programs and the installer alike. `build.rs` generates it from `Cargo.toml` so the version cannot drift. | `build.rs` |
| 57 | `uninsdeletekey` deletes the KEY it is on and nothing above; on `\shell\open\command` it left an empty `shell\open` tree. Found by the install/uninstall hand check - no compile does. | `installer/setup.iss` |
| 58 | A heredoc is not a place for a path: `"\target"` arrived as TAB + `arget`, `"\release"` as CR + `elease`. Write such files from a raw string, or line-addressed as bytes. | `installer/setup.iss` |

**#52 has no entry.** It was minted in the PowerShell harness that the
Rust one replaced, and nothing cites it now; the number is kept so the
rest stay findable by their commit messages. The next one is **#59**.

## Architecture

Same three layers as the boilerplate, hardened into module
boundaries the compiler enforces:

```
src/
├── lib.rs          — module map: `app` is the OS-blind state machine;
│                     `win` is the only tree allowed to name windows::Win32
├── app/            — the app layer, #![forbid(unsafe_code)]
│   ├── mod.rs        — AppState, Effect, command dispatch, file results;
│   │                 re-exports the rest, so callers say `app::Name`
│   ├── command.rs    — Command ids and shortcuts, the declarative MENU
│   ├── edit.rs       — typing, deleting, pasting, caret and selection moves
│   ├── clean.rs      — clean paste: the text rules
│   ├── view.rs       — scrolling, revealing the caret, status bar text
│   ├── notice.rs     — every message the user reads: Incident -> Notice
│   ├── consent.rs    — the unsaved-changes question and its answer
│   ├── theme.rs      — the palettes, and the choice between them
│   └── testing.rs    — fixtures the app's tests share (test builds only)
├── bin/main.rs     — the bootstrap: the launch path off argv, win::run
└── win/            — the floor: the only tree that names windows::Win32
    ├── mod.rs        — run(): claim the instance, DPI, class, window,
    │                 menu, pump. The sequence, nothing else.
    ├── airlock.rs    — the WndProc boundary + Effect execution: the one
    │                 place a message becomes an app handler call and an
    │                 Effect becomes a Win32 call
    ├── d2d.rs        — the D2D/DirectWrite renderer: layout, paint,
    │                 selection rects, caret geometry, hit-testing
    ├── menu.rs       — the menu bar and accelerator table, from app::Command
    ├── clipboard.rs  — the only code that opens the clipboard: text in,
    │                 text out, plain-text format only
    ├── file.rs       — the only code that touches the file system: UTF-8 /
    │                 BOM / CRLF policy, read and write
    ├── dialog.rs     — Open / Save As (GetOpenFileNameW / GetSaveFileNameW)
    ├── message.rs    — message boxes: the floor's half of errors
    ├── theme.rs      — the palette probes (registry, SPI_GETHIGHCONTRAST,
    │                 GetSysColor) and the window's dark-mode chrome
    ├── instance.rs   — single instance: the named mutex, WM_COPYDATA handoff
    └── icon.rs       — the application icon: the resource ID and its load

build.rs + res/app.rc + assets/   — the icon, as a resource compiled into
                                    the exe by rc.exe (Windows SDK); and the
                                    VERSIONINFO, generated from Cargo.toml so
                                    FileVersion cannot drift from the package
installer/setup.iss               — the Inno Setup script: per-user install,
                                    Start menu, Open-with for .txt, clean uninstall
tests/e2e.rs + tests/support/     — the e2e harness: drives the REAL window
                                    (typed input, dialogs, pixels, the
                                    clipboard, theme, single instance) as a
                                    `cargo test`; `#[ignore]`d - it needs a
                                    desktop - so the gate runs `--ignored`
tools/gate.ps1                    — fmt, clippy, test, build, e2e: the
                                    one command that says "this may leave"
```

**A sub-system is two halves.** Every row in `win/` above that is not
`mod.rs` or `airlock.rs` is one half of a sub-system; the other half is in
`app/`, and they meet on plain, owned data. The rule: *the app decides,
the floor reports.* Theme is the model - `app/theme.rs` owns the palettes and
`theme_for`; `win/theme.rs` probes the registry and hands back a
`ThemeChoice` struct, and could not name a colour policy if it wanted to.
Instance: `decode_copydata` (what the bytes say) is pure and tested in the
airlock; `instance.rs` (the mutex, the `SendMessageW`) is the Win32 half.
Files, errors, clipboard: the same cut. **To add a sub-system, add both
halves and name the data they meet on** - and the first line of the new
`win/` file says `SUB-SYSTEM: ...` and lists its public API in full, as the
others do. The app half lands in `cargo test`; the floor half lands in the
e2e harness (`tests/e2e.rs`).

1. **The windowing floor** (`src/win/`) — `windows::Win32::*`, raw and
   `unsafe`, C rules. The only tree allowed to name it. This floor is GDI-
   shaped (messages, update regions) and no HWND app escapes it.
2. **The rendering floor** (`win/d2d.rs`) — **declared as Direct2D +
   DirectWrite: the lowest level this project goes to put pixels on screen.**
   Below it sits D3D/DirectComposition; above it sit WinUI/DirectComposition
   visuals — both deliberately out of scope. (The simple
   `ID2D1HwndRenderTarget` path is the chosen D2D level; a
   `ID2D1DeviceContext` + DirectComposition upgrade would be visiting the
   floor beneath this floor, and only a [PAIN] would justify it.)
3. **The app** (`src/app/`) — document state, view state, and the reactions to
   OS events, in safe Rust under `#![forbid(unsafe_code)]`: the OS is
   unreachable from it, so the state machine runs in `cargo test` with no
   window attached.

State discipline (the part I keep front of mind): the window is a *pure
function of* `AppState`. Handlers mutate state and invalidate; `WM_PAINT`
renders from state and nothing else; no handler ever draws in response to
input. The three kinds of state stay separated — what the app is *about*
(document), how you're *looking* at it (view), and what the OS owns
(platform).

**The app decides; the floor acts.** Handlers in `app/` return `Effect`s —
intentions (`Changed`, `ConfirmDiscard`, `CopyToClipboard`, `Quit`, …) — and
the floor's airlock executes them as Win32 calls. The clipboard follows the
same rule: `app/` decides *what* text to copy and what to do with pasted
text; `win/clipboard.rs` is the only code that opens it, and handlers take
and return `String`s, never a `HANDLE`. Supporting invariant: **owned data crosses every
boundary**. No reference derived from the raw state pointer survives a call
that can reenter (`MessageBoxW` pumps messages), which converts the classic
reentrancy hazard into a shape the borrow checker can see. State parks at
`WM_NCCREATE` and frees at `WM_NCDESTROY` — the true last message — with
`GWLP_USERDATA` nulled after the free, so a stray late message finds null,
not freed memory.

## The e2e harness

`tests/e2e.rs` drives the **real window**: it launches the release exe,
types, posts menu commands and keys, answers message boxes and the real
`GetSaveFileNameW`, drags selections, reads the clipboard, captures the
client area pixel by pixel, flips the registry and watches the palette
follow, and launches second instances to prove the single-instance
handoff. 13 scenarios, each one **red-tested**: the app was sabotaged
once per claim, the scenario failed by name, and the app was restored.

Three things a reader needs to know:

- **It needs a desktop, so it is `#[ignore]`d.** `cargo test` runs the
  179 windowless tests; the gate runs the e2e suite with
  `cargo test --test e2e -- --ignored`. A **locked** desktop composites
  nothing: every pixel check reads black. If a capture looks wrong,
  look at the desktop before the code.
- **It waits for conditions, never for time.** One primitive,
  `wait_for(what, timeout, predicate)`, and a failure names what it was
  waiting for: `timed out after 5s waiting for the file to be written`.
  The only sleeps left are about time itself (caret blink, a negative
  assertion after a fence).
- **A timing claim is N of N, written down.** `RUSTY_REPEAT=10 cargo
  test --test e2e -- --ignored` runs every scenario ten times and
  reports each attempt. The measurement at the switch: **110/110
  quiet, 110/110 with the CPU pinned at 100%** - where the PowerShell
  harness it replaces lost 2 of 3 at idle.

The plumbing is in `tests/support/` (`App`, `win`, `theme`), and the
design, with every lesson as a numbered rule, is in the plan file the
harness was built from.

## Roadmap

In the order the need will be felt (✓ = shipped):

0. ✓ **Window, pump, WndProc, paint** — the skeleton (aligned with the boilerplate).
1. ✓ **Typed input** — `WM_CHAR` into a document `String`, repaint on change.
2. ✓ **Menus + commands** — `CreateMenu`/`AppendMenuW`/`SetMenu`; `WM_COMMAND`
   dispatch by chosen command IDs; `std::fs` New/Open/Save/Save As/Exit.
3. ✓ **Title-bar honesty** — filename + dirty flag (`*`) in the title, Exit
   prompts before discarding changes.
4. ✓ **Real file dialogs** — `GetOpenFileNameW`/`GetSaveFileNameW`
   (`win/dialog.rs`); the fixed `rusty-notes.txt` path is gone.
5. ✓ **The caret** — click to place, arrows to move, insert into the middle of
   text. Where editing gets genuinely hard. Built on DirectWrite's
   `IDWriteTextLayout`: `HitTestPoint` (click -> index) and
   `HitTestTextPosition` (index -> point) are the two primitives; all index
   math, the goal column, and reveal-caret are pure and tested in `app/`.
   `caret` is a **char index**; UTF-16 and byte conversions happen only at
   the boundaries. Surrogate pairs (emoji) are recombined from consecutive
   `WM_CHAR`s and treated as one character throughout.
6. ✓ **DPI awareness** — per-monitor v2, declared at startup with
   `SetProcessDpiAwarenessContext` rather than a manifest, so it lives in
   source (the boilerplate's choice too). The window is sized in DIPs and
   scaled once its DPI is known; `WM_DPICHANGED` rebuilds the target. The
   e2e harness is DPI-aware as well and runs on a 125% desktop, which is
   how the original "process is DPI-unaware" bug was caught ([PAIN] #29).
   Verified at a single scale: the cross-monitor *transition* (a window
   dragged from a 100% display to a 150% one) has not been exercised -
   one monitor here - so `WM_DPICHANGED` is correct by reading, not by
   observation. If you have two, that's the check to run.
7. ✓ **D2D/DirectWrite** — GPU-accelerated paint, real font shaping,
   replacing the GDI arm. Also **declared the rendering floor**: no lower
   than D2D/DWrite for pixels. (GDI renderer deleted; the lesson lives in
   git history.)
8. ✓ **Scroll** — minimal vertical scroll shipped with the caret: reveal-caret
   (the view follows the caret to the edges), mouse wheel at three lines per
   notch, clamped to the document. Still to do: a scrollbar control, and
   horizontal scroll (text wraps, so there is nothing to scroll yet).
9. ✓ **Selection + clipboard** — a selection is an *anchor* beside the
   caret (no selection is `anchor == caret`), and every caret move goes
   through one `move_caret(to, extend)` so no handler can forget to collapse
   or extend. Shift+arrows, click, drag (with `SetCapture`), double-click a
   word. Cut/Copy/Paste/Select All by menu or Ctrl+X/C/V/A; shortcuts are an
   accelerator table built from the same `app::Command` data as the menu.
   Paste asks for `CF_UNICODETEXT` only, so formatting never leaves the
   source app; **Paste Clean** (Ctrl+Shift+V) additionally runs the pure,
   per-rule-tested `clean_text` (line endings, control and invisible
   characters, exotic spaces, curly quotes, trailing spaces, blank-line
   runs). Next in this area: undo/redo.
10. ✓ **The shell, aligned with the boilerplate (0.7.0)** — real Open / Save
   As dialogs and a UTF-8 / BOM / CRLF file policy (`win/dialog.rs`,
   `win/file.rs`); the Save / Don't save / Cancel triad on New, Open and
   Exit, through one gate; typed errors (`Incident`); the palette following
   the user's light / dark / High Contrast setting, live (`win/theme.rs`,
   `WM_SETTINGCHANGE`); a status bar (Ln/Col, size, scale); single instance
   with "Open with" from Explorer over `WM_COPYDATA` (`win/instance.rs`);
   owned menu and accelerator handles (`AutoMenu`). The e2e harness
   (`tests/e2e.rs`) drives the real window: 13 scenarios, pixels included,
   each red-tested against a sabotaged app.
   **The gate** (`tools/gate.ps1`): fmt, clippy with `-D warnings`,
   test, release build, the harness - one command, run by
   `.githooks/pre-push` on every push, so nothing leaves the machine
   until it passes. Enable per clone: `git config core.hooksPath .githooks`.
11. **An HTTP fetcher** — the server-knowledge bridge: async runtime, event
   bridge over the message pump, UI thread never blocks. The smallest app that
   demonstrates the whole circle.

## Provenance

The first commit was a hand-rolled software renderer - a `CreateDIBSection`
backbuffer written byte by byte, a 5×7 bitmap font scaled 8×. It taught
what it had to and was let go for GDI, then Direct2D; the decisions and the
bugs they fixed are in `git log`, and the lessons in the shared table.

Grown on the skeleton of
[`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate),
the maintained starter this repo is the flagship of. The two share
`[PAIN]` numbering and commentary: when one learns, the other is updated,
and lessons flow app → starter → next app (this repo's bugs fixed the
boilerplate's handlers; its patterns structure this repo's floor). Read
its README for the skeleton - the `WndProc` airlock, the state-parking
conventions, `[PAIN]` #1-#51. The write-up of the whole session is on
[jeff-mitchell.dev](https://jeff-mitchell.dev).
