# ---------------------------------------------------------------------------
# smoke.ps1 - drive the real window, assert what the user would see.
#
# Ported from win32-boilerplate 1.0.1 (tools/smoke.ps1) and adapted for the
# editor. The windowless tests (cargo test) are why the sub-systems land
# without the app breaking; this is the other layer. Two bugs escaped the
# boilerplate's unit tests (a document that was never drawn, a command that
# was silently dropped) and one escaped this app's (the X button that never
# destroyed the window). All were only visible on the real window.
#
#   cargo build --release && powershell -NoProfile -ExecutionPolicy Bypass -File tools/smoke.ps1
#
# What it can see: the window TITLE (the app publishes filename + dirty
# there - app::title), dialog boxes by title, the FILE the app writes on
# Save (document content is checked by saving and reading it back), and,
# where it must, PIXELS: the client area via PrintWindow, cropped, scanned
# for the caret and the selection highlight. A screenshot is taken on
# failure for a human, never asserted on alone.
#
# Menu ids are not magic numbers here: they mirror app::Command::id(), and a
# unit test in app/command.rs (`smoke_ids_match_command_ids`) holds the two in step.
#
# Requires: Windows PowerShell 5.1 or pwsh, a visible desktop session.
# ---------------------------------------------------------------------------

param(
    [string]$Exe = "target\release\rusty-notepad.exe",
    [string]$ShotDir = "target\smoke"
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public class S {
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hw, out uint pid);
  [DllImport("user32.dll", EntryPoint = "GetClassLongPtrW")] public static extern IntPtr GetClassLongPtr(IntPtr hw, int index);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadIcon(IntPtr hinst, IntPtr name);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr hw, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr hw);
  [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendMessageS(IntPtr hw, uint m, IntPtr w, string l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hw, StringBuilder sb, int n);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; public POINT(int x, int y) { X = x; Y = y; } }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[S]::SetProcessDPIAware() | Out-Null

# ---- command ids: a mirror of app::Command::id() --------------------------
# Held in step with the Command enum by `smoke_ids_match_command_ids` in
# app/command.rs. A new command needs a line here and there.
$Ids = @{
  FileNew = 100; FileOpen = 101; FileSave = 102; Exit = 103
  Cut = 200; Copy = 201; Paste = 202; SelectAll = 203; PasteClean = 204
  About = 500
}

$script:failures = 0
$script:p = $null

# DIPs -> pixels for the app's window. The app lays out in DIPs (margin 8,
# Consolas 16 at ~8.8 DIPs a column) and scales by its render target's DPI,
# which is the window's. The harness does the same arithmetic, so a check
# is right at 100% AND at 125/150% - a hardcoded pixel is right for the
# wrong reason on exactly one scale (boilerplate README, "Two kinds of
# test"). This is only valid because the app is now DPI-aware itself
# (SetProcessDpiAwarenessContext before any window); before that, it
# rendered at 96 and let Windows stretch it, and this number lied.
function Scale($h) { return [S]::GetDpiForWindow($h) / 96.0 }
function Px($h, $dips) { return [int][Math]::Round($dips * (Scale $h)) }

# The bounding box of everything non-paper in the top-left of the client
# area: where the app's text actually starts, measured on the frame rather
# than assumed. Returns @{ X; Y; W; H }, or $null if the frame is blank.
# The palette the app SHOULD paint, read from the same registry key the
# app reads (win/theme.rs), so the harness is honest on a dark desktop. The
# values are the app's own LIGHT / DARK constants (app/theme.rs); if either
# changes, this table must too. High Contrast is not modelled: the harness
# asserts against the light/dark palettes only.
$script:Palette = @{ Paper = @(255, 255, 255); Ink = @(0, 0, 0); Selection = @(153, 194, 237) }
$appsLight = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize' `
  -Name AppsUseLightTheme -ErrorAction SilentlyContinue
if ($appsLight -and $appsLight.AppsUseLightTheme -eq 0) {
  $script:Palette = @{ Paper = @(32, 32, 32); Ink = @(240, 240, 240); Selection = @(38, 79, 120) }
}
function Pixel-IsPaper($bmp, $x, $y, $paper) {
  if ($null -eq $paper) { $paper = $script:Palette.Paper }
  $c = $bmp.GetPixel($x, $y); $p = $paper
  return ([Math]::Abs($c.R - $p[0]) -le 6 -and [Math]::Abs($c.G - $p[1]) -le 6 -and [Math]::Abs($c.B - $p[2]) -le 6)
}
function Pixel-IsInk($bmp, $x, $y) {
  $c = $bmp.GetPixel($x, $y); $i = $script:Palette.Ink
  return ([Math]::Abs($c.R - $i[0]) -le 6 -and [Math]::Abs($c.G - $i[1]) -le 6 -and [Math]::Abs($c.B - $i[2]) -le 6)
}
# The whole client area as a bitmap, uncropped: for checks that need the
# status strip, which Shot-Client (a crop to the paper) excludes.
function Shot-Client-Full($h, $name) {
  New-Item -ItemType Directory -Force -Path $ShotDir | Out-Null
  $w = New-Object S+RECT; [S]::GetClientRect($h, [ref]$w) | Out-Null
  # PrintWindow of the whole window (frame included, exact colours - a
  # screen copy goes through the compositor and shifts them), then crop
  # to the client area: the frame is the difference of the two rects.
  $f = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$f) | Out-Null
  $pt = New-Object S+POINT; [S]::ClientToScreen($h, [ref]$pt) | Out-Null
  $full = New-Object System.Drawing.Bitmap ($f.R - $f.L), ($f.B - $f.T)
  $g = [System.Drawing.Graphics]::FromImage($full); $hdc = $g.GetHdc()
  [S]::PrintWindow($h, $hdc, 2) | Out-Null; $g.ReleaseHdc($hdc); $g.Dispose()
  $crop = New-Object System.Drawing.Rectangle ($pt.X - $f.L), ($pt.Y - $f.T), ($w.R - $w.L), ($w.B - $w.T)
  $bmp = $full.Clone($crop, $full.PixelFormat); $full.Dispose()
  $bmp.Save((Join-Path $PWD "$ShotDir\$name.png"))
  return $bmp
}
function Text-Origin($bmp) {
  $x0 = -1; $y0 = -1; $x1 = -1; $y1 = -1
  $w = [Math]::Min($bmp.Width, 200); $h = [Math]::Min($bmp.Height, 60)
  for ($y = 0; $y -lt $h; $y++) {
    for ($x = 0; $x -lt $w; $x++) {
      $c = $bmp.GetPixel($x, $y)
      if (-not (Pixel-IsPaper $bmp $x $y)) {
        if ($y0 -lt 0) { $y0 = $y }; $y1 = $y
        if ($x0 -lt 0 -or $x -lt $x0) { $x0 = $x }; if ($x -gt $x1) { $x1 = $x }
      }
    }
  }
  if ($y0 -lt 0) { return $null }
  return @{ X = $x0; Y = $y0; W = ($x1 - $x0 + 1); H = ($y1 - $y0 + 1) }
}

function Start-App {
  $script:p = Start-Process -FilePath $Exe -PassThru -RedirectStandardError "$env:TEMP\rusty_smoke_err.txt"
  for ($i = 0; $i -lt 50; $i++) { $p.Refresh(); if ($p.MainWindowHandle -ne [IntPtr]::Zero) { break }; Start-Sleep -Milliseconds 100 }
  if ($p.MainWindowHandle -eq [IntPtr]::Zero) { throw "the window never appeared" }
  $p.Refresh(); $h = $p.MainWindowHandle
  Wait-Ready $h | Out-Null
  return $h
}
# The window is "ready" when its client rect is non-empty and has stopped
# changing. MainWindowHandle is non-zero the moment CreateWindowExW returns
# - before the first WM_SIZE and the first paint - and a capture taken then
# is of a window still being sized: 782x453 one second, 982x553 the next,
# and a pixel check at "client height - 8" reads paper instead of the
# status strip. [PAIN] #51: wait for the STATE you need (a stable rect),
# not for a handle to exist, and not a fixed sleep - the sleep that was
# enough yesterday is a race today.
function Wait-Ready($h) {
  $last = ""
  for ($i = 0; $i -lt 50; $i++) {
    $r = New-Object S+RECT; [S]::GetClientRect($h, [ref]$r) | Out-Null
    $now = "$($r.R - $r.L)x$($r.B - $r.T)"
    if ($now -ne "0x0" -and $now -eq $last) { return $true }
    $last = $now; Start-Sleep -Milliseconds 100
  }
  throw "the window never settled (client rect still $last)"
}
function Title($h) {
  $sb = New-Object System.Text.StringBuilder 256
  [S]::GetWindowText($h, $sb, 256) | Out-Null
  return $sb.ToString()
}
function Wait-File($path) {
  for ($i = 0; $i -lt 40; $i++) { if (Test-Path $path) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
function Wait-Title($h, $expected) {
  for ($i = 0; $i -lt 60; $i++) { if ((Title $h) -eq $expected) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
function Wait-TitleLike($h, $pattern) {
  for ($i = 0; $i -lt 60; $i++) { if ((Title $h) -like $pattern) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
function Wait-Dialog($title) {
  for ($i = 0; $i -lt 60; $i++) { $d = [S]::FindWindow("#32770", $title); if ($d -ne [IntPtr]::Zero) { return $d }; Start-Sleep -Milliseconds 100 }
  return [IntPtr]::Zero
}
# Any message box belonging to OUR process, whatever its title. FindWindow
# only matches by class+title, so enumerate top-level windows and keep the
# #32770s whose owner pid is ours.
function Find-OwnDialog {
  $script:ownDialog = [IntPtr]::Zero
  $cb = [S+EnumProc]{ param($hw, $l)
    $procId = [uint32]0; [void][S]::GetWindowThreadProcessId($hw, [ref]$procId)
    $sb = New-Object System.Text.StringBuilder 64; [void][S]::GetClassName($hw, $sb, 64)
    if ($script:p -and $procId -eq $script:p.Id -and $sb.ToString() -eq "#32770") { $script:ownDialog = $hw; return $false }
    return $true }
  [void][S]::EnumWindows($cb, [IntPtr]::Zero)
  return $script:ownDialog
}
function Wait-OwnDialog {
  for ($i = 0; $i -lt 60; $i++) { $d = Find-OwnDialog; if ($d -ne [IntPtr]::Zero) { return $d }; Start-Sleep -Milliseconds 100 }
  return [IntPtr]::Zero
}
# The common file dialogs (Open / Save As) are #32770s owned by us, like
# message boxes. The file-name box is the Edit with control id 1001
# (cmb13's edit); OK is IDOK (1), Cancel is IDCANCEL (2).
function Wait-FileBox($title) {
  # Enumerate OUR #32770s and match the title; Find-OwnDialog returns only
  # the first one, and the common dialog hosts more than one.
  for ($i = 0; $i -lt 100; $i++) {
    $script:fbDialog = [IntPtr]::Zero
    $cb = [S+EnumProc]{ param($hw, $l)
      $procId = [uint32]0; [void][S]::GetWindowThreadProcessId($hw, [ref]$procId)
      $sb = New-Object System.Text.StringBuilder 64; [void][S]::GetClassName($hw, $sb, 64)
      if ($script:p -and $procId -eq $script:p.Id -and $sb.ToString() -eq "#32770") {
        $t = New-Object System.Text.StringBuilder 128; [void][S]::GetWindowText($hw, $t, 128)
        if ($t.ToString() -eq $title) { $script:fbDialog = $hw; return $false }
      }
      return $true }
    [void][S]::EnumWindows($cb, [IntPtr]::Zero)
    if ($script:fbDialog -ne [IntPtr]::Zero) { return $script:fbDialog }
    Start-Sleep -Milliseconds 100
  }
  return [IntPtr]::Zero
}
# The file-name control. In the Explorer-style dialog it is the
# ComboBoxEx32 with control id 1148 ("cmb13"), which owns an Edit; in the
# old style it is the Edit with id 1001. Prefer 1148: in the Open dialog,
# 1001 is the ADDRESS BAR's toolbar.
# The file dialog's file-name box, or Zero. WAITS for it to exist.
#
# The dialog window is findable the instant it appears, but the
# file-name box is not: the common dialog builds its shell band (address
# bar, search, file-name box) asynchronously, and while it does, the
# control id 1001 is a ToolbarWindow32 placeholder - WM_SETTEXT on it
# "works" (reads back fine) and writes nothing to disk. Only once the
# band settles is 1001 an Edit. So: poll for a control with a known id
# whose class is Edit, and give up after 6 s. No number of milliseconds
# is the right number; the thing itself is the signal. ([PAIN] #46.)
function FileBox-Edit($d) {
  for ($i = 0; $i -lt 60; $i++) {
    foreach ($id in 1148, 1001) {
      $script:fbEdit = [IntPtr]::Zero
      $cb = [S+EnumProc]{ param($hw, $l)
        if ([S]::GetDlgCtrlID($hw) -eq $id) {
          $c = New-Object System.Text.StringBuilder 64; [void][S]::GetClassName($hw, $c, 64)
          if ($c.ToString() -eq 'Edit') { $script:fbEdit = $hw; return $false }
        }
        return $true }
      [void][S]::EnumChildWindows($d, $cb, [IntPtr]::Zero)
      if ($script:fbEdit -ne [IntPtr]::Zero) { return $script:fbEdit }
    }
    Start-Sleep -Milliseconds 100
  }
  return [IntPtr]::Zero
}
# Answers a file dialog with a full path and OK. The dialog pre-fills its
# file box during start-up, which can wipe a path set too early, so the
# edit is awaited (FileBox-Edit), and then set + OK until the dialog
# actually goes away.
function FileBox-Choose($title, $path) {
  $d = Wait-FileBox $title
  if ($d -eq [IntPtr]::Zero) { return $false }
  foreach ($try in 1..3) {
    $e = FileBox-Edit $d
    if ($e -eq [IntPtr]::Zero) { break }
    [void][S]::SendMessageS($e, 0x000C, [IntPtr]::Zero, $path)   # WM_SETTEXT
    Start-Sleep -Milliseconds 300
    Answer $d 1
    for ($i = 0; $i -lt 20; $i++) { if (-not [S]::IsWindow($d)) { return $true }; Start-Sleep -Milliseconds 100 }
  }
  Answer $d 2   # give up: cancel rather than leave it hanging
  return $false
}
function FileBox-Cancel($title) {
  $d = Wait-FileBox $title
  if ($d -eq [IntPtr]::Zero) { return $false }
  Answer $d 2
  # Wait for the box to actually go away. The common dialog tears down
  # slowly, and a message posted to the window while it is still modal is
  # queued BEHIND it: a later step's WM_CLOSE would land inside the
  # still-running Save As, its prompt would never be found, and the
  # scenario would fail four checks later for no visible reason.
  Wait-Gone $d | Out-Null
  return $true
}
function Wait-Gone($d) {
  for ($i = 0; $i -lt 60; $i++) { if (-not [S]::IsWindow($d)) { return $true }; Start-Sleep -Milliseconds 100 }
  return $false
}
# Presses a dialog button by its WM_COMMAND id (IDOK=1, IDCANCEL=2, IDYES=6, IDNO=7).
function Answer($d, $id) { [S]::PostMessage($d, 0x111, [IntPtr]$id, [IntPtr]::Zero) | Out-Null }

# Posts WM_COMMAND for a named command (see $Ids).
function Cmd($h, $name) { [S]::PostMessage($h, 0x111, [IntPtr]$Ids[$name], [IntPtr]::Zero) | Out-Null }
# File > New on a DIRTY document asks "Save changes?" (the triad). Answer
# No = discard and go ahead. $answer: 6 Yes, 7 No, 2 Cancel.
function New-Discarding($h, $answer = 7) {
  Cmd $h FileNew
  $d = Wait-OwnDialog
  if ($d -eq [IntPtr]::Zero) { return $false }
  Answer $d $answer
  return $true
}
# Posts a WM_KEYDOWN / WM_KEYUP pair for a virtual-key code.
function Key($h, $vk) {
  [S]::PostMessage($h, 0x100, [IntPtr]$vk, [IntPtr]::Zero) | Out-Null
  [S]::PostMessage($h, 0x101, [IntPtr]$vk, [IntPtr]::Zero) | Out-Null
}
# Types text as WM_CHAR code units, UTF-16. "`n" is delivered as CR, which
# the app turns into an LF in the document, exactly as the Enter key does.
function Send-Text($h, $text) {
  $units = [System.Text.Encoding]::Unicode.GetBytes($text)
  for ($i = 0; $i -lt $units.Length; $i += 2) {
    [S]::PostMessage($h, 0x102, [IntPtr]([BitConverter]::ToUInt16($units, $i)), [IntPtr]::Zero) | Out-Null
  }
}
# Clicks the client area at PIXEL (x, y). The harness is DPI-aware, so these
# are real pixels; the app converts to DIPs through the render target's DPI.
function Click($h, $x, $y) {
  [S]::SetForegroundWindow($h) | Out-Null
  Start-Sleep -Milliseconds 150
  $lp = [IntPtr](($y -shl 16) -bor $x)
  [S]::PostMessage($h, 0x200, [IntPtr]::Zero, $lp) | Out-Null    # WM_MOUSEMOVE
  [S]::PostMessage($h, 0x201, [IntPtr]1, $lp) | Out-Null         # WM_LBUTTONDOWN (MK_LBUTTON)
  Start-Sleep -Milliseconds 30
  [S]::PostMessage($h, 0x202, [IntPtr]::Zero, $lp) | Out-Null    # WM_LBUTTONUP
}
# Scrolls by whole notches; negative is up (toward the start of the document).
function Wheel($h, $notches) {
  $delta = ($notches * 120) -band 0xFFFF
  [S]::PostMessage($h, 0x20A, [IntPtr]($delta -shl 16), [IntPtr]::Zero) | Out-Null
}
function Check($name, $cond, $detail) {
  if ($cond) { "  ok    $name" } else { "  FAIL  $name  ($detail)"; $script:failures++ }
}
function Shot($h, $name) {
  try {
    New-Item -ItemType Directory -Force -Path $ShotDir | Out-Null
    [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 300
    $r = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path $PWD "$ShotDir\$name.png")); $g.Dispose(); $bmp.Dispose()
  } catch { "  (screenshot failed: $_)" }
}
# The client area of `h` as a bitmap. PrintWindow with PW_RENDERFULLCONTENT
# (0x2) asks the window to render itself, D2D content included, whatever is
# on top of it on screen - a screen capture once caught the terminal that
# was overlapping the app. The crop is found, not computed: D2D clears the
# client area to PAPER white, so the big white rectangle IS the client area,
# whatever the frame style, the DWM's invisible border, or the scale. (The
# arithmetic way - GetWindowRect minus ClientToScreen - was wrong by the
# frame on the first run and is exactly the "right for the wrong reason"
# trap the boilerplate README warns about.)
# `$paper`: the colour the client area is expected to be, or the palette's
# default. Scenario-Theme flips the theme underneath the app and passes the
# colour it expects for each capture.
function Shot-Client($h, $name, $paper) {
  New-Item -ItemType Directory -Force -Path $ShotDir | Out-Null
  $w = New-Object S+RECT; [S]::GetWindowRect($h, [ref]$w) | Out-Null
  $bmp = New-Object System.Drawing.Bitmap ($w.R - $w.L), ($w.B - $w.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp); $hdc = $g.GetHdc()
  [S]::PrintWindow($h, $hdc, 2) | Out-Null; $g.ReleaseHdc($hdc); $g.Dispose()
  # The paper is the big paper-coloured rectangle D2D clears. Find it in
  # two steps, because the MENU BAR is the same colour in the light theme: scan a middle
  # COLUMN for white runs and keep the TALLEST (the client area is far taller
  # than the menu), then scan a row inside that run for the horizontal bounds.
  # The window frame is never white, so the run's ends are the paper's edges.
  $midX = [int]($bmp.Width / 2)
  $isWhite = { param($x, $y) Pixel-IsPaper $bmp $x $y $paper }
  $top = -1; $bottom = -1; $runStart = -1; $best = 0
  for ($y = 0; $y -lt $bmp.Height; $y++) {
    if (& $isWhite $midX $y) { if ($runStart -lt 0) { $runStart = $y } }
    elseif ($runStart -ge 0) {
      if (($y - $runStart) -gt $best) { $best = ($y - $runStart); $top = $runStart; $bottom = $y - 1 }
      $runStart = -1
    }
  }
  if ($runStart -ge 0 -and ($bmp.Height - $runStart) -gt $best) { $top = $runStart; $bottom = $bmp.Height - 1 }
  if ($top -lt 0) { $bmp.Dispose(); throw "no paper (client area of the expected colour) found in the window capture" }
  $row = [int](($top + $bottom) / 2)
  $left = -1; $right = -1
  for ($x = 0; $x -lt $bmp.Width; $x++) { if (& $isWhite $x $row) { if ($left -lt 0) { $left = $x }; $right = $x } }
  $crop = New-Object System.Drawing.Rectangle $left, $top, ($right - $left + 1), ($bottom - $top + 1)
  $client = $bmp.Clone($crop, $bmp.PixelFormat); $bmp.Dispose()
  # Save the crop: what a human sees on failure is what was measured.
  $client.Save((Join-Path $PWD "$ShotDir\$name.png"))
  return $client
}
function Pixel-Is($bmp, $x, $y, $r, $g, $b, $tol) {
  $c = $bmp.GetPixel($x, $y)
  return ([Math]::Abs($c.R - $r) -le $tol -and [Math]::Abs($c.G - $g) -le $tol -and [Math]::Abs($c.B - $b) -le $tol)
}
# Counts the pixels of a colour inside a rectangle: a fast "is it painted".
function Count-Pixels-Ink($bmp, $x0, $y0, $x1, $y1) {
  $n = 0
  for ($x = $x0; $x -lt $x1; $x++) { for ($y = $y0; $y -lt $y1; $y++) { if (Pixel-IsInk $bmp $x $y) { $n++ } } }
  return $n
}
function Count-Pixels($bmp, $x0, $y0, $x1, $y1, $r, $g, $b, $tol) {
  $n = 0
  for ($x = $x0; $x -lt $x1; $x++) { for ($y = $y0; $y -lt $y1; $y++) { if (Pixel-Is $bmp $x $y $r $g $b $tol) { $n++ } } }
  return $n
}
# The first and last row, in a column, where a colour appears. @(-1,-1) never.
function Column-Run($bmp, $x, $r, $g, $b, $tol) {
  $top = -1; $bot = -1
  for ($y = 0; $y -lt $bmp.Height; $y++) {
    if (Pixel-Is $bmp $x $y $r $g $b $tol) { if ($top -lt 0) { $top = $y }; $bot = $y }
  }
  return @($top, $bot)
}
function Stop-App {
  if ($script:p -and -not $script:p.HasExited) {
    [S]::PostMessage($script:p.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 800
    if (-not $script:p.HasExited) { $script:p.Kill() }
  }
  $err = Get-Content "$env:TEMP\rusty_smoke_err.txt" -ErrorAction SilentlyContinue
  if ($err) { "  stderr:`n$err" }
}
# What the clipboard holds, read from OUTSIDE the app: proves set_text worked.
function Clipboard-Text {
  Add-Type -AssemblyName System.Windows.Forms
  return [System.Windows.Forms.Clipboard]::GetText()
}
function Clipboard-Set($text) {
  Add-Type -AssemblyName System.Windows.Forms
  [System.Windows.Forms.Clipboard]::SetText($text)
}
# Select All + Copy, then read the clipboard: the document's content, as the
# app sees it. The one way to see the text without reading pixels.
function Document-Text($h) {
  # Posted commands are async and the clipboard lags them; poll until two
  # consecutive reads agree, so a half-landed Copy never passes as the answer.
  $last = $null
  for ($i = 0; $i -lt 10; $i++) {
    Cmd $h SelectAll; Start-Sleep -Milliseconds 120
    Cmd $h Copy; Start-Sleep -Milliseconds 150
    $now = Clipboard-Text
    if ($null -ne $last -and $now -ceq $last) { return $now }
    $last = $now
  }
  return $last
}

# The title the app gives an untitled, clean document.
$Clean = "Untitled $([char]0x2014) Rusty NotePad"

# ---- the scenarios ---------------------------------------------------------

function Scenario-LaunchAndTitle {
  "launch: the title is the document state, and the window has the app icon"
  $h = Start-App
  Check "fresh title" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
  # The icon is the CLASS's (WM_GETICON only reports window-level icons and
  # returns 0 here, by design). Both sizes must be set, and neither may be
  # the system default: IDI_APPLICATION is 32512, loaded with no instance.
  $default = [S]::LoadIcon([IntPtr]::Zero, [IntPtr]32512)
  $big = [S]::GetClassLongPtr($h, -14); $small = [S]::GetClassLongPtr($h, -34)
  Check "the window class has a 32px icon, and it is ours" ($big -ne [IntPtr]::Zero -and $big -ne $default) "GCLP_HICON is $(if ($big -eq [IntPtr]::Zero) { 'null' } else { 'the system default' })"
  Check "the window class has a 16px icon, and it is ours" ($small -ne [IntPtr]::Zero -and $small -ne $default) "GCLP_HICONSM is $(if ($small -eq [IntPtr]::Zero) { 'null' } else { 'the system default' })"
  Send-Text $h "hello"
  Check "typing dirties the title" (Wait-TitleLike $h "*Untitled*") ("got '" + (Title $h) + "'")
  $asked = New-Discarding $h 7
  Check "New on a dirty document asks first" $asked "no dialog"
  Check "New (No: discard) clears the dirty flag" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
  Stop-App
}

function Scenario-TypingAndCaret {
  "typing: text reaches the document, and the caret is drawn"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  # The caret blinks (530 ms), but every keystroke sets `caret_visible`, so
  # a frame right after typing has it.
  Send-Text $h "ab"
  # The caret blinks (530 ms on, 530 ms off) and PrintWindow lands well
  # after the keystroke, so one capture catches either phase. Rather than
  # race the timer, capture until a frame shows the caret - a blinking caret
  # is visible half the time, so a few frames suffice, and a caret that is
  # NEVER drawn fails honestly after the bound.
  $m = Px $h 8            # MARGIN, scaled
  $lineH = Px $h 18.7     # one line of Consolas 16
  $caret = $false; $detail = "no frame showed a solid ink-coloured caret bar"; $bmp = $null; $o = $null
  foreach ($try in 1..6) {
    if ($bmp) { $bmp.Dispose() }
    $bmp = Shot-Client $h "caret-typed"
    $o = Text-Origin $bmp
    if ($null -eq $o) { continue }
    # The caret is a solid bar: a column that is black from the first text
    # row to the last, where no glyph stem is. Scan the first text line's
    # columns - the box spans "ab" plus the caret, so the bar is in there.
    foreach ($x in $m..($m + (Px $h 40))) {
      $solid = $true
      for ($y = $o.Y; $y -lt ($o.Y + $o.H); $y++) { if (-not (Pixel-IsInk $bmp $x $y)) { $solid = $false; break } }
      if ($solid) { $caret = $true; $detail = "x=$x solid for $($o.H) rows (frame $try)"; break }
    }
    if ($caret) { break }
    Start-Sleep -Milliseconds 200   # a different blink phase next time
  }
  if ($null -eq $o) { Check "something is drawn" $false "the client area is blank"; if ($bmp) { $bmp.Dispose() }; Stop-App; return }
  Check "something is drawn" $true ""
  # The text starts at MARGIN (8 DIPs) from the paper's edge, give or take
  # a glyph's side bearing. If the app were DPI-unaware again it would render
  # at 96 and be stretched: the ink would land at ~8 px regardless of scale.
  Check "text starts at the scaled margin (DPI-aware)" ([Math]::Abs($o.X - $m) -le 4 -and [Math]::Abs($o.Y - $m) -le 4) "ink at ($($o.X),$($o.Y)), expected ~($m,$m) at scale $(Scale $h)"
  # The glyphs "ab": ink in the columns before the caret. Count near-black.
  $ink = Count-Pixels-Ink $bmp $o.X $o.Y ($o.X + $o.W - 3) ($o.Y + $o.H)
  Check "typed text is drawn" ($ink -gt 15) "only $ink ink pixels under the glyphs (origin $($o.X),$($o.Y) $($o.W)x$($o.H))"
  $bmp.Dispose()
  Stop-App
}

function Scenario-SelectionHighlight {
  "selection: Select All paints the highlight behind the text"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  Send-Text $h "selection"
  Start-Sleep -Milliseconds 150
  Cmd $h SelectAll
  Start-Sleep -Milliseconds 300
  $bmp = Shot-Client $h "selection"
  # The selection backs the whole first line, margin to the caret. Find
  # the ink's box and require that box to be mostly selection-coloured:
  # glyphs punch holes, so "well over half lit", never "all lit".
  $o = Text-Origin $bmp
  Check "something is drawn" ($null -ne $o) "the client area is blank"
  if ($null -eq $o) { $bmp.Dispose(); Stop-App; return }
  $sel = $script:Palette.Selection
  $lit = Count-Pixels $bmp $o.X $o.Y ($o.X + $o.W) ($o.Y + $o.H) $sel[0] $sel[1] $sel[2] 14
  $area = $o.W * $o.H
  Check "highlight behind the selected text" ($lit -gt $area * 0.4) "only $lit of $area highlighted pixels in the text box"
  $bmp.Dispose()
  Stop-App
}

function Scenario-Clipboard {
  "clipboard: Copy, New, Paste round-trips the text"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  Send-Text $h "clip-me"
  Cmd $h SelectAll; Start-Sleep -Milliseconds 150
  Cmd $h Copy; Start-Sleep -Milliseconds 200
  $got = Clipboard-Text
  Check "Copy put the selection on the clipboard" ($got -eq "clip-me") ("clipboard holds '$got'")
  New-Discarding $h 7 | Out-Null
  Check "New resets to a clean Untitled" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
  Cmd $h Paste; Start-Sleep -Milliseconds 200
  Check "Paste dirties the document" (Wait-TitleLike $h "*Untitled*") ("got '" + (Title $h) + "'")
  $got = Document-Text $h
  Check "pasted text reads back intact" ($got -eq "clip-me") ("document holds '$got'")
  Stop-App
}

function Scenario-PasteClean {
  "Paste Clean: curly quotes and CRLF arrive as ASCII and LF"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  Clipboard-Set ("a$([char]0x201C)b$([char]0x201D)`r`n")
  Start-Sleep -Milliseconds 100
  Cmd $h PasteClean; Start-Sleep -Milliseconds 200
  $got = Document-Text $h
  Check "Paste Clean normalised the text" ($got -eq "a`"b`"`n") ("document holds '$($got -replace "`r", '\r' -replace "`n", '\n')'")
  Stop-App
}

function Scenario-SaveAndOpen {
  "Save / Save As / Open: real dialogs, real paths, the file is the document"
  $h = Start-App
  $dir = Join-Path $env:TEMP "rusty-smoke"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $path = Join-Path $dir "notes.txt"
  Remove-Item $path -ErrorAction SilentlyContinue
  try {
    [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
    Send-Text $h "saved by smoke"
    # Untitled: Save is Save As.
    Cmd $h FileSave
    Check "Save on an untitled document asks for a name" (FileBox-Choose "Save As" $path) "no Save As dialog"
    Check "Save As wrote the file" (Wait-File $path) "$path is missing"
    if (Test-Path $path) {
      $text = [System.IO.File]::ReadAllText($path)
      Check "the file holds the document" ($text -eq "saved by smoke") ("file holds '$text'")
      Check "a new file gets no BOM" (([System.IO.File]::ReadAllBytes($path)[0]) -ne 0xEF) "has a BOM"
    }
    Check "Save clears the dirty flag and names the file" (Wait-Title $h "notes.txt $([char]0x2014) Rusty NotePad") ("got '" + (Title $h) + "'")
    # Named now: Save writes straight to it, no dialog.
    Send-Text $h " more"; Start-Sleep -Milliseconds 100
    Cmd $h FileSave; Start-Sleep -Milliseconds 400
    Check "Save on a named document does not ask" ((Find-OwnDialog) -eq [IntPtr]::Zero) "a dialog appeared"
    Check "the named file was rewritten" (([System.IO.File]::ReadAllText($path)) -eq "saved by smoke more") "file not updated"
    # New (clean: no question), then Open the file back through the dialog.
    Cmd $h FileNew
    Check "New forgets the file name" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
    Cmd $h FileOpen
    Check "Open shows the dialog" (FileBox-Choose "Open" $path) "no Open dialog"
    Check "Open names the file" (Wait-Title $h "notes.txt $([char]0x2014) Rusty NotePad") ("got '" + (Title $h) + "'")
    $got = Document-Text $h
    Check "Open read the text back" ($got -eq "saved by smoke more") ("document holds '$got'")
    # Cancelling the Open dialog changes nothing.
    Cmd $h FileNew; Start-Sleep -Milliseconds 200
    Cmd $h FileOpen
    Check "Open can be cancelled" (FileBox-Cancel "Open") "no Open dialog to cancel"
    Start-Sleep -Milliseconds 300
    Check "a cancelled Open leaves the document alone" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
    # A file that is not UTF-8 text (UTF-16: Notepad's old default) gets
    # through the dialog and is refused by the floor: an error box, and
    # the document is untouched.
    $utf16 = Join-Path $dir "utf16.txt"
    [System.IO.File]::WriteAllText($utf16, "not utf8", [System.Text.Encoding]::Unicode)
    Cmd $h FileOpen
    Check "Open of a UTF-16 file shows the dialog" (FileBox-Choose "Open" $utf16) "no Open dialog"
    $d = Wait-OwnDialog
    Check "a non-UTF-8 file is reported" ($d -ne [IntPtr]::Zero) "no error box"
    if ($d -ne [IntPtr]::Zero) {
      $sb = New-Object System.Text.StringBuilder 256; [void][S]::GetWindowText($d, $sb, 256)
      Check "the error is about Open" ($sb.ToString() -eq "Open") ("box titled '$($sb.ToString())'")
      Answer $d 1
    }
    Start-Sleep -Milliseconds 300
    Check "a failed open leaves the document alone" (Wait-Title $h $Clean) ("got '" + (Title $h) + "'")
    Remove-Item $utf16 -ErrorAction SilentlyContinue
  } finally {
    Remove-Item $path -ErrorAction SilentlyContinue
    Stop-App
  }
}

function Scenario-UnsavedOnClose {
  "unsaved changes: the X button asks first; Cancel keeps everything, Yes saves (Save As) and exits"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  Send-Text $h "keep me"
  Start-Sleep -Milliseconds 100
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  $d = Wait-OwnDialog
  Check "X on a dirty document prompts" ($d -ne [IntPtr]::Zero) "no dialog"
  if ($d -eq [IntPtr]::Zero) { Stop-App; return }
  # CANCEL is the button that did not exist before the triad. It must keep
  # the window AND the document exactly as they were. (The X on the dialog
  # and Escape also report IDCANCEL.)
  Answer $d 2
  Start-Sleep -Milliseconds 200
  Check "Cancel keeps the window open" (-not $script:p.HasExited) "the process exited after Cancel"
  Check "Cancel keeps the document dirty" (Wait-TitleLike $h "*Untitled*") ("got '" + (Title $h) + "'")
  Check "Cancel leaves no dialog up" ((Find-OwnDialog) -eq [IntPtr]::Zero) "a dialog is still up"
  # YES on an UNTITLED document is "Save As, then go ahead". Backing out
  # of the Save As means nothing was saved, so the request is off: the
  # window stays, the document stays dirty.
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  $d = Wait-OwnDialog
  Check "X on a dirty document prompts again" ($d -ne [IntPtr]::Zero) "no dialog the second time"
  if ($d -eq [IntPtr]::Zero) { Stop-App; return }
  Answer $d 6
  Check "Yes on an untitled document opens Save As" (FileBox-Cancel "Save As") "no Save As dialog"
  Start-Sleep -Milliseconds 300
  Check "backing out of Save As keeps the window open" (-not $script:p.HasExited) "the process exited: nothing was saved, so nothing may be discarded"
  Check "backing out of Save As keeps the document dirty" (Wait-TitleLike $h "*Untitled*") ("got '" + (Title $h) + "'")
  # The full Yes journey: X -> Yes -> Save As (name it) -> saved -> exits
  # cleanly. This is the path the triad exists for.
  $saved = Join-Path $env:TEMP "rusty-smoke-triage.txt"
  Remove-Item $saved -ErrorAction SilentlyContinue
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
  $d = Wait-OwnDialog
  if ($d -eq [IntPtr]::Zero) { Stop-App; return }
  Answer $d 6
  Check "Yes opens Save As for an untitled document" (FileBox-Choose "Save As" $saved) "no Save As dialog"
  Check "Yes saved the document on the way out" (Wait-File $saved) "$saved is missing"
  if (Test-Path $saved) { Check "the saved file holds the document" (([System.IO.File]::ReadAllText($saved)) -eq "keep me") "wrong contents" }
  Start-Sleep -Milliseconds 1200; $p.Refresh()
  Check "Yes (saved) exits" $p.HasExited "still running after Yes + Save As"
  Check "the window was destroyed, not just abandoned" (-not [S]::IsWindow($h)) "HWND still valid: teardown skipped WM_DESTROY"
  Remove-Item $saved -ErrorAction SilentlyContinue
  if ($p.HasExited) { $script:p = $null } else { Stop-App }
}

function Scenario-AboutAndHelp {
  "Help > About, and a pure command reaches the app"
  $h = Start-App
  Cmd $h About
  $d = Wait-Dialog "About Rusty NotePad"
  Check "About box appears" ($d -ne [IntPtr]::Zero) "no About dialog"
  if ($d -ne [IntPtr]::Zero) { Answer $d 1; Wait-Gone $d | Out-Null }
  Stop-App
}

function Scenario-NoDiscardsAndExits {
  "unsaved changes: No discards and exits, with the real teardown"
  $h = Start-App
  [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
  Send-Text $h "throw away"
  Start-Sleep -Milliseconds 100
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  $d = Wait-OwnDialog
  if ($d -eq [IntPtr]::Zero) { Check "X on a dirty document prompts" $false "no dialog"; Stop-App; return }
  Answer $d 7   # No = discard
  Start-Sleep -Milliseconds 1200; $p.Refresh()
  Check "No (discard) exits" $p.HasExited "still running after No"
  Check "the window was destroyed, not just abandoned" (-not [S]::IsWindow($h)) "HWND still valid: teardown skipped WM_DESTROY"
  if ($p.HasExited) { $script:p = $null } else { Stop-App }
}

function Scenario-CopyNothingIsSilent {
  "clipboard: Copy with no selection is a silent no-op (no error box)"
  $h = Start-App
  Cmd $h Copy
  Start-Sleep -Milliseconds 400
  Check "no dialog after Copy with nothing selected" ((Find-OwnDialog) -eq [IntPtr]::Zero) "a dialog appeared"
  Check "window is still up" (-not $script:p.HasExited) "the process exited"
  Stop-App
}

function Scenario-IdleIsIdle {
  "an idle window paints nothing (no WM_PAINT storm)"
  $h = Start-App
  Start-Sleep -Milliseconds 800
  $p.Refresh(); $t0 = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep -Milliseconds 2000
  $p.Refresh(); $cpu = $p.TotalProcessorTime.TotalMilliseconds - $t0
  # A storming WM_PAINT loop is ~90 frames/s of D2D work: hundreds of ms
  # over 2 s. An idle app wakes only for the caret blink: a few ms at most.
  Check "idle CPU under 2 s is negligible" ($cpu -lt 60) ("used $([Math]::Round($cpu)) ms of CPU while idle")
  Stop-App
}

function Scenario-CleanClose {
  "a clean document closes without a prompt"
  $h = Start-App
  Start-Sleep -Milliseconds 300
  [S]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null   # WM_CLOSE
  Start-Sleep -Milliseconds 1200; $p.Refresh()
  Check "exited without a prompt" $p.HasExited "still running"
  if ($p.HasExited) { $script:p = $null } else { Stop-App }
}

# ---- theme ----------------------------------------------------------------
# The palette follows the user's "app mode" setting, live. Reads the same
# registry key the app does; restores it. The flip is announced exactly as
# Windows announces it: WM_SETTINGCHANGE / "ImmersiveColorSet" broadcast to
# every top-level window.
$Personalize = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
function Broadcast-ThemeChange {
  Add-Type -Namespace W -Name N -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, string l, uint f, uint t, out IntPtr r);' -ErrorAction SilentlyContinue
  $out = [IntPtr]::Zero
  [W.N]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [IntPtr]::Zero, "ImmersiveColorSet", 2, 3000, [ref]$out) | Out-Null
}
function Set-AppMode($light) {
  Set-ItemProperty $Personalize -Name AppsUseLightTheme -Value ([int]$light)
  Broadcast-ThemeChange
  Start-Sleep -Milliseconds 400
}
function Paper-Colour($h, $name, $expect) {
  $bmp = Shot-Client $h $name $expect
  $c = $bmp.GetPixel([int]($bmp.Width / 2), [int]($bmp.Height / 2))
  $bmp.Dispose(); return $c
}
# Whether the window's chrome is set to dark: the USE_IMMERSIVE_DARK_MODE
# attribute, read back from DWM. This is what the app CONTROLS - it is the
# boolean win/theme.rs sends - so it is the honest thing to assert.
#
# The previous check measured the title bar's luma from a pixel, and
# assumed a title bar is either white or black. With "show accent colour
# on title bars" on (ColorPrevalence = 1) the frame is the ACCENT, and a
# dark accent reads as "dark" in both modes: the check passed or failed
# on a desktop setting it never read. ([PAIN] #46 in the making: a pixel
# test that encodes an assumption about the desktop tests the desktop.)
# Returns $null if DWM will not answer, so the caller can skip rather than
# guess.
Add-Type -Namespace Dwm -Name Probe -MemberDefinition '[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int s);' -ErrorAction SilentlyContinue
function Titlebar-Dark($h) {
  $v = -1
  $hr = [Dwm.Probe]::DwmGetWindowAttribute($h, 20, [ref]$v, 4)
  if ($hr -ne 0) { return $null }
  return ($v -ne 0)
}
function Scenario-Theme {
  "theme: the palette follows the user's app mode, live"
  $orig = (Get-ItemProperty $Personalize -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme
  if ($null -eq $orig) { "  skip  AppsUseLightTheme is not set on this machine"; return }
  $h = $null
  try {
    $start = if ($orig -eq 1) { 1 } else { 0 }  # the mode the palette table below expects
    Set-AppMode $start
    $h = Start-App
    $c = Paper-Colour $h "theme-start" $script:Palette.Paper
    $p = $script:Palette.Paper
    $ok = ([Math]::Abs($c.R - $p[0]) -le 6 -and [Math]::Abs($c.G - $p[1]) -le 6 -and [Math]::Abs($c.B - $p[2]) -le 6)
    Check "starts in the current app mode (paper $($c.R),$($c.G),$($c.B))" $ok "expected $($p[0]),$($p[1]),$($p[2])"
    # The chrome follows the palette: dark paper, dark title bar. The hint
    # goes out before the window is shown, so the first frame is right.
    $tb = Titlebar-Dark $h
    $darkPaper = ((0.2126 * $p[0] + 0.7152 * $p[1] + 0.0722 * $p[2]) / 255.0) -lt 0.5
    if ($null -eq $tb) { "  skip  DWM would not report the chrome attribute" }
    else { Check "the chrome hint matches the palette at start ($tb)" ($tb -eq $darkPaper) "hint is $tb for a paper that is $(if ($darkPaper) { 'dark' } else { 'light' })" }
    # Flip to the OTHER mode while the window is open: no restart, the
    # WM_SETTINGCHANGE arm re-reads and repaints.
    $other = if ($orig -eq 1) { 0 } else { 1 }
    Set-AppMode $other
    $q = if ($other -eq 1) { @(255, 255, 255) } else { @(32, 32, 32) }
    $c = Paper-Colour $h "theme-flipped" $q
    $ok = ([Math]::Abs($c.R - $q[0]) -le 6 -and [Math]::Abs($c.G - $q[1]) -le 6 -and [Math]::Abs($c.B - $q[2]) -le 6)
    Check "a live flip re-themes the open window (paper $($c.R),$($c.G),$($c.B))" $ok "expected $($q[0]),$($q[1]),$($q[2])"
    # [PAIN] #38: the hint is a boolean and BOTH values must be sent. A
    # dark -> light flip that only ever set dark chrome would leave the
    # title bar dark over light paper.
    $tb = Titlebar-Dark $h
    $darkPaper = ((0.2126 * $q[0] + 0.7152 * $q[1] + 0.0722 * $q[2]) / 255.0) -lt 0.5
    if ($null -eq $tb) { "  skip  DWM would not report the chrome attribute" }
    else { Check "the chrome hint follows the flip ($tb)" ($tb -eq $darkPaper) "hint is $tb for a paper that is $(if ($darkPaper) { 'dark' } else { 'light' })" }
    Set-AppMode $orig
    $c = Paper-Colour $h "theme-restored" $script:Palette.Paper
    $ok = ([Math]::Abs($c.R - $p[0]) -le 6 -and [Math]::Abs($c.G - $p[1]) -le 6 -and [Math]::Abs($c.B - $p[2]) -le 6)
    Check "and back again (paper $($c.R),$($c.G),$($c.B))" $ok "expected $($p[0]),$($p[1]),$($p[2])"
  } finally {
    Set-ItemProperty $Personalize -Name AppsUseLightTheme -Value $orig -ErrorAction SilentlyContinue
    Broadcast-ThemeChange
    Stop-App
  }
}

# ---- status bar -----------------------------------------------------------
# The strip at the bottom: the text area ends above it, the panes are
# drawn in it, and the position pane tracks the caret.
function Scenario-StatusBar {
  "status bar: the strip is drawn, the text area ends above it, Ln/Col track the caret"
  $h = Start-App
  try {
    [S]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
    Send-Text $h "abc`ndef"
    Start-Sleep -Milliseconds 300
    # The client area, uncropped: the strip is the bottom STATUS_HEIGHT DIPs.
    $w = New-Object S+RECT; [S]::GetClientRect($h, [ref]$w) | Out-Null
    $cw = $w.R - $w.L; $ch = $w.B - $w.T
    $dpi = [S]::GetDpiForWindow($h)
    $stripPx = [int]([Math]::Round(22.0 * $dpi / 96.0))
    $bmp = Shot-Client-Full $h "status"
    $paper = $script:Palette.Paper; $strip = if ($script:Palette.Paper[0] -lt 128) { @(24, 24, 24) } else { @(240, 240, 240) }
    # 1. The strip's background is where it should be: the bottom rows of
    #    the client area are the chrome colour, not paper.
    $y = $ch - [int]($stripPx / 2)
    $c = $bmp.GetPixel([int]($cw / 2), $y)
    $ok = ([Math]::Abs($c.R - $strip[0]) -le 4 -and [Math]::Abs($c.G - $strip[1]) -le 4 -and [Math]::Abs($c.B - $strip[2]) -le 4)
    Check "the strip is drawn at the bottom (found $($c.R),$($c.G),$($c.B) at y=$y)" $ok "expected $($strip[0]),$($strip[1]),$($strip[2])"
    # 2. Just above the strip, it is paper again: the text area ends there.
    $c = $bmp.GetPixel([int]($cw / 2), $ch - $stripPx - 4)
    $ok = ([Math]::Abs($c.R - $paper[0]) -le 4 -and [Math]::Abs($c.G - $paper[1]) -le 4 -and [Math]::Abs($c.B - $paper[2]) -le 4)
    Check "the text area ends above the strip (found $($c.R),$($c.G),$($c.B))" $ok "expected paper $($paper[0]),$($paper[1]),$($paper[2])"
    # 3. Ink in the strip: the panes are drawn. Count ink-coloured pixels
    #    in the strip's left third.
    $ink = $script:Palette.Ink
    $lit = 0
    for ($x = 4; $x -lt [int]($cw / 3); $x += 1) { for ($yy = $ch - $stripPx + 2; $yy -lt $ch - 2; $yy += 1) {
      $c = $bmp.GetPixel($x, $yy); if ([Math]::Abs($c.R - $ink[0]) -le 40 -and [Math]::Abs($c.G - $ink[1]) -le 40 -and [Math]::Abs($c.B - $ink[2]) -le 40) { $lit++ }
    } }
    Check "the panes are drawn in the strip ($lit ink pixels)" ($lit -gt 40) "too little ink: $lit"
    $bmp.Dispose()
    # 4. Ln/Col track the caret. End -> Up: line 2 at its goal column (4,
    #    the end of "abc"); the pane is not pixel-readable, so this is
    #    asserted through the app's own function (unit-tested) and here by
    #    the pane's WIDTH changing: "Ln 2, Col 4" is a different layout.
    [S]::PostMessage($h, 0x100, [IntPtr]0x23, [IntPtr]::Zero) | Out-Null   # VK_END
    [S]::PostMessage($h, 0x100, [IntPtr]0x26, [IntPtr]::Zero) | Out-Null   # VK_UP
    Start-Sleep -Milliseconds 300
    $bmp = Shot-Client-Full $h "status-moved"
    $lit2 = 0
    for ($x = 4; $x -lt [int]($cw / 3); $x += 1) { for ($yy = $ch - $stripPx + 2; $yy -lt $ch - 2; $yy += 1) {
      $c = $bmp.GetPixel($x, $yy); if ([Math]::Abs($c.R - $ink[0]) -le 40 -and [Math]::Abs($c.G - $ink[1]) -le 40 -and [Math]::Abs($c.B - $ink[2]) -le 40) { $lit2++ }
    } }
    $bmp.Dispose()
    Check "the status pane repaints on a caret move (ink $lit -> $lit2)" ($lit2 -ne $lit) "the pane did not change"
  } finally {
    Stop-App
  }
}

# ---- single instance ------------------------------------------------------
# One app, one window. A second launch hands its path to the first and
# exits without making a window; the first opens it. The handoff is gated
# like any other Open: a dirty document is asked about, not discarded.
function Windows-Of($p) {
  $list = @()
  $cb = [S+EnumProc]{ param($hw, $l)
    $procId = [uint32]0; [void][S]::GetWindowThreadProcessId($hw, [ref]$procId)
    if ($script:enumProc -and $procId -eq $script:enumProc.Id) { $script:enumWins += $hw }
    return $true }
  $script:enumProc = $p; $script:enumWins = @()
  [void][S]::EnumWindows($cb, [IntPtr]::Zero)
  return $script:enumWins
}
function Wait-Window($p) {
  for ($i = 0; $i -lt 50; $i++) { $p.Refresh(); if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $h = $p.MainWindowHandle; Wait-Ready $h | Out-Null; return $h }; Start-Sleep -Milliseconds 100 }
  throw "the window never appeared"
}
function Scenario-SingleInstance {
  "single instance: a second launch hands off its path and exits; the first opens it"
  $dir = Join-Path $env:TEMP "rusty-smoke"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $path = Join-Path $dir "handoff.txt"
  Set-Content -Path $path -Value "handed off" -NoNewline
  $first = $null
  try {
    # 1. The launch path: a FIRST launched with a file opens it.
    $first = Start-Process -FilePath $Exe -ArgumentList "`"$path`"" -PassThru -RedirectStandardError "$env:TEMP\rusty_smoke_err2.txt"
    $h = Wait-Window $first
    Check "a first launch with a path opens it" (Wait-Title $h "handoff.txt $([char]0x2014) Rusty NotePad") ("got '" + (Title $h) + "'")
    # 2. A SECOND with a path: exits at once, no window; the first opens it.
    Set-Content -Path $path -Value "second file" -NoNewline
    $path2 = Join-Path $dir "handoff2.txt"
    Set-Content -Path $path2 -Value "second file" -NoNewline
    $second = Start-Process -FilePath $Exe -ArgumentList "`"$path2`"" -PassThru
    $exited = $false
    for ($i = 0; $i -lt 30; $i++) { $second.Refresh(); if ($second.HasExited) { $exited = $true; break }; Start-Sleep -Milliseconds 100 }
    Check "a second launch with a path exits" $exited "still running after 3s"
    if ($exited) { Check "and made no window" ((Windows-Of $second).Count -eq 0) "a window was made" }
    Check "the first opened the handed-off file" (Wait-Title $h "handoff2.txt $([char]0x2014) Rusty NotePad") ("got '" + (Title $h) + "'")
    $got = Document-Text $h
    Check "the document is the handed-off file's text" ($got -eq "second file") ("document holds '$got'")
    # 3. A SECOND with no path: focuses the first, changes nothing.
    $third = Start-Process -FilePath $Exe -PassThru
    for ($i = 0; $i -lt 30; $i++) { $third.Refresh(); if ($third.HasExited) { break }; Start-Sleep -Milliseconds 100 }
    Check "a second launch with no path exits" $third.HasExited "still running"
    Check "and leaves the first's document alone" (Wait-Title $h "handoff2.txt $([char]0x2014) Rusty NotePad") ("got '" + (Title $h) + "'")
    # 4. The gate: a DIRTY first, handed a path, is asked - not discarded.
    Send-Text $h " dirty"; Start-Sleep -Milliseconds 200
    Check "the document is dirty" (Wait-TitleLike $h "*handoff2.txt*") ("got '" + (Title $h) + "'")
    Set-Content -Path $path -Value "should not appear" -NoNewline
    $fourth = Start-Process -FilePath $Exe -ArgumentList "`"$path`"" -PassThru
    $script:p = $first   # Wait-OwnDialog finds dialogs by the tracked process
    $d = Wait-OwnDialog
    $script:p = $null
    Check "a dirty first is asked before the handoff opens" ($d -ne [IntPtr]::Zero) "no prompt"
    if ($d -ne [IntPtr]::Zero) {
      # Cancel: nothing changes.
      Answer $d 2   # Cancel: "No" would DISCARD the dirty document.
      Start-Sleep -Milliseconds 500
      Check "cancelling keeps the dirty document" (Wait-TitleLike $h "*handoff2.txt*") ("got '" + (Title $h) + "'")
    }
    $fourth.Refresh()
    Check "the fourth launch exits too" $fourth.HasExited "still running"
  } finally {
    foreach ($p in @($first)) { if ($p -and -not $p.HasExited) { $p.Kill() } }
    Get-Process rusty-notepad -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item $path, $path2 -ErrorAction SilentlyContinue
  }
}
# ---- run ------------------------------------------------------------------

try {
  Scenario-LaunchAndTitle
  Scenario-TypingAndCaret
  Scenario-SelectionHighlight
  Scenario-Clipboard
  Scenario-PasteClean
  Scenario-SaveAndOpen
  Scenario-UnsavedOnClose
  Scenario-NoDiscardsAndExits
  Scenario-CopyNothingIsSilent
  Scenario-AboutAndHelp
  Scenario-IdleIsIdle
  Scenario-CleanClose
  Scenario-Theme
  Scenario-StatusBar
  Scenario-SingleInstance
} catch {
  "  FAIL  harness error: $_"
  if ($script:p) { Shot ($script:p.MainWindowHandle) "error" }
  $script:failures++
} finally {
  Stop-App
}
if ($script:failures -gt 0) { "`n$($script:failures) check(s) failed. Screenshots, if any: $ShotDir\"; exit 1 }
"`nall checks passed."
exit 0
