# Changelog

Notable changes to rusty-notepad. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
the tag. The full story of each change is in the commit it names, and the
Win32 surprises have numbers in `win32-boilerplate`'s README ([PAIN] n).

## [0.15.0] - 2027-01-01

Native font selection, a line-number gutter, and fresh file defaults for new documents.

### Added

- **Line-number gutter (`View > Line Numbers`)** (#20). Displays 1-based
  line numbers on the left of the editor (enabled by default, including
  on a fresh document), leaves wrapped continuation rows blank, widens
  automatically at 100/1000+ lines, clips above the status bar, and
  follows Light, Dark, and High Contrast themes.
- **`Format > Font...`**. Opens the native Windows Font dialog
  (`ChooseFontW`) pre-filled with the active font (`Consolas`, 12 pt by
  default) and updates DirectWrite's text and line-number gutter formats,
  re-measuring the gutter width and tab stops. Survives `File > New` and
  `File > Open`. Also updates the top-level menu mnemonic to `F&ormat`
  so `Alt+F` opens `File` without colliding.

### Fixed

- **`File > New` resets file layout** (#7). `WindowBundle::reset_document`
  now resets `file_layout` back to `Layout::NEW` (CRLF, no BOM) so a new
  document created after opening a UTF-8 BOM or LF file does not inherit
  the previous file's BOM or line endings when saved.

### Verification

- The automated gate checks menu wiring and rendered results, not real
  keyboard shortcuts, physical menu clicks, or install/uninstall.

## [0.14.0] - 2026-12-24

Undo, Redo and editing improvements: step through edits with Ctrl+Z and
Ctrl+Y, and align indented text at four-column tab stops.

### Added

- **Edit > Undo (Ctrl+Z) and Redo (Ctrl+Y)** (`1d7ef38`). Consecutive
  typing is a single step. Cut, Paste, Paste Clean, Delete and Backspace are
  individual steps. Undo restores the caret and selection. Save and Save
  As mark the clean step without clearing history; New and Open start
  fresh. The editor retains changed text rather than document snapshots.

### Changed

- **A handler answers with `Effects`, a list** (`68f11b0`). A handler
  returned one `Effect` and the floor threaded a `(effect, title)` tuple
  through eleven call sites, one of which forgot the title (#4's bug
  class). `Effect::Nothing` is gone - "do nothing" is the empty list -
  so every variant is a thing the floor does, and a handler that wants
  a repaint and some work says both. `act(hwnd, effects)` executes the
  list and then refreshes the title from the state, unconditionally;
  `decide(hwnd, ask)` is the ask-then-act shape for an arm with no
  state of its own. Cut is the first handler that needed two effects:
  clipboard first, then the state change.
- **The drag belongs to the app** (`74a40f2`). A left-button drag kept
  its state on the floor - a `selecting` flag on `WindowBundle`, with
  `SetCapture`/`ReleaseCapture` called inline from three message arms -
  so the app never knew a drag was happening. `AppState.dragging` is app
  state now; `Effect::Capture(bool)` is the app asking for the capture;
  `WM_LBUTTONUP` and `WM_CAPTURECHANGED` hand the app
  `handle_drag_end` / `handle_capture_lost`, and the release goes
  through the effect. The floor holds no drag state. Covered by five
  unit tests and the `selection_drag_lifecycle` e2e scenario, which
  proves a move after the release does not extend the selection.
- **The file dialog's types are the app's data** (`266251c`).
  `dialog.rs` named the file types itself - a hand-built
  `"Text files\0*.txt\0All files\0*.*\0\0"` buffer and a literal
  `w!("txt")`. `FileFilter`, `FILE_FILTERS` and `DEFAULT_EXT` live in
  `app` beside `MENU`; the floor's `encode_filters` walks them and names
  no extension anywhere. The dialog's input is byte-for-byte what it
  was (`notepads_filters_encode_to_the_documented_string`), so the Open
  and Save boxes look exactly as before.
- **UTF-16 is decoded at the door** (`f23e31a`). The app received
  WM_CHAR's raw code units and paired surrogate halves itself, with a
  `pending_surrogate` parked in `AppState` that `reset()` had to clear.
  The pairing is a fact about encoding, so it is the floor's:
  `WindowBundle.pending_surrogate` and `decode_char` in `airlock.rs`,
  and the app's text input is one `char`. `decode_char` filters only
  surrogates - `\r` as newline and `\u{8}` as Backspace stay
  `handle_char`'s decision. `WindowBundle::reset_document` clears the
  document and the parked half together for File > New. The app's
  `handle_code_unit` is gone.
- **Comments describe the code, not the road to it** (`bae9731`), and
  the migration-only `impl From<Effect> for Effects` is removed.

### Fixed

- **Four-column tab stops** (`b50e931`). Tabs now align to the next
  multiple of four columns instead of DirectWrite's default 64 DIPs
  (about 7.3 columns). The renderer measures the font rather than
  guessing a width. Files retain real tab characters.
- **Clipboard test reliability** (`d18f15d`). The harness retries a busy
  clipboard instead of failing when Copy is still writing to it.

### Manual testing

- The maintainer tested Undo and Redo with the keyboard, menus and
  emoji, then verified tab-indented edits, selection restoration and
  saving and reopening files on the combined build.
- Still unverified: dragging beyond the window edge under mouse capture
  and text composition with an IME. Posted messages bypass real input.

## [0.13.0] - 2026-12-20

The CLI window-size and high-priority bug-fix release: optional
`--width`/`--height` startup flags, plus fixes for all four High
findings from the codebase audit (plain Paste CRLF corruption, Paste
reentrancy, theme-flip title wipe, and drag-selection negative
coordinates).

### Added

- **Optional CLI window-size flags (`--width`, `--height`)** (`26b92fc`)
  via a pure, unit-tested `app::Config::from_args` parser
  (`src/app/config.rs`). Both `--width 1000` and `--width=1000` forms
  are accepted alongside an optional positional file path in any order;
  `--` ends flag parsing so filenames starting with `-` can be opened.
  Positive values clamp to safe bounds (`200..=10000` × `150..=10000`
  DIPs); invalid or non-positive values fall back to defaults
  (`800×500`). Covered by 10 unit tests and the
  `cli_window_size_and_file` e2e scenario.

### Fixed

- **Plain Paste (`Ctrl+V`) normalizes CRLF and lone CR to LF**
  (`ab5cc91`, #3). `handle_paste(..., clean: false)` previously inserted
  Windows `\r\n` verbatim into `AppState::document`, violating the
  in-memory LF invariant so saving wrote `\r\r\n` and caret navigation
  stepped inside CRLF pairs. Covered by
  `paste_normalises_crlf_and_lone_cr_to_lf` (unit) and
  `paste_crlf_saves_cleanly` (e2e).
- **Paste reads the clipboard borrow-free via `Effect::Paste`**
  (`05cf0a9`, #2). `WM_COMMAND` previously called `clipboard::get_text`
  inside `with_bundle`, holding `&mut WindowBundle` across a call that
  can re-enter `wndproc`. `Command::Paste` and `Command::PasteClean` now
  return `Effect::Paste { clean }`, `dispatch_command` is removed, and
  `execute` reads the clipboard before fetching a fresh `bundle(hwnd)`.
- **System theme change preserves the window title** (`65aab9b`, #4).
  `WM_SETTINGCHANGE` previously passed `""` to `execute(hwnd, effect,
  "")`, blanking the title bar on a live light/dark or High Contrast
  flip. Covered by `theme_follows_system` (e2e).
- **Drag-selection sign-extends negative mouse coordinates**
  (`9dbaae2`, #5). `client_dips` previously zero-extended 16-bit
  coordinates (`as u16 as i32`), turning `-20` into `65516` under
  `SetCapture` so dragging past the left or top edge snapped selection to
  the far end. Extracted `mouse_px(lparam)` (`as u16 as i16 as i32`),
  covered by `mouse_px_sign_extends_negative_coordinates` (unit) and
  `selection_highlight` (e2e).

## [0.12.0] - 2026-12-19

The first release through the full loop (`AGENTS.md`): done, gated,
read back from the real window, polished, soaked. The user-facing
change is one key and a license; the rest is the harness learning to
look at what it had been posting past.

### Added

- **Ctrl+S saves** (`09e8ab3`). Save was the one file command without a
  key; Ctrl+Shift+S stays Save As. The keystroke itself is not
  harness-testable (the harness posts messages, it does not press keys)
  and was checked by hand in the soak.

### Changed

- **Command ids follow menu order, so Exit is last** (`cbfc272`). Save As
  had taken 104 because Exit already had 103, and the File menu read
  100, 101, 102, 104, 103. Now Save As is 103 and Exit 104. Reading the
  menu back found Edit in the same shape, long-standing: Paste Clean 204
  before Select All 203. Select All is now 205. Nothing in the app keys
  on the numbers; a script that posts `WM_COMMAND` ids (as the retired
  `smoke.ps1` did) should take them from `Command::id()`.
- **The harness imports command ids** (`Command::id()`) instead of
  mirroring them by hand. The mirrored table cited a contract test that
  did not exist and had About's id wrong since it was written.
- **The harness reads the menu back** (`menu_matches_the_data`): every
  top-level menu, every row's id, label, separator and shortcut hint,
  compared to `app::MENU` - plus the rule the data cannot state about
  itself, that ids ascend with position. The accelerator table is read
  back in-crate entry by entry (`CopyAcceleratorTableW`), and every
  shortcut is pinned to its intended keys as a literal, because the
  e2e comparison alone passed a sabotage that took Shift off Paste
  Clean.
- **`AGENTS.md`**: the loop a change goes around - do it, gate it, test
  it locally (the agent reads the window back; the human soaks it),
  polish it, release it - and the rules an agent follows on the way.
- **The README is a README** (`810bfd9`, `b846099`): features, install,
  usage, how it's built, contributing, license. The development history
  left it - the bug narratives are in the commits and the comments at
  the lines they shaped; the roadmap's live half is `AGENTS.md`'s "What
  is next"; the `[PAIN]` points this repo minted are an appendix.

### Added

- **MPL-2.0** (`fcce63e`). Mozilla's text as `LICENSE`; the Exhibit A
  notice as the first lines of every source file; `license` in
  `Cargo.toml`; and the exe and the installer carry it in their
  version resources, so Properties > Details says who owns the file and
  under what terms. Read back off the built binary by a windowless test
  (`tests/versioninfo.rs`) - the first test lived in `build.rs`, where
  `cargo test` never runs it.

## [0.11.0] - 2026-12-19

The Save As release. A named document can finally be written
somewhere else.

### Added

- **File > Save As** (Ctrl+Shift+S). Until now a NAMED document had no
  way to be written anywhere but its own path: Save wrote silently, and
  the Save As dialog only ever appeared for an untitled document. Save As
  puts the real `GetSaveFileNameW` up EVERY time, pre-filled with the
  current name; on OK the document becomes the new file - the title
  follows, and the next plain Save goes there. A failed Save As keeps
  the old name and the dirty flag. On the app side it is
  `Command::FileSaveAs` (id 104) -> `Effect::SaveDocumentAs` ->
  `handle_save_as_done`; the floor's arm is `save_file_as` in
  `win/airlock.rs`. Written red-first: an e2e scenario drives the real
  dialog on an already-named document and asserts the title follows
  (`save_as_renames`), and was verified to fail by name under three
  sabotages (dialog skipped, rename skipped, accelerator dropped).

## [0.10.0] - 2026-12-19

The installer release. Rusty NotePad installs like any Windows app -
Add/Remove Programs, Start menu, "Open with" for `.txt`, a clean
uninstall - and the exe knows its own name and version.

### Added

- **An installer: `installer/setup.iss`** (Inno Setup 7). Per-user, no
  UAC, into `%LocalAppData%\Programs`. Appears in Add/Remove Programs
  with its icon, puts a shortcut in Start, registers an "Open with"
  ProgID for `.txt` (offered, never forced - Windows guards the default
  per user), and uninstalls without leaving a key. The version is read
  **from the exe's own VERSIONINFO** by the preprocessor, so the installer
  cannot disagree with the binary inside it. `tools/gate.ps1 -Installer`
  compiles it; the install/uninstall cycle is a hand check, which found
  `[PAIN] #57`: `uninsdeletekey` deletes the key it is on and nothing
  above, so the flag belongs on the ProgID root, not `\command`.
- **A VERSIONINFO resource, generated from Cargo.toml** (`9dd920a`).
  The exe was anonymous - empty FileVersion, ProductName, CompanyName -
  which Windows reads for the file's Properties, Task Manager, and Add/
  Remove Programs. `build.rs` writes `OUT_DIR/version.rc` from
  `CARGO_PKG_VERSION`; the two cannot drift. `[PAIN] #56`.
- **The release carries both artifacts**: the `-setup.exe` and the bare
  `.exe`.

### Notes

- Inno Setup 7 is **free for non-commercial use** (v6 was free for
  everything). Fine for this project; recorded so it is a known choice.
- The binaries are **not code-signed**; SmartScreen will say so. The
  README's "Installing" section says what to expect.

## [0.9.1] - 2026-12-18

A polish release: the e2e harness reads the way it runs. No change to
the app - the binary is 0.9.0's - and no change to what the harness
checks; five commits that change what the next reader has to hold in
their head.

### Changed

- **The first scenario reads like the others** (`70e0c7b`).
  `launch_and_title` was written before the helpers existed and never
  went back: a hand-rolled dialog lookup, `IDNO` as a magic `7`,
  `support::win::` four times against the file's own import.
- **The palette is imported, not spelled** (`a655062`). The crate has a
  `lib.rs`, so the harness imports `app::LIGHT` and `app::DARK` - the
  pixel checks had been copying their values by hand, and now cannot
  drift. `App::palette()` / `require_palette()`.
- **The pixel vocabulary lives on `Bitmap`** (`c00cfe6`):
  `count_foreign` beside `count_ink`, `win::near`, and two free
  helpers gone.
- **`Scratch`: a %TEMP% directory per scenario, removed by `Drop`**
  (`69e2900`). Verified on the failure path - a sabotaged run leaves
  nothing behind.
- The harness's header names the support modules and the
  unlocked-desktop rule (`2e05517`).

## [0.9.0] - 2026-12-18

The harness release. The PowerShell smoke harness is gone; in its place
a Rust e2e suite that drives the real window as a `cargo test` - every
scenario red-tested against a sabotaged app, and measured N-of-N under
load rather than "it passed a few times". `app.rs` was split into
modules along the way (by a contributor - the first outside change).

### Changed

- **The e2e harness replaces `tools/smoke.ps1`** (`985e00b` .. `7470cc5`,
  21 commits). `tests/e2e.rs` + `tests/support/`: one `App` per
  scenario, one primitive - `wait_for(what, timeout, predicate)` - and a
  failure that names what it was waiting for. 11 scenarios cover the 15
  the PowerShell harness had: typing and the caret, drag selection,
  the clipboard and Paste Clean, Save/Open through the real
  `GetSaveFileNameW`, the unsaved-changes triad, the theme following
  the registry live, the status strip and its panes, and single
  instance with its dirty-gated `WM_COPYDATA` handoff. Each was written
  red-first: the app sabotaged once per claim, the failure read by
  name, the app restored byte-identical.
- **The gate's step 5 is `cargo test --test e2e -- --ignored`**
  (`-SkipE2E` for the fast path). Red-tested as a switch: a sabotaged
  app fails the push at `GATE FAILED at: e2e harness (the real window)`.
- **`app.rs` (3,250 lines) is `app/` with nine modules**
  (`3afb8cf` .. `50a8a27`, Mark Dowd). One module per concern - `theme`,
  `command`, `notice`, `consent`, `clean`, `edit`, `view` - with private
  modules re-exported from `app/mod.rs`, so not one `use` line in
  `win/` changed. `#![forbid(unsafe_code)]` on `mod.rs` still scopes to
  every descendant - verified by breaking it.

### Fixed

- **The harness raced the window's first sizing** (`50a8a27`,
  `[PAIN] #51`). `Wait-Ready` returned on a non-zero handle, which is
  when `CreateWindowExW` returns - before the first `WM_SIZE`. A Windows
  update turned a race always won into one lost 2 in 3. (Superseded by
  the e2e harness, whose `launch` waits for the first paint *from
  state*.)

### Removed

- `tools/smoke.ps1` (1,000 lines, 23 P/Invokes, ~40 calibrated sleeps).
  Its lessons are numbered rules in `.plans/rust-harness/plan.md`.

## [0.8.0] - 2026-12-17

The icon release. Rusty NotePad has a face - and the repo learned how
to put one in the executable, which is the part worth reading. One
refactor follows it: the icon is a sub-system like the others, and
the README now states what that means.

### Added

- **An application icon: paper and a rusty quill** (`97110b5`). Cream
  paper with a folded corner, five lines of rust ink, a quill resting on
  the last line, on a slate tile. The `.ico` carries **two drawings**:
  a bold one for 16-32 px (the title bar, where it is seen most, and
  where the detailed drawing was a smudge) and the detailed one for
  48 and up. Each size is loaded from its own entry and never scaled.
  Embedded by `build.rs` + `res/app.rc` through `embed-resource`
  ([PAIN] #50: `.rc` paths resolve from the `.rc`'s directory).
- **The icon pipeline, from source** (`7ec833c`). `assets/icon.svg` and
  `icon-small.svg` are the drawings; `tools/render-icon.sh` rasterises
  them with headless Chrome and packs the `.ico` with `tools/icopack`
  (a throwaway crate, not in the workspace). The committed `.ico` is a
  build product with a source, and the script reproduces it byte for
  byte.
- **Three smoke checks on the class icons**, red first. They read
  `GCLP_HICON` / `GCLP_HICONSM`, not `WM_GETICON` ([PAIN] #48: which
  reports window icons only, and truthfully says "none" for a class icon).

### Changed

- **`win/icon.rs` is a sub-system** (`1c6a8f7`). The load was two
  functions in `mod.rs` - inside `run()`'s doc comment, where an
  insertion had cut `# Errors` off from its function. Now: a header in
  the house style, the public API in full (`IDI_APP`, `load`), the
  `[PAIN]`s at the line ([PAIN] #47: `MAKEINTRESOURCE` is the integer
  as the pointer's value). `mod.rs` calls it twice and knows nothing
  about `PCWSTR`.
- **The README's architecture tree was at 0.6.1** - six files under
  `win/`, where there are eleven. Rewritten, followed by the rule the
  modules follow: *a sub-system is two halves - the app decides, the
  floor reports, they meet on plain owned data.* Then the code was
  brought up to the claim: every sub-system's header now says
  `SUB-SYSTEM` and lists its public API in full (three did not).
  For the pick-it-up goal: read the tree, pick a row, read its header.

The four `[PAIN]`s are #47-#50 in the shared table, in the
boilerplate's README - which never had an icon, so the table learned
too.

## [0.7.2] - 2026-12-16

A tooling release. No `src/` file changed: the binary is the 0.7.1
binary. The version moves for the repo - the gate is now part of it.

### Added

- **The gate, and the hook that runs it.** `tools/gate.ps1` - the five
  checks every release commit records (fmt, clippy with `-D warnings`,
  test, release build, the smoke harness) as one command, byte-identical
  to the boilerplate's; it reads the crate name from `Cargo.toml`.
  `.githooks/pre-push` runs it on every push and refuses the push when
  it fails; `git push --no-verify` is the override, and the script names
  it when it refuses. Enable per clone with `git config core.hooksPath
  .githooks`. It caught two harness bugs on its first run.

### Fixed

- **The theme check tested the desktop, not the app.** It measured the
  title bar's luma from a pixel and assumed a title bar is white or
  black. With "show accent colour on title bars" on, the frame is the
  ACCENT: a dark accent read as "dark" in both modes, so the check
  passed or failed on a setting it never read. It now reads the
  `USE_IMMERSIVE_DARK_MODE` attribute back from DWM - the boolean the
  app actually sends - and skips if DWM will not answer. The app was
  correct throughout; verified by reintroducing the [PAIN] #38 bug and
  watching the new check fail.

## [0.7.1] - 2026-12-16

A tidy-up release: no new sub-systems, no behaviour change. Two things
the alignment left undone - the one message the floor still worded, and
a type whose name was a lie - done here, and in the boilerplate at the
same time.

### Changed

- **The About box is the app's** (`app::about()`). It used to be built
  in the airlock, two hardcoded strings in the floor - the one message
  the user reads that the "app words, floor shows" rule did not cover.
  It rides `Effect::Report` like every other message now, with the
  version read from `Cargo.toml` at compile time so it cannot drift;
  `Effect::About` is gone. The app's name is `app::APP_NAME`, one
  spelling for the title bar, the About box and the bootstrap caption.
- **`AppError` is `Notice`** - here and in the boilerplate. The type was
  never only errors: the unsaved-changes question and the About box
  already rode it, under `Severity::Question` and `Severity::Info`. The
  name claimed otherwise. A `Notice` is "a message the app words, as
  data"; `Severity` says which kind. `Notice::info` joins
  `Notice::error` as the two acknowledge-only constructors.

### Fixed

- **The smoke harness raced the Save As dialog's teardown.** In the
  unsaved-changes scenario, `FileBox-Cancel` posted Cancel and returned
  without waiting for the common dialog to close; the next step's
  `WM_CLOSE` landed while the box was still modal, was queued behind it,
  and four checks failed three steps later for no visible reason. Not
  an app bug - the 0.7.0 code fails the same way - and it is why the
  0.7.0 "all green" did not reproduce. `FileBox-Cancel` now waits for
  the box to be gone, as `FileBox-Choose` always did.

## [0.7.0] - 2026-12-16

The alignment release: the editor's floor is now the boilerplate's floor.
Every sub-system the boilerplate had that the editor lacked was ported
whole, and the conventions that were prose became the compiler's job
(the strict clippy lints, `#![forbid(unsafe_code)]` on the app layer,
`undocumented_unsafe_blocks = "deny"`). The editor's own feature work
resumes from here. Nine commits on `align-boilerplate`.

### Added

- **Real Open / Save As dialogs** (90977ff), replacing the fixed
  `rusty-notes.txt` path. `win/dialog.rs`; the file-name control is the
  ComboBoxEx32 with id 1148. Yes on an untitled document is Save As.
- **The unsaved-changes triad** (2027146): Save / Don't save / Cancel on
  New, Open and Exit, gated through one door (`may_discard`) so a request
  arriving while the box is up is refused rather than nested ([PAIN]
  #21, #27). A failed save keeps the document on screen and dirty.
- **File I/O with a policy** (2027146): `win/file.rs` - UTF-8 only, BOM
  preserved on save if the file had one, line endings preserved (CRLF
  stays CRLF), a non-UTF-8 file refused with a named error.
- **Typed errors** (2027146): `Incident` / `AppError` / `describe`, and
  `Effect::Report` to show them. A clipboard "busy" and a clipboard
  "empty" are different answers now.
- **The palette follows the user's app mode, live** (fcf93ac): light /
  dark / High Contrast, with High Contrast using the USER's system
  colours. `WM_SETTINGCHANGE` re-themes the open window; the title bar
  follows the palette at creation and on the flip ([PAIN] #14, #15,
  #38 - the hint is a boolean and both values are sent).
- **Status bar** (4d57d91): Ln / Col, "N lines, M chars", and the scale
  when it is not 100%. The text area ends above it; the scroll clamp
  follows.
- **Single instance, and "Open with" from Explorer** (0e4b68c): a second
  launch hands its path to the first over `WM_COPYDATA` and exits
  without a window; the first opens it, gated like any other Open. The
  payload is treated as input - tag, length, pointer and embedded NUL
  all checked before a byte is trusted ([PAIN] #31, #34, #44).
- **The smoke harness** (80aef70): `tools/smoke.ps1` drives the real
  window - typed input, clicks, menus, the common dialogs, the clipboard
  read back from outside the process, pixels measured via `PrintWindow`.
  60-odd checks; it found two app bugs on its first run.

### Fixed

- **The process was DPI-unaware** (80aef70): bitmap-stretched and blurry
  on a scaled monitor, `GetDpi` reporting 96 because that is all an
  unaware process may see. Per-monitor v2 at startup; the window is
  sized in DIPs and scaled once its DPI is known ([PAIN] #29).
- **The title sat on the bootstrap caption** until the first keystroke
  (80aef70). The title is a pure function of the state; it is published
  at startup.
- **An edit forgot the goal column** (7386cf2): Up onto a short line,
  type, Up again aimed at the OLD column. Every edit now clears `goal_x`
  through one `edited()` helper, so no future edit can forget.
- **`New` left a parked surrogate half behind** (7386cf2): type the high
  half of an emoji, New, type `a` - the `a` became U+FFFD. `reset()`
  parks nothing.
- **`New` and `Open` discarded a dirty document without asking**
  (2027146). Both are gated now.
- **`Quit` never destroyed the window** (2027146): `PostQuitMessage`
  alone left the HWND alive, so the bundle - and the state in it - was
  never freed. `close()` calls `DestroyWindow`; `WM_DESTROY` posts the
  quit; the smoke test asserts the HWND is gone.
- **`line_col` sliced by a char index as a byte offset** (4d57d91): a
  panic inside `WM_PAINT` the moment a user typed an emoji. Caught by
  its own red test.
- **A `FillRectangle` with `f32::MAX` for an edge is silently dropped by
  D2D** (4d57d91) - no error from `EndDraw`, nothing. The status
  strip's background vanished while its panes drew. Bounded by the
  frame now.

### Changed

- **The floor, Wave 1** (4d7f2ed): `BundlePtr` is the one door to the
  bundle (45 raw dereferences retired); `draw()`'s `expect()`s became
  early returns with every fallible call above `BeginDraw`; the class
  atom is checked and the bundle reclaimed on a failed create.
- **`AutoMenu` / `AutoAccel`** (214532d): the menu bar and accelerator
  table are owned, and a failure part-way through `build()` leaks
  nothing. The current code was correct before; this is the ownership
  story, not a bug fix.
- `cargo fmt` is clean; `rustfmt` and the strict lints are part of the
  gate.

## [0.6.1] - 2026-12-13

No console window in release builds (`windows_subsystem = "windows"`
under `not(debug_assertions)`, so `cargo run` still prints errors). The
baseline before the alignment: a GDI floor moved up to Direct2D +
DirectWrite at 0.4.0, a real caret (click, arrows, goal column),
word-wrap, selection, the clipboard with Paste Clean, a dirty flag in
the title, and an exit prompt. 117 tests. The fixed `rusty-notes.txt`
path stood in for file dialogs, and the floor predated every convention
the boilerplate codified.

## [0.6.0] - 2026-12-13

Selection and the clipboard: an *anchor* beside the caret, every move
through one `move_caret(to, extend)`; shift+arrows, click, drag with
capture, double-click a word; Cut / Copy / Paste / Select All by menu or
accelerator, built from the same `app::Command` data as the menu. Paste
asks for `CF_UNICODETEXT` only; **Paste Clean** (Ctrl+Shift+V) runs the
per-rule-tested `clean_text`.

## [0.5.0] - 2026-12-13

The caret: click to place, arrows to move, insert into the middle of
text. Built on DirectWrite's `IDWriteTextLayout` - `HitTestPoint`
(click -> index) and `HitTestTextPosition` (index -> point) are the two
primitives; the index math, the goal column and reveal-caret are pure
and tested in `app.rs`. `caret` is a **char index**; UTF-16 and byte
conversions happen only at the boundaries; surrogate pairs are
recombined from consecutive `WM_CHAR`s and treated as one character.

## [0.4.0] - 2026-12-12

The Direct2D / DirectWrite rendering floor (`win/d2d.rs`) with
device-loss recovery. Two message-model bug fixes that came with it: the
update region is validated (without it `WM_PAINT` floods forever - D2D's
`BeginDraw`/`EndDraw` do not do what GDI's `BeginPaint`/`EndPaint` do),
and `WM_DESTROY` posts the quit. The GDI renderer was deleted; the
lesson lives in git history and the README's bug report.

Earlier history - the hand-rolled software renderer, and the move to
GDI and then D2D - is in the README's "History" section.
