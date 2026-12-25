// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.
//! `App`: the one object a scenario holds. Launch, wait, stop.
//!
//! The rule, from `[PAIN]` #46 and #51: wait for a CONDITION, never for
//! time. Every method here that can race the app returns through
//! `wait_for`, and every failure names what it was waiting for.
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IDNO;

use super::win;

/// What went wrong, in the harness's words.
#[derive(Debug)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for Failure {}

/// Filesystem failures in a scenario read as what they are.
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Failure(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

pub fn fail<T>(what: impl Into<String>) -> Result<T> {
    Err(Failure(what.into()))
}

/// Poll `f` until it returns `Some`, or `timeout` passes. The failure
/// message is `what`, so a scenario reads like its own diagnosis:
/// `wait_for("the title to go dirty", 5.s(), || ...)`.
pub fn wait_for<T>(what: &str, timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Result<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return Ok(v);
        }
        if start.elapsed() > timeout {
            return fail(format!("timed out after {timeout:?} waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The exe under test: release, what ships, unless `RUSTY_EXE` says else.
pub fn exe() -> PathBuf {
    if let Some(p) = std::env::var_os("RUSTY_EXE") {
        return PathBuf::from(p);
    }
    // Walk up from the test binary to the `target` directory: cargo
    // puts the e2e exe somewhere under target/debug (and a build.rs
    // adds a level), so count nothing - look for the dir named `target`.
    // A harness may panic on "where am I": there is nothing to recover to.
    #[allow(clippy::expect_used)]
    let mut p = std::env::current_exe().expect("the test binary has a path");
    loop {
        if p.file_name().is_some_and(|n| n == "target") {
            break;
        }
        if !p.pop() {
            panic!("could not find target/ above the test binary");
        }
    }
    p.push("release");
    p.push("rusty-notepad.exe");
    p
}

/// The app's window class - must match `instance.rs`. One spelling in
/// the harness.
pub const CLASS: &str = "RustyNotePad";

/// A running instance. Dropping it kills the process if it is still
/// alive, so a failing scenario never leaves a window behind.
pub struct App {
    child: Child,
    pid: u32,
    pub hwnd: HWND,
}

impl Drop for App {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// A scratch directory under %TEMP%, unique per scenario, removed on
/// the way out - however the scenario ends. Files a scenario writes are
/// the app's to open and the harness's to inspect; nothing here is
/// meant to survive the run, and a failed run must not leave it.
pub struct Scratch(std::path::PathBuf);

impl Scratch {
    /// Make `%TEMP%\rusty-e2e-<name>-<pid>/`. The pid keeps two
    /// harness runs - or a stale directory from a crash - from sharing
    /// a path.
    pub fn new(name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("rusty-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)
            .map_err(|e| Failure(format!("creating {}: {e}", dir.display())))?;
        Ok(Self(dir))
    }

    /// A path inside the scratch directory. The file is not made; the
    /// scenario writes it (or the app does).
    pub fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A second instance: a `Child` that cannot outlive the scenario. See
/// `App::second_instance`.
pub struct Second(pub std::process::Child);

impl Second {
    pub fn id(&self) -> u32 {
        self.0.id()
    }

    /// Has it exited? (Reaps it if so.)
    pub fn exited(&mut self) -> bool {
        self.0.try_wait().ok().flatten().is_some()
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl App {
    /// Launch with `args`, wait until the window has PAINTED FROM STATE,
    /// and hand back the handle. "Painted from state" is the title: the
    /// bootstrap caption is `APP_NAME` alone, and `title_text` is always
    /// `<name> — APP_NAME`. That transition happens on the first paint
    /// after `AppState` exists - after the DPI is applied, after a launch
    /// path is opened - and it is what every scenario reads.
    pub fn launch(args: &[&std::ffi::OsStr]) -> Result<App> {
        win::init();
        let exe = exe();
        if !exe.exists() {
            return fail(format!(
                "{} does not exist - build --release first, or set RUSTY_EXE",
                exe.display()
            ));
        }
        let mut cmd = Command::new(&exe);
        cmd.args(args);
        let child = cmd
            .spawn()
            .map_err(|e| Failure(format!("launching {}: {e}", exe.display())))?;
        let pid = child.id();
        // Arm the kill BEFORE the first wait that can fail: `App`'s Drop
        // is what stops a left-behind window, and a launch that times out
        // "the window to exist" must not orphan the process it started.
        let mut app = App {
            child,
            pid,
            hwnd: HWND::default(),
        };
        app.hwnd = wait_for("the window to exist", secs(10), || {
            win::find_by_class(pid, CLASS)
        })?;
        app.wait_ready()?;
        Ok(app)
    }

    /// A second instance of the running `app`, with `args`. NOT waited
    /// for: a second instance is expected to make no window and exit,
    /// which is the scenario's assertion, not the launch's. Returned as
    /// a `Second`, whose `Drop` kills - so a scenario that fails on the
    /// way cannot leave an app running. (It did: a bare `Child` outlived
    /// a failed run, inherited the test's pipes, and `cargo test` hung
    /// on the pipe until the stray was killed by hand.)
    pub fn second_instance(&self, args: &[&std::ffi::OsStr]) -> Result<Second> {
        let mut cmd = Command::new(exe());
        cmd.args(args);
        cmd.spawn()
            .map_err(|e| Failure(format!("launching the second instance: {e}")))
            .map(Second)
    }

    /// The first paint from state: the title carries the em dash the
    /// bootstrap caption lacks. See `launch`.
    pub fn wait_ready(&self) -> Result<()> {
        wait_for(
            "the first paint from state (the title to leave the bootstrap caption)",
            secs(10),
            || self.title().contains('\u{2014}').then_some(()),
        )
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn title(&self) -> String {
        win::text(self.hwnd)
    }

    /// The document's own account of itself: put a sentinel on the
    /// clipboard, Select All, Copy, wait until the clipboard is NO
    /// LONGER the sentinel, and return what it holds. The sentinel is
    /// the point (the false green in 01d3c55): the clipboard is global
    /// and outlives every scenario, so "wait until it changed" can only
    /// be asked against a value this call put there. No document can
    /// produce it - the app strips control characters on the way in.
    pub fn copy_all(&self) -> Result<String> {
        self.sync();
        self.command(rusty_notepad::app::Command::SelectAll.id());
        self.copy_selection(|_| true)
    }

    /// The current selection, as Copy carries it - WITHOUT Select All.
    /// `accept` is what the caller expects of it; the wait ends when the
    /// clipboard holds something that passes and is not the sentinel.
    /// With nothing selected, Copy is silent and this times out: that is
    /// the scenario's finding, not a harness bug.
    pub fn copy_selection(&self, accept: impl Fn(&str) -> bool) -> Result<String> {
        const SENTINEL: &str = "\u{1}sentinel\u{1}";
        win::set_clipboard_text(SENTINEL)?;
        self.command(rusty_notepad::app::Command::Copy.id());
        wait_for("Copy to replace the sentinel", secs(5), || {
            let t = win::clipboard_text()?;
            (!t.is_empty() && t != SENTINEL && accept(&t)).then_some(t)
        })
    }

    /// Block until the app has handled everything the harness has posted
    /// so far. A fence, not a sleep - see `win::fence`.
    pub fn sync(&self) {
        win::fence(self.hwnd);
    }

    /// The leftmost x pixel of the document paper (past the line-number
    /// gutter, if one is drawn). Scans across the blank mid-height row
    /// until it hits `paper`. Returns `0` when no gutter is shown.
    pub fn text_left(b: &win::Bitmap, paper: (u8, u8, u8)) -> i32 {
        (0..b.w).find(|&x| b.rgb(x, b.h / 2) == paper).unwrap_or(0)
    }

    /// Wait until text is painted on the first line, and return the
    /// bounding box of its glyphs, in client pixels. The paper is read
    /// from the centre of the window - blank, in every scenario that
    /// calls this - and ink is whatever is far enough from it, to the
    /// right of the gutter.
    pub fn text_bbox(&self) -> Result<windows::Win32::Foundation::RECT> {
        wait_for("text to be painted on the first line", secs(5), || {
            let b = win::capture(self.hwnd).ok()?;
            let paper = b.rgb(b.w / 2, b.h / 2);
            let left = Self::text_left(&b, paper);
            let r = b.ink_bbox(
                windows::Win32::Foundation::RECT {
                    left,
                    top: 0,
                    right: b.w,
                    bottom: b.h / 2,
                },
                paper,
            )?;
            (r.right - r.left > 100).then_some(r)
        })
    }

    /// Whether the window's chrome is set to dark: the
    /// USE_IMMERSIVE_DARK_MODE attribute, read back from DWM. This is
    /// the boolean the app CONTROLS - the one win/theme.rs sends - so
    /// it is the honest thing to assert. Not the title bar's luma: with
    /// "show accent colour on title bars" on, the frame is the accent,
    /// and a pixel test would be testing the desktop's settings.
    pub fn chrome_dark(&self) -> Option<bool> {
        use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};
        let mut value: i32 = -1;
        // SAFETY: out-pointer sized to the attribute's documented 4 bytes.
        let hr = unsafe {
            DwmGetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_mut(&mut value).cast(),
                4,
            )
        };
        hr.is_ok().then_some(value != 0)
    }

    /// The palette the app is painting in, from the paper it paints:
    /// the app's own `LIGHT` or `DARK` - imported, not mirrored, so the
    /// pixel checks cannot drift from the palettes they assert. `None`
    /// when the paper is neither, which is the self-test's check (rule
    /// 12: a locked desktop paints black, and that is neither).
    pub fn palette(&self) -> Result<Option<rusty_notepad::app::Theme>> {
        let paper = self.paper()?;
        Ok([rusty_notepad::app::LIGHT, rusty_notepad::app::DARK]
            .into_iter()
            .find(|t| rgb(t.paper) == paper))
    }

    /// `palette()`, as a failure when the paper is neither: for the
    /// scenarios that need the palette's OTHER colours (the status
    /// strip's) and cannot proceed without knowing which is live.
    pub fn require_palette(&self) -> Result<rusty_notepad::app::Theme> {
        let paper = self.paper()?;
        self.palette()?
            .ok_or_else(|| Failure(format!("{paper:?} is neither palette's paper")))
    }

    /// The paper colour: the pixel at the centre of the client area,
    /// which is blank in every scenario that asks.
    pub fn paper(&self) -> Result<(u8, u8, u8)> {
        let b = win::capture(self.hwnd)?;
        Ok(b.rgb(b.w / 2, b.h / 2))
    }

    /// Wait until the title carries the dirty flag. Six scenarios were
    /// each spelling this; the flag is the app's own account.
    pub fn wait_dirty(&self) -> Result<()> {
        wait_for("the title's dirty flag", secs(5), || {
            self.title().starts_with('*').then_some(())
        })
    }

    /// Wait until the dirty flag is gone - after a save, a load, a New.
    pub fn wait_clean(&self) -> Result<()> {
        wait_for("the title to lose the dirty flag", secs(5), || {
            (!self.title().starts_with('*')).then_some(())
        })
    }

    pub fn type_text(&self, s: &str) {
        win::type_text(self.hwnd, s);
    }

    /// A virtual key, as WM_KEYDOWN. For arrows, Home, End, Delete -
    /// what the app reads from `wParam`. Not for characters: those go
    /// through `type_text`, as WM_CHAR.
    pub fn key(&self, vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) {
        use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
        win::post(self.hwnd, WM_KEYDOWN, vk.0 as usize, 0);
    }

    /// A menu command by id - the same ids `app::Command::id()` mints.
    pub fn command(&self, id: u32) {
        win::command(self.hwnd, id);
    }
    /// A left press at client (x, y), physical pixels, WITHOUT the
    /// release: the start of a drag. Pair with `button_up`.
    pub fn button_down(&self, x: i32, y: i32) {
        win::button_down(self.hwnd, x, y);
    }

    /// A pointer move to client (x, y) - the body of a drag.
    pub fn mouse_move(&self, x: i32, y: i32) {
        win::mouse_move(self.hwnd, x, y);
    }

    /// A left release at client (x, y): the end of a drag.
    pub fn button_up(&self, x: i32, y: i32) {
        win::button_up(self.hwnd, x, y);
    }

    /// The window of THIS process holding the mouse capture, if any -
    /// the OS's answer (GetGUIThreadInfo), not the app's.
    pub fn capture_holder(&self) -> Option<HWND> {
        win::capture_holder(self.pid)
    }

    pub fn client_rect(&self) -> windows::Win32::Foundation::RECT {
        win::client_rect(self.hwnd)
    }

    /// Is the process still running?
    pub fn alive(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_none()
    }

    /// The process's exit code, once it has exited.
    pub fn exit_code(&mut self) -> Option<i32> {
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|s| s.code().unwrap_or(-1))
    }

    /// WM_CLOSE, WITHOUT waiting for the exit: for the path where a dirty
    /// document raises the triad and the scenario must answer it first.
    pub fn post_close(&self) {
        win::close(self.hwnd);
    }

    /// The modal dialog our process owns, once it is up.
    pub fn expect_dialog(&self, what: &str) -> Result<HWND> {
        let pid = self.pid;
        wait_for(what, secs(5), || win::dialogs(pid).into_iter().next())
    }

    /// The file-name Edit of a file dialog our process owns, once it
    /// is up - and the dialog it belongs to.
    pub fn expect_file_dialog(&self, what: &str) -> Result<(HWND, HWND)> {
        let pid = self.pid;
        wait_for(what, secs(5), || {
            let edit = win::file_dialog_edit(pid)?;
            let dialog = win::dialogs(pid).into_iter().next()?;
            Some((dialog, edit))
        })
    }

    /// Wait for the process to exit; `what` names the expectation.
    pub fn wait_exit(&mut self, what: &str) -> Result<std::process::ExitStatus> {
        wait_for(what, secs(10), || self.child.try_wait().ok().flatten())
    }

    /// WM_CLOSE, then wait for the exit. A clean document closes without
    /// asking; a dirty one raises the triad and this times out - which is
    /// the scenario's signal, not a harness bug.
    pub fn close(&mut self) -> Result<std::process::ExitStatus> {
        win::close(self.hwnd);
        self.wait_exit("the app to exit on WM_CLOSE")
    }

    /// Close a DIRTY document, answering "Don't Save" if it asks. For
    /// scenarios that end dirty and do not care how.
    pub fn discard_and_close(&mut self) -> Result<std::process::ExitStatus> {
        win::close(self.hwnd);
        let pid = self.pid;
        wait_for(
            "the app to exit or the unsaved-changes question",
            secs(5),
            || {
                if self.child.try_wait().ok().flatten().is_some() {
                    return Some(true);
                }
                win::dialogs(pid).first().map(|_| false)
            },
        )?;
        if !win::dialogs(pid).is_empty() {
            self.answer_unsaved(IDNO.0 as u32)?;
        }
        self.wait_exit("the app to exit")
    }

    /// The unsaved-changes question, answered: wait for the box, press
    /// `id` (IDYES / IDNO / IDCANCEL), wait for it to be gone. Every
    /// scenario that ends dirty goes through here.
    pub fn answer_unsaved(&self, id: u32) -> Result<()> {
        let d = self.expect_dialog("the unsaved-changes question")?;
        win::press(d, id)
    }
}

/// An `Rgba`'s first three channels, as the pixel checks spell them.
fn rgb(c: rusty_notepad::app::Rgba) -> (u8, u8, u8) {
    (c.0, c.1, c.2)
}

/// `secs(5)`: a timeout, in seconds.
pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Scenarios run ONE AT A TIME: the app is single-instance, the
/// clipboard is global, the theme is the desktop's. `cargo test` runs
/// `#[test]`s in parallel by default; this lock makes them serial, and
/// the held guard is what proves it. (`--test-threads=1` would do the
/// same from the gate's side; the lock makes it true however the test
/// is run.)
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many times each scenario runs. `RUSTY_REPEAT=10` - the plan's
/// rule 4: a timing-shaped claim is "N of N under load, written down",
/// never "it passed three times". Unset is 1. Read once, at startup.
pub fn repeat() -> usize {
    std::env::var("RUSTY_REPEAT")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

/// Run one scenario and turn a `Failure` into the test's panic - so the
/// gate sees a normal failed test, with the diagnosis as its message.
///
/// With `RUSTY_REPEAT=N`, runs it N times and reports every pass and
/// every failure, by attempt. The loop is INSIDE the serial lock: a
/// repeated scenario must not interleave with another's single-instance
/// state, any more than a single run would. The first failure panics -
/// with the attempt number in its message - because one flake in N is
/// the finding, and the point of repeating is to see it.
pub fn run(name: &str, f: fn() -> Result<()>) {
    let n = repeat();
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if n == 1 {
        eprint!("  {name}: ");
        match f() {
            Ok(()) => eprintln!("ok"),
            Err(e) => {
                eprintln!("FAIL  {e}");
                panic!("{name}: {e}");
            }
        }
        return;
    }
    eprintln!("  {name}: x{n}");
    let mut passes = 0usize;
    for attempt in 1..=n {
        eprint!("    #{attempt}: ");
        match f() {
            Ok(()) => {
                eprintln!("ok");
                passes += 1;
            }
            Err(e) => {
                eprintln!("FAIL  {e}");
                panic!("{name}: attempt {attempt}/{n}: {e} ({passes} passed before it)");
            }
        }
    }
    eprintln!("    {passes}/{n}");
}
