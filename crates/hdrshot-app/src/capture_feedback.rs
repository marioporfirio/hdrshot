//! Capture feedback: screen flash and shutter sound.

use std::mem;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::PlaySoundW;
use windows::Win32::Media::Audio::{SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const FLASH_TIMER: usize = 1;

struct FlashState {
    alpha: u8,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Play the system camera/snapshot sound.
pub fn play_capture_sound() {
    std::thread::spawn(|| {
        unsafe {
            // Try the Windows "Snapshot" sound alias, fall back to a beep
            let snd = wide(".Default");
            let _ = PlaySoundW(
                PCWSTR(snd.as_ptr()),
                None,
                SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
            );
        }
    });
}

/// Show a brief white flash across all monitors to give visual feedback.
pub fn flash_screen() {
    std::thread::spawn(|| {
        unsafe { run_flash() };
    });
}

unsafe extern "system" fn flash_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = lp.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            // Start fade timer immediately
            let _ = SetTimer(Some(hwnd), FLASH_TIMER, 20, None);
            LRESULT(0)
        }

        WM_ERASEBKGND => LRESULT(1),

        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let brush = CreateSolidBrush(COLORREF(0x00FFFFFF));
            FillRect(hdc, &rc, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }

        WM_TIMER => {
            let s = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlashState;
            if !s.is_null() {
                let st = &mut *s;
                if st.alpha <= 25 {
                    let _ = KillTimer(Some(hwnd), FLASH_TIMER);
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    st.alpha -= 25;
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), st.alpha, LWA_ALPHA);
                }
            }
            LRESULT(0)
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn run_flash() {
    let hmod = GetModuleHandleW(None).ok();
    let hmod = match hmod {
        Some(h) => h,
        None => return,
    };
    let hinst = HINSTANCE(hmod.0);

    let cls = wide("HDRShotFlash");
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));

    let wc = WNDCLASSEXW {
        cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(flash_wnd_proc),
        hInstance: hinst,
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    RegisterClassExW(&wc);

    // Cover the virtual desktop
    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    let state = Box::new(FlashState { alpha: 120 });
    let state_ptr = Box::into_raw(state);

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        PCWSTR(cls.as_ptr()),
        PCWSTR::null(),
        WS_POPUP | WS_VISIBLE,
        vx,
        vy,
        vw,
        vh,
        None,
        None,
        Some(hinst),
        Some(state_ptr as *const std::ffi::c_void),
    );

    let hwnd = match hwnd {
        Ok(h) => h,
        Err(_) => {
            let _ = Box::from_raw(state_ptr);
            let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));
            return;
        }
    };

    // Initial alpha
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 120, LWA_ALPHA);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let _ = Box::from_raw(state_ptr);
    let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(hinst));
}
