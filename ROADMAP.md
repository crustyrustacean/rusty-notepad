# Roadmap

Target: **Windows 2000 / XP / 7 / 10 classic Win32 Notepad** feature parity — matching the 5-menu bar (`File | Edit | Format | View | Help`), status bar, and native Win32 common dialogs, while keeping everything Rusty NotePad already adds on top (UTF-8 with BOM/CRLF preservation, no 64 KB limit, Direct2D/DirectWrite, live light/dark/High Contrast theming, per-monitor DPI, Paste Clean, single instance, and per-user installer).

Every phase follows the loop in [`AGENTS.md`](AGENTS.md): app layer decides (pure, `#![forbid(unsafe_code)]`), floor acts, red-first unit and e2e tests, full gate, local soak.

---

## Phase 1 — Core Editing & Menu Polish

- **Medium & Low bug sweep:** Close open Medium issues from the codebase audit — including `#6` (Cut repaint/title), `#7` (`File > New` resetting `file_layout`), `#8` (per-monitor DPI render target), `#9` (Paste Clean `U+2018`), `#10` (busy clipboard title on Copy/Cut), `#11` (file dialog initial directory / Open pre-fill), `#12` (`WM_COPYDATA` modal guard), and `#17` (duplicate `&` menu mnemonics + unit test) — plus Low housekeeping (`#15` `E_OUTOFMEMORY` constant, test path literals, duplicate Cargo features, draw deduplication; `#16` stale comments & unused `BundlePtr::with`).
- [x] **Undo / Redo (`Ctrl+Z`, `Ctrl+Y`):** Delta-based edit history in `src/app/` (coalescing consecutive typing, recording `(pos, removed, inserted)` rather than cloning the document).
- **Standard keyboard navigation:** `Page Up` / `Page Down`, `Ctrl+Home` / `Ctrl+End`, `Ctrl+Left` / `Ctrl+Right` (word jump, reusing `word_bounds`), `Ctrl+Backspace` / `Ctrl+Delete`.
- **File & Edit basics:** `Ctrl+N` (New), `Ctrl+O` (Open), `Edit > Delete` (`Del`), and `WM_INITMENUPOPUP` to enable/disable menu items when inapplicable (Cut/Copy/Delete with no selection, Undo/Redo on empty stack, Paste with no clipboard text).
- **Right-click context menu:** Native `TrackPopupMenu` (Undo, Cut, Copy, Paste, Paste Clean, Delete, Select All).

## Phase 2 — `Format` & `View` Menus

- **`Format > Word Wrap`:** Checkable menu item switching DirectWrite between `DWRITE_WORD_WRAPPING_WRAP` and `DWRITE_WORD_WRAPPING_NO_WRAP`.
- **Win32 scrollbars & horizontal scroll:** `WS_VSCROLL` always, `WS_HSCROLL` when Word Wrap is off; `SetScrollInfo`, `WM_VSCROLL` / `WM_HSCROLL`, horizontal `scroll_x`, horizontal caret reveal in `src/app/view.rs`, and viewport margin clipping (`#13`).
- **`Format > Font…`:** Native `ChooseFontW` common dialog updating `IDWriteTextFormat` (family, size, weight, italic).
- **`View > Status Bar`:** Checkable toggle to show/hide the status strip.
- **`View > Zoom`:** Zoom In (`Ctrl++`), Zoom Out (`Ctrl+-`), Restore Default Zoom (`Ctrl+0`), and `Ctrl`+Mouse Wheel.

## Phase 3 — Search & Replace (`Edit` Menu)

- **Pure search engine (`src/app/search.rs`):** Substring search, Match Case, Up/Down direction, wrap-around or "Cannot find…" `Notice`.
- **`Edit > Find…` (`Ctrl+F`):** Modeless `FindTextW` dialog (integrates `IsDialogMessageW` into the message pump in `src/win/mod.rs`).
- **`Edit > Find Next` (`F3`) & `Find Previous` (`Shift+F3`):** Repeat the last search without reopening the dialog.
- **`Edit > Replace…` (`Ctrl+H`):** Modeless `ReplaceTextW` dialog (Replace / Replace All).
- **`Edit > Go To…` (`Ctrl+G`):** Jump to a 1-based line number.

## Phase 4 — Classic Notepad Shell & Persistence

- **`Edit > Time/Date` (`F5`):** Insert locale-formatted time and date at the caret (`GetTimeFormatEx` / `GetDateFormatEx`).
- **`.LOG` auto-timestamp:** Opening a file whose first line is `.LOG` appends a newline + timestamp and moves the caret to the end.
- **Drag-and-drop file open:** `DragAcceptFiles` + `WM_DROPFILES`, gated through `may_discard` just like `WM_COPYDATA`.
- **`Help` menu (`#18`, `#19`):** Offline `Help > Keyboard Shortcuts` dialog generated from `Command::ALL` (`#18`), plus `Help > View Help` (`F1`) and `Help > Report an Issue` opening URLs in the default browser via `ShellExecuteW` (`#19`).
- **Settings persistence:** Remember window size/position, Word Wrap, Font, and Status Bar preference across launches (under `HKCU` or `%AppData%`).

## Phase 5 — Printing

- **`File > Page Setup…`:** Native `PageSetupDlgW` (paper size, margins, orientation, header/footer tokens `&f`, `&p`, `&d`, `&t`).
- **`File > Print…` (`Ctrl+P`):** Native `PrintDlgW` + paginated text output.

---

## Beyond Parity (Tracked Separately)

- **Large-file performance (`#14`):** Cache `IDWriteTextLayout` and UTF-16 buffer across caret blinks/scrolls; move `caret`/`anchor` to UTF-8 byte offsets; eventually gap buffer / rope if needed.
- **Async / HTTP bridge:** Worker-thread event bridge over the message pump (from `AGENTS.md`).
