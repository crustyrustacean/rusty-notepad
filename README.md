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

A native Windows Notepad project with no framework, no wrapper crate, and no
web stack — just Microsoft's [`windows` crate](https://crates.io/crates/windows)
and the Win32 API underneath. It currently opens a window, paints itself
(white paper, black ink), **accepts typed input** (`WM_CHAR` → document
`String`, with Backspace, Enter, and word-wrapping at the window edge), draws
a **File menu** (New / Open / Save / Save As / Exit; Ctrl+S saves, Ctrl+Shift+S
is Save As), and **persists to disk** through the real Open / Save As dialogs
(`win/dialog.rs`), with a UTF-8 / BOM / CRLF
policy in `win/file.rs` and the unsaved-changes triad (Save / Don't save /
Cancel) on New, Open and Exit. The destination is a real Notepad: caret and click-to-place
editing, file dialogs, scroll, DPI awareness, and eventually D2D/DirectWrite
text and an async networking bridge.

It is deliberately a **learning vehicle**: every architectural decision is
commented at the line it shaped, and every new friction point gets a `[PAIN]`
marker at the exact line that caused it.

## Relationship to the boilerplate

Read [`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate)
first — it explains the skeleton this repo stands on, including:

- **Win32 is the floor; all contact goes through `unsafe`.** Everything above
  is safe Rust. In the flagship, this hardens into a module rule: only the
  floor module may name `windows::Win32`, and app logic lives under
  `#![forbid(unsafe_code)]` — turning the architecture into a
  compiler-certified theorem.
- **The `WndProc` airlock** — the one place the floor reaches *up* into your
  code. Reentrancy hazards are converted from silent UB into loud panics
  (`RefCell` at the boundary).
- **The honest [PAIN] list** — every friction point annotated at the line
  that caused it, from feature-gating guesswork to the
  `GetMessageW`-returns-−1-on-error trap. Numbered, and the numbers are
  shared: this repo's fixes cite the same #46 the boilerplate's table
  does, so a lesson learned in either is findable in both.

Lessons flow **app → starter → next app**: this repo's bugs fixed the
boilerplate (Result-returning handlers, the message-loop termination test,
the `state()` helper); the boilerplate's patterns structure this repo
(`WM_NCCREATE` state parking, `AutoBrush` RAII, the safe dispatch split).

## History: the software renderer that wasn't kept

The original version of this project hand-rolled *everything*: a
`CreateDIBSection` pixel backbuffer written byte-by-byte, and a homemade 5×7
bitmap font scaled up 8×. Text rendering meant iterating glyph bitmaps and
clipping pixels by hand.

That was the "handmade" way — genuinely valuable as an exercise (it taught the
lessons the boilerplate absorbed), and philosophically interesting: it was
immediate-mode *thinking* inside retained-mode scheduling. But as a
*foundation* it held the project hostage: every future feature — selection,
scrolling, anything resembling real text editing — would have first required
rebuilding typography, layout, and input by hand.

**Decision:** use GDI, the practical floor. The handmade approach remains
available for *specific surfaces* later (an owner-drawn control, a custom
visualization) without being the whole strategy. Don't be hostage to it.

**Second decision (0.3.0):** the rendering floor moved up to Direct2D +
DirectWrite — GPU-accelerated, shaped text, DPI-aware. GDI remains the
*windowing* floor (messages, update regions — see the repaint-storm bug
below), but no more rendering through it. Same reasoning as the first
decision, one level up: a renderer you own beats a renderer you borrow,
and DWrite's hit-testing is what makes the caret item tractable.

The alignment commit also fixed real bugs the original carried:

- **State race** — the app state used to be parked in `GWLP_USERDATA` *after*
  `CreateWindowExW` returned; messages arriving *during* creation saw null
  state. Parking now happens in `WM_NCCREATE`, the boilerplate pattern.
- **Leaks** — the boxed `AppState`, the DIB, the compatible DC, and the
  bitmap all leaked on close. `WM_DESTROY` now frees the box; brushes are
  RAII-wrapped (`AutoBrush`) and free at scope exit.

## Bugs found since (and what they taught)

- **The selection that wasn't highlighted** — Shift+arrows selected text
  (Copy proved it), but nothing was drawn. `IDWriteTextLayout::HitTestTextRange`
  reports the rectangle count you need by *failing* the sizing call with
  `E_INSUFFICIENT_BUFFER` and writing the count — by design. `?` on that
  call turned the expected failure into "no rectangles." **Lessons:** (1)
  a two-call sizing API's first call returning an error can be the protocol,
  not a failure — read the contract before propagating; (2) "the state is
  right but the screen is blank" is a floor bug, so probe what the renderer
  is *asked to draw*, not what the app state holds.
- **The goal column that wasn't** — Up/Down across a short line lost the
  column: from column 6, Up onto a 2-character line then Up again landed at
  column 2, not 6. Cause: the "remember where I started" value was being
  captured from where the caret *landed* (the end of the short line) instead
  of where it *started*. Found only by tracing (x, y) per move; the unit
  tests passed because they encoded the same wrong contract.
  **Lessons:** (1) a sticky value is captured at the *start* of a run, never
  from its results; (2) tests written from the same mental model as the code
  confirm that model, not the behavior — the probe earned its keep.
- **The catch-all that looked like a constant** — adding `WM_MOUSEWHEEL` to
  the WndProc `match` without importing the constant produced only an
  "unreachable pattern" warning: an unimported name in a pattern position is
  a *binding*, so `WM_MOUSEWHEEL => {...}` matched every message and quietly
  swallowed everything below it. **Lesson:** in a `match` on constants, an
  "unreachable pattern" warning below a new arm means the arm's name is not
  the constant you think it is. Never `#[allow]` it away.
- **The invisible repaint storm (D2D edition)** — after swapping the GDI
  renderer for Direct2D, the app silently repainted ~90x/second forever.
  Symptoms looked unrelated: Help > About "didn't pop up" (its dialog window
  starved behind the self-generated `WM_PAINT` backlog) and the X button
  felt like it needed Ctrl-C (the thread was saturated repainting). Cause:
  **GDI's `BeginPaint`/`EndPaint` validate the Win32 update region as a side
  effect; D2D's `BeginDraw`/`EndDraw` do not.** The new renderer never told
  Windows "this window is clean now," so Windows dutifully kept sending
  `WM_PAINT`. Fixed with an explicit `ValidateRect` after the frame.
  **Lessons:** (1) an HWND app is never "pure D2D" — the windowing floor is
  GDI-shaped and its contracts (update regions!) still bind you; (2) a bug
  in *frequency* shows up as bugs in *latency* elsewhere — diagnose storms
  by counting messages, not by staring at the visible symptom; (3) swapping
  a renderer swaps invisible contracts, not just draw calls.
- **The quit that never was** — clicking X destroyed the window but left the
  process alive (Ctrl-C territory). Regression from the `WM_NCDESTROY`
  refactor: moving the state free also *moved the* `PostQuitMessage(0)` out
  of `WM_DESTROY`, on the wrong belief that `DefWindowProcW` would quit.
  **It never does — only the app posts `WM_QUIT`.** Restored in
  `WM_DESTROY` (runs exactly once; `WM_NCDESTROY` can be preceded by
  reentrant messages, so it's the wrong place for a one-shot quit).
  **Lessons:** (1) `WM_DESTROY` ≠ teardown-by-DefWindowProc; the pump's
  exit is *your* job; (2) refactors move behavior, not just code — diff
  what a handler *did*, not just where it lives.

- **The empty-buffer native crash** — the first launch died ~4 s in with
  `0xC000041D` (STATUS_FATAL_USER_CALLBACK_EXCEPTION) before any keystroke.
  Cause: `DrawTextW` faults inside GDI when handed **zero** UTF-16 units with
  `DT_WORDBREAK` — a notepad's first automatic paint always has an empty
  document. Fixed with `if !wide.is_empty() { DrawTextW(...) }`.
  **Lessons:** (1) floor functions have preconditions they don't check — read
  the Remarks before first use; (2) a *Rust* panic leaves a message and a
  backtrace, a *native* crash leaves nothing — silence from the panic hook is
  itself the diagnosis; (3) when in doubt, bisect by commenting out.
- **The phantom File item** — a duplicate `AppendMenuW(..., MF_STRING, ...,
  w!("File"))` targeting the *dropdown* instead of the menu *bar* put a
  "File" item under Exit (clicking it sent an unmatched command ID, harmlessly
  swallowed by the `_` arm). Found by comparing observed behavior against
  intended structure. Lesson: `AppendMenuW`'s first argument is *which list*;
  the flags say *what kind of item*.

## Architecture

Same three layers as the boilerplate, hardened (as of 0.3.0) into module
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
   git history and the repaint-storm bug report above.)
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

Started on another machine as a hand-rolled software renderer (the initial
commit), realigned with the boilerplate skeleton when the two projects met.
Companion repos: [`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate)
(the starter) and the write-up of the whole session on
[jeff-mitchell.dev](https://jeff-mitchell.dev).
