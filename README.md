# rusty-notepad

The **flagship learning vehicle** — a Notepad built on native Win32 in Rust,
growing on the skeleton laid down by
[`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate).

The boilerplate is the maintained starter: minimal, periodically revisited,
never allowed to grow into a framework. This repo is where actual app
development happens. The two share patterns, [PAIN] numbering, and commentary —
**when one learns, the other is updated.**

```
cargo run --release     # opens a window; click it; watch the header
```

---

## What this is

A native Windows Notepad project with no framework, no wrapper crate, and no
web stack — just Microsoft's [`windows` crate](https://crates.io/crates/windows)
and the Win32 API underneath. It currently opens a window, paints itself
(a rust-orange header over warm paper), tracks clicks, and reports live client
dimensions. The destination is a real Notepad: menus, an edit control, a real
text model, file open/save.

It is deliberately a **learning vehicle**: every architectural decision is
commented in `src/main.rs`, and every new friction point gets a `[PAIN]`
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
- **The honest [PAIN] list** — eleven annotated friction points, from
  feature-gating guesswork to the `GetMessageW`-returns-−1-on-error trap.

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

The alignment commit also fixed real bugs the original carried:

- **State race** — the app state used to be parked in `GWLP_USERDATA` *after*
  `CreateWindowExW` returned; messages arriving *during* creation saw null
  state. Parking now happens in `WM_NCCREATE`, the boilerplate pattern.
- **Leaks** — the boxed `AppState`, the DIB, the compatible DC, and the
  bitmap all leaked on close. `WM_DESTROY` now frees the box; brushes are
  RAII-wrapped (`AutoBrush`) and free at scope exit.

## Architecture

Same three layers as the boilerplate, hardened as the app grows:

1. **The floor** — `windows::Win32::*`, raw and `unsafe`, C rules.
2. **The wrappers** — owning types that uphold invariants the floor violates
   (`AutoBrush` today; handles, fonts, and a safe window wrapper as needed).
3. **The app** — document state, view state, and the paint loop, in safe Rust.

State discipline (the part I keep front of mind): the window is a *pure
function of* `AppState`. Handlers mutate state and invalidate; `WM_PAINT`
renders from state and nothing else; no handler ever draws in response to
input. The three kinds of state stay separated — what the app is *about*
(document), how you're *looking* at it (view), and what the OS owns
(platform).

## Roadmap

In the order the need will be felt:

1. **DPI awareness manifest** — without it the window renders at 96-DPI size
   and blurs on scaled displays. First, always first.
2. **The airlock, made real** — `RefCell` state + safe `dispatch`, replacing
   the raw-pointer handler entry.
3. **Menus** — File/Edit/Help: the classic "everything is a window" model
   earning its keep. `WM_COMMAND` joins the message conventions tour.
4. **An edit control** — the retained-mode decision: let the OS `EDIT` own
   the text buffer (caret, selection, IME, clipboard, undo — decades deep)
   while the app owns the *document* and orchestrates. Two copies of the
   truth is the thing to avoid; one owner each is the discipline.
5. **File open/save** — common dialogs, and the first real document state.
6. **An HTTP fetcher** — the server-knowledge bridge: worker thread,
   `PostMessage` as the channel back, UI thread never blocks. The smallest
   app that demonstrates the whole circle.

## Provenance

Started on another machine as a hand-rolled software renderer (the initial
commit), realigned with the boilerplate skeleton when the two projects met.
Companion repos: [`win32-boilerplate`](https://github.com/crustyrustacean/win32-boilerplate)
(the starter) and the write-up of the whole session on
[jeff-mitchell.dev](https://jeff-mitchell.dev).
