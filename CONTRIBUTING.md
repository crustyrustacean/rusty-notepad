# Contributing to Rusty NotePad

This guide is for humans working on Rusty NotePad — whether you're fixing a bug, adding a menu command, or building a whole phase from [`ROADMAP.md`](ROADMAP.md). (The agent workflow counterpart is [`AGENTS.md`](AGENTS.md).)

The codebase is built around a small, strict boundary so you can design and test almost every feature in plain Rust before touching Win32.

---

## 1. Prerequisites & First-Time Setup

You need:
- **Windows 10 or later**
- **Rust toolchain** (edition 2024)
- **Windows SDK** (`rc.exe` is invoked by `build.rs` to embed the icon and `VERSIONINFO`)
- **Inno Setup 7** *(optional, only needed to build the installer with `tools/gate.ps1 -Installer`)*

Enable the repo's pre-push gate hook once per clone:

```powershell
git config core.hooksPath .githooks
```

Verify everything builds and passes:

```powershell
powershell -File tools/gate.ps1
```

> **Note:** The e2e harness (`tests/e2e.rs`) drives the real window and captures pixels, so it requires a visible, **unlocked** desktop. Use `powershell -File tools/gate.ps1 -SkipE2E` for the fast loop while iterating.

---

## 2. The Architecture in 60 Seconds

Rusty NotePad has two layers and one seam, enforced by the compiler:

```text
OS event (WndProc)
   │
   ▼
src/win/airlock.rs        Unpacks Win32 message into plain Rust data.
   │                      Calls into src/app/ inside a short bundle borrow.
   ▼
src/app/                  #![forbid(unsafe_code)] — NO Win32 imports.
   │                      Mutates AppState, returns an Effect.
   ▼
src/win/airlock.rs        Borrow ends! execute() turns Effect into Win32 calls.
   │
   ▼
src/win/<subsystem>.rs    The "floor": dialog, file, clipboard, d2d, menu, theme, etc.
```

**The core rules:**
1. **`app` decides, `win` acts.** `src/app/` never names a window (`HWND`), never touches disk, clipboard, or registry, and never contains `unsafe`. `src/win/` never invents user-facing wording (`app::Notice` words every dialog and error).
2. **Owned data crosses every boundary.** Never hold `&mut WindowBundle` across any Win32 call that can pump messages (`MessageBoxW`, `GetOpenFileNameW`, `GetSaveFileNameW`, `OpenClipboard`/`GetClipboardData`). Snapshot owned data, drop the borrow, make the OS call, then fetch a fresh `bundle(hwnd)` afterwards.
3. **Every feature starts in `src/app/`.** If you can't state the behavior as a pure function with a unit test, the design isn't finished yet.

### Where Everything Lives

| Path | Responsibility |
|---|---|
| `src/app/mod.rs` | `AppState`, `Effect`, `handle_command`, file-completion handlers, re-exports |
| `src/app/command.rs` | `Command` enum, numeric IDs, keyboard shortcuts (`accel`), declarative `MENU` tree |
| `src/app/edit.rs` | Typing, Backspace/Delete, Paste, caret/selection movement, `word_bounds`, UTF-16/char math |
| `src/app/view.rs` | Scrolling, caret reveal, goal column, `line_col`, status bar panes |
| `src/app/clean.rs` | `clean_text` rules for Paste Clean |
| `src/app/consent.rs` | Unsaved-changes triad (`Pending`, `Verdict`, `Consent`) |
| `src/app/notice.rs` | `Incident` → `Notice` wording (errors, questions, About box) |
| `src/app/theme.rs` | Light/Dark/High Contrast palettes and `wants_dark_chrome` |
| `src/app/config.rs` | CLI flag parsing (`--width`, `--height`, launch file) |
| `src/win/mod.rs` | Window class registration, `CreateWindowExW`, DPI scaling, message pump |
| `src/win/airlock.rs` | `WndProc` trampoline, `BundlePtr`, `execute()` (turns `Effect` into Win32 calls) |
| `src/win/*.rs` | Focused Win32 sub-systems: `d2d`, `menu`, `file`, `dialog`, `message`, `clipboard`, `theme`, `instance`, `icon` |
| `tests/e2e.rs` + `tests/support/` | Real-window e2e suite (`#[ignore]`d; drives `target/release/rusty-notepad.exe`) |
| `tests/versioninfo.rs` | Reads `VERSIONINFO` back off the built `.exe` |

---

## 3. Step-by-Step: How to Add a New Feature

Use this walkthrough any time you add a command, editing primitive, or OS integration.

### Step 1 — Branch off `trunk`

One branch per change, named plainly for the change:

```powershell
git switch trunk
git switch -c word-wrap
```

Never land half-finished work directly on `trunk`.

### Step 2 — Review the e2e harness first (write the scenario red)

Before editing `src/`, open [`tests/e2e.rs`](tests/e2e.rs) and [`tests/support/`](tests/support/mod.rs). Ask:
- Which existing scenario is closest?
- What would a user *see* (title bar, pixels, clipboard, saved file, dialog, menu row) that proves this feature works?

Add a new `#[test] #[ignore]` scenario (or extend the closest one). If you add a scenario, update the scenario count in the doc comment at the top of `tests/e2e.rs`.

Run it against the **previous** release binary and watch it fail by name:

```powershell
cargo test --test e2e my_new_scenario -- --ignored --nocapture
```

### Step 3 — Declare the command and menu row (`src/app/command.rs`)

If your feature is reachable from the menu or a keyboard shortcut:
1. Add the variant to `Command`.
2. Assign its numeric `id()` in **ascending menu order** (there is a unit test `ids_ascending_in_menu_order` and an e2e check `menu_matches_the_data` that enforce this — Exit stays last in File).
3. Add it to `Command::from_id()` and `Command::ALL`.
4. If it has a shortcut, add it to `Command::accel()` **and** pin the intended keys as a literal in `shortcuts_are_the_intended_keys`.
5. Add its `MenuItem` row to `MENU` with a unique `&` mnemonic letter.

`src/win/menu.rs` builds both the Win32 menu bar and accelerator table directly from `app::MENU` and `Command::ALL`, so you don't need to touch `win/menu.rs` unless you're adding a new menu capability (like checkmarks or enable/disable states).

### Step 4 — Build the behavior in `src/app/` (TDD)

1. Pick the right module (`edit.rs`, `view.rs`, `notice.rs`, or a new `src/app/<concern>.rs` re-exported from `src/app/mod.rs`).
2. **Write unit tests first** and run `cargo test <test_name>` to confirm they fail red by name.
3. Implement the pure state transition on `AppState` and return an `Effect` from `handle_command` in `src/app/mod.rs`:
   - Text or title changed → `Effect::Changed`
   - Caret/selection/scroll changed (title unchanged) → `Effect::CaretMoved`
   - Show a message/error/question → `Effect::Report(Notice)` (add an `Incident` variant and word it in `src/app/notice.rs`)
   - Needs OS work (file I/O, dialog, clipboard, printing) → add a new `Effect` variant so `airlock.rs` executes it borrow-free!
4. Re-run `cargo test <test_name>` until green.

### Step 5 — Wire the Win32 floor (`src/win/`)

1. If the feature needs new Win32 APIs, add or extend a focused sub-system in `src/win/<name>.rs`:
   - Include a top comment stating `SUB-SYSTEM` and listing the public API.
   - Keep `unsafe` blocks tight and put a `// SAFETY:` comment on every one explaining *why* it is sound.
   - Return plain owned Rust types (`Option<PathBuf>`, `Result<String>`, etc.) — never leak `HRESULT` or raw handles into `src/app/`.
2. Wire the `Effect` arm in `execute()` inside `src/win/airlock.rs`:
   - Remember: `execute()` runs **outside** `with_bundle`. If you need state before a pumping OS call, snapshot owned copies first, drop the borrow, make the OS call, then fetch a fresh `bundle(hwnd).with_bundle(...)` to report the result back to `app::handle_*`.
   - If you're handling a new Windows message (`WM_*`), unpack its `wparam`/`lparam` in `wndproc_inner`, call `app::handle_*` inside `with_bundle`, drop the borrow, and pass `(effect, &title)` to `execute()`.

### Step 6 — Prove the green (sabotage test)

A test that still passes when the feature is broken is measuring nothing:
1. Build the release binary (`cargo build --release`) and run your narrow e2e scenario to confirm green.
2. Temporarily sabotage the implementation (e.g., drop the handler, swap a flag, skip the state update), rebuild, and verify the owning unit or e2e test **fails by name**.
3. Restore the fix and note the sabotages you ran in your commit message.

### Step 7 — Run the full gate

```powershell
powershell -File tools/gate.ps1
```

This runs, in order:
1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test` (all windowless unit tests + `tests/versioninfo.rs`)
4. `cargo build --release`
5. `cargo test --test e2e -- --ignored --nocapture`

### Step 8 — Soak it by hand

The e2e harness posts `WM_COMMAND` and `WM_CHAR` messages rather than sending synthetic keystrokes, so it cannot prove a real keyboard shortcut fires or that a menu feels right in use. Always launch `target\release\rusty-notepad.exe` and test the change at the keyboard before merging to `trunk`.

---

## 4. Conventions & Lints

The compiler and gate enforce most conventions automatically (see `Cargo.toml`):

- **`#![forbid(unsafe_code)]`** on `src/app/`.
- **`undocumented_unsafe_blocks = "deny"`** — every `unsafe` block needs a `// SAFETY:` comment right above it.
- **`panic_in_result_fn = "deny"`** — functions returning `Result` must return errors, not panic.
- **`unwrap_used` / `expect_used`** — warnings treated as errors by the gate outside `#[cfg(test)]` (tests are allowed to unwrap).
- **MPL-2.0 header** — every source file starts with the 3-line Mozilla Public License 2.0 notice.
- **`[PAIN] #n` comments** — if Win32 or tooling surprises you in a non-obvious way, document it at the exact line with the next `[PAIN]` number (check the appendix in [`README.md`](README.md); next is `#59`).
- **Line endings** — the repo uses `core.autocrlf=true` (CRLF in working tree, LF in git). `cargo fmt` preserves this cleanly.

---

## 5. Command Cheat Sheet

| Goal | Command |
|---|---|
| Run one unit test | `cargo test <test_name>` |
| Run all windowless tests | `cargo test` |
| Build release binary for e2e/soak | `cargo build --release` |
| Run one e2e scenario | `cargo test --test e2e <scenario> -- --ignored --nocapture` |
| Run all e2e scenarios | `cargo test --test e2e -- --ignored --nocapture` |
| Stress-test timing (10× repeat) | `$env:RUSTY_REPEAT=10; cargo test --test e2e -- --ignored` |
| Fast gate (no e2e) | `powershell -File tools/gate.ps1 -SkipE2E` |
| Full gate | `powershell -File tools/gate.ps1` |
| Full gate + Inno Setup installer | `powershell -File tools/gate.ps1 -Installer` |

---

## 6. Further Reading

- [`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate) — Background on Win32 development in Rust, the floor patterns this app builds on, and the `[PAIN] #1–#51` reference table.
- [`ROADMAP.md`](ROADMAP.md) — Phases 1–5 toward Windows 2000–10 classic Notepad parity.
- [`AGENTS.md`](AGENTS.md) — The full release loop, harness rules, and AI-agent workflow.
- [`CHANGELOG.md`](CHANGELOG.md) — Release history and commit-level design notes.
- [`README.md`](README.md) — User-facing overview and `[PAIN]` appendix.
