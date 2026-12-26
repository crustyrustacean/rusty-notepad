# rusty-notepad

A native Windows Notepad in Rust. No framework, no wrapper crate, no web
stack — the [`windows` crate](https://crates.io/crates/windows) and the
Win32 API underneath, and nothing else.

![Windows 10+](https://img.shields.io/badge/Windows-10%2B-0078D6) ![version](https://img.shields.io/badge/version-0.14.0-0078D6) ![license](https://img.shields.io/badge/license-MPL--2.0-orange)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshot-dark.png">
  <img alt="Rusty NotePad" src="assets/screenshot-light.png" width="680">
</picture>

## Features

- **Editing** — a caret you can click into the middle of text; selection
  with Shift+arrow, drag, and double-click; Cut / Copy / Paste; **Paste
  Clean** strips line endings, control and invisible characters, exotic
  spaces, curly quotes, trailing spaces and blank-line runs.
- **Files** — New / Open / Save / Save As through the real Windows
  dialogs. UTF-8, with a BOM / CRLF policy that remembers how a file was
  written. The Save / Don't save / Cancel question on New, Open and Exit.
- **Look** — light, dark and High Contrast palettes that follow the
  system setting live. Per-monitor DPI awareness. Direct2D +
  DirectWrite rendering. Choose any installed font, size, weight, and
  italic style via `Format > Font...`.
- **Shell** — status bar (line, column, size, scale); line-number
  gutter on the left (`View > Line Numbers`, on by default, widens
  automatically past 99 lines); scroll by wheel; single instance — a
  second launch hands its file to the first; appears under "Open with"
  for `.txt` when installed.
- **Tabs** — a real tab character aligns text to the next four-column stop.
- **Undo and Redo** — Ctrl+Z and Ctrl+Y, also at the top of Edit.
  Consecutive typing is one step. Moving the caret, starting a new line
  or saving ends the run. Undo restores a replaced selection. Returning
  to the saved step clears the `*`; editing after undo drops redo.
- **Keys** — Ctrl+S save, Ctrl+Shift+S save as, Ctrl+X/C/V cut, copy,
  paste, Ctrl+Shift+V paste clean, Ctrl+A select all. The menu shows them.

Not yet: a scrollbar control, horizontal scroll, find/replace,
printing — see [`ROADMAP.md`](ROADMAP.md) for the full plan toward
Windows 2000–10 classic Notepad parity.

## Install

**As a user:** download `rusty-notepad-<version>-setup.exe` from the
[releases](https://github.com/crustyrustacean/rusty-notepad/releases)
page and run it. It is a per-user install — no admin, no UAC — into
`%LocalAppData%\Programs`. It appears in Add/Remove Programs and the
Start menu, registers under "Open with" for `.txt` (without taking the
default), and uninstalls without leaving a key behind.

The bare `rusty-notepad.exe` is attached to each release too, for people
who want a file and not an installer.

**Expect SmartScreen on first run.** The binaries are not code-signed —
a certificate is the one thing money buys, and a hobby project does not
have one. *Windows protected your PC* → **More info** → **Run anyway**.

**From source** (Windows 10 or later, a Rust toolchain, and the Windows
SDK — `build.rs` runs its `rc.exe` for the icon and version resource):

```
cargo run --release
```

To build the installer yourself: [Inno Setup 7](https://jrsoftware.org/isinfo.php),
then `powershell -File tools/gate.ps1 -Installer`.

## Usage

```
rusty-notepad                               # a new, empty document
rusty-notepad notes.txt                     # open a file
rusty-notepad --width 1000 --height 700     # set initial window size (DIPs)
rusty-notepad --width=1000 notes.txt        # flags and file in any order
```

Or double-click a `.txt` file and choose it under "Open with". The title
bar shows the file name and a `*` when there are unsaved changes. If the
app is already running, launching it again opens the file in that window
instead of starting a second one.

## How it's built

Three layers, and the compiler holds the line between them:

```
src/app/    the app: document, view, and the reactions to OS events,
            in safe Rust under #![forbid(unsafe_code)]. It decides.
            Runs in `cargo test` with no window attached.
src/win/    the floor: the only tree allowed to name windows::Win32.
            It acts — dialogs, clipboard, files, rendering, the WndProc
            airlock where a message becomes an app call and an Effect
            becomes a Win32 call.
src/bin/    the bootstrap: parse `app::Config` off argv, then win::run
tests/      the e2e harness: drives the real window as a `cargo test`
tools/      gate.ps1 — fmt, clippy -D warnings, test, build, e2e: the
            one command that says "this may leave"
```

The app never touches the OS. Handlers return `Effect`s — *copy this*,
*ask before discarding*, *quit* — and the floor executes them. Owned
data crosses every boundary; the window is a pure function of the app
state. The map of every module is in [`CONTRIBUTING.md`](CONTRIBUTING.md)
and [`AGENTS.md`](AGENTS.md).

**The e2e harness** (`tests/e2e.rs`) launches the release exe and drives
the real window: types, answers dialogs, reads pixels and the clipboard,
reads the menu and accelerator table back, launches a second instance.
Every scenario was written red-first against a sabotaged app. It needs a
desktop, so it is `#[ignore]`d — `cargo test` runs the windowless tests
and the gate runs the rest:

```
powershell -File tools/gate.ps1         # everything
cargo test --test e2e -- --ignored      # just the harness
```

## Contributing

Start with [`CONTRIBUTING.md`](CONTRIBUTING.md) for setup, the module
map, and the step-by-step walkthrough for adding a feature (`src/app/` →
`Effect` → `src/win/airlock.rs` → `src/win/`, unit tests, e2e harness,
gate). See [`ROADMAP.md`](ROADMAP.md) for what is planned next, and
[`AGENTS.md`](AGENTS.md) for the release loop and AI-agent workflow.

## License

[Mozilla Public License 2.0](LICENSE). Use it, modify it, ship it in
anything — including a commercial, closed-source product — but changes
to this project's own files stay open, under the same license. Every
source file carries the notice; the exe carries it too, under
Properties → Details → Legal copyright.

## Appendix: [PAIN] points minted here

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

