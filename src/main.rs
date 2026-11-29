// src/main.rs

use windows::{
    Win32::Foundation::*, Win32::Graphics::Gdi::*, Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::UI::WindowsAndMessaging::*, core::*,
};

const GLYPH_A: [[u8; 5]; 7] = [
    [0, 0, 1, 0, 0],
    [0, 1, 0, 1, 0],
    [1, 0, 0, 0, 1],
    [1, 1, 1, 1, 1],
    [1, 0, 0, 0, 1],
    [1, 0, 0, 0, 1],
    [0, 0, 0, 0, 0],
];

const GLYPH_B: [[u8; 5]; 7] = [
    [1, 1, 1, 0, 0],
    [0, 0, 0, 1, 0],
    [0, 0, 0, 1, 0],
    [1, 1, 1, 0, 0],
    [0, 0, 0, 1, 0],
    [0, 0, 0, 1, 0],
    [1, 1, 1, 0, 0],
];
const GLYPH_C: [[u8; 5]; 7] = [
    [0, 1, 1, 1, 0],
    [1, 0, 0, 0, 1],
    [1, 0, 0, 0, 0],
    [1, 0, 0, 0, 0],
    [1, 0, 0, 0, 0],
    [1, 0, 0, 0, 1],
    [0, 1, 1, 1, 0],
];
const GLYPH_SPACE: [[u8; 5]; 7] = [[0; 5]; 7];

struct AppState {
    width: i32,
    height: i32,
    backbuffer: Option<BackBuffer>,
}

fn state(hwnd: HWND) -> *mut AppState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState }
}

#[allow(dead_code)]
struct BackBuffer {
    memory: *mut u8,
    width: i32,
    height: i32,
    bitmap: HBITMAP,
    dc: HDC,
}

impl BackBuffer {
    fn new(width: i32, height: i32) -> Result<Self> {
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;

        let mut memory: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut memory, None, 0)? };
        let dc = unsafe { CreateCompatibleDC(None) };
        unsafe { SelectObject(dc, bitmap.into()) };

        Ok(Self {
            memory: memory as *mut u8,
            width,
            height,
            bitmap,
            dc,
        })
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match wnd_proc_inner(hwnd, msg, wparam, lparam) {
        Ok(lresult) => lresult,
        Err(_) => LRESULT(0),
    }
}

fn wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<LRESULT> {
    match msg {
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            Ok(LRESULT(0))
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rect = RECT::default();
            unsafe { GetClientRect(hwnd, &mut rect)? };
            if let Some(s) = unsafe { state(hwnd).as_ref() } {
                if let Some(bb) = s.backbuffer.as_ref() {
                    let pixels = unsafe {
                        std::slice::from_raw_parts_mut(
                            bb.memory,
                            (bb.width * bb.height * 4) as usize,
                        )
                    };
                    for px in pixels.chunks_exact_mut(4) {
                        px[0] = 0x0E; // blue
                        px[1] = 0x41; // green
                        px[2] = 0xB7; // red  (#B7410E — rust)
                        px[3] = 0x00; // unused
                    }
                    draw_str(bb, "ABC", 40, 40);
                    unsafe { BitBlt(hdc, 0, 0, bb.width, bb.height, Some(bb.dc), 0, 0, SRCCOPY)? };
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            Ok(LRESULT(0))
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            if let Some(s) = unsafe { state(hwnd).as_mut() } {
                s.width = w;
                s.height = h;
                s.backbuffer = Some(BackBuffer::new(w.max(1), h.max(1))?);
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            Ok(LRESULT(0))
        }
        _ => Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
    }
}

fn draw_glyph(bb: &BackBuffer, glyph: &[[u8; 5]; 7], ox: i32, oy: i32) {
    let scale = 8;
    let white = [0xFF, 0xFF, 0xFF, 0x00]; // BGRA
    for (row, line) in glyph.iter().enumerate() {
        for (col, &on) in line.iter().enumerate() {
            if on == 0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let x = ox + (col as i32) * scale + dx;
                    let y = oy + (row as i32) * scale + dy;
                    if x < 0 || y < 0 || x >= bb.width || y >= bb.height {
                        continue; // clip: stay inside the window
                    }
                    let idx = ((y * bb.width + x) * 4) as usize;
                    let px = unsafe { bb.memory.add(idx) };
                    unsafe {
                        *px = white[0];
                        *px.add(1) = white[1];
                        *px.add(2) = white[2];
                        *px.add(3) = white[3];
                    };
                }
            }
        }
    }
}

fn draw_char(bb: &BackBuffer, c: char, ox: i32, oy: i32) {
    let glyph = match c {
        'A' => &GLYPH_A,
        'B' => &GLYPH_B,
        'C' => &GLYPH_C,
        _ => &GLYPH_SPACE,
    };
    draw_glyph(bb, glyph, ox, oy);
}

fn draw_str(bb: &BackBuffer, s: &str, ox: i32, oy: i32) {
    let scale = 8;
    for (i, c) in s.chars().enumerate() {
        draw_char(bb, c, ox + (i as i32) * 6 * scale, oy);
    }
}
fn main() -> windows::core::Result<()> {
    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        lpszClassName: w!("RustyNotePad"),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 {
        return Err(Error::from_thread());
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("RustyNotePad"),
            w!("Rusty NotePad"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(hinstance),
            None,
        )?
    };

    let app_state = Box::new(AppState {
        width: 0,
        height: 0,
        backbuffer: None,
    });
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app_state) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    Ok(())
}
