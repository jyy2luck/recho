use raw_window_handle::RawWindowHandle;
use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
            HTTOPLEFT, HTTOPRIGHT, IsZoomed, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME,
            WM_NCDESTROY, WM_NCHITTEST,
        },
    },
};

pub(super) fn attach_hit_test(handle: RawWindowHandle) -> io::Result<()> {
    let RawWindowHandle::Win32(handle) = handle else {
        return Err(io::Error::other("expected a Win32 window handle"));
    };
    if unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(window_proc), 0, 0) } == 0 {
        return Err(io::Error::other("could not attach the Windows title bar"));
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    _reference: usize,
) -> LRESULT {
    match message {
        WM_NCHITTEST => {
            let point = POINT {
                x: lparam as i16 as i32,
                y: (lparam >> 16) as i16 as i32,
            };
            if unsafe { IsZoomed(hwnd) } == 0 {
                let mut window = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut window) } != 0 {
                    let dpi = unsafe { GetDpiForWindow(hwnd) };
                    let padding = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
                    let x = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) } + padding;
                    let y = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) } + padding;
                    let hit = resize_hit(window, point, x, y);
                    if hit != HTCLIENT {
                        return hit as LRESULT;
                    }
                }
            }
        }
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(window_proc), subclass);
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn resize_hit(window: RECT, point: POINT, x: i32, y: i32) -> u32 {
    let horizontal = if point.x < window.left + x {
        HTLEFT
    } else if point.x >= window.right - x {
        HTRIGHT
    } else {
        HTCLIENT
    };
    if point.y < window.top + y {
        match horizontal {
            HTLEFT => HTTOPLEFT,
            HTRIGHT => HTTOPRIGHT,
            _ => HTTOP,
        }
    } else if point.y >= window.bottom - y {
        match horizontal {
            HTLEFT => HTBOTTOMLEFT,
            HTRIGHT => HTBOTTOMRIGHT,
            _ => HTBOTTOM,
        }
    } else {
        horizontal
    }
}

#[cfg(test)]
#[test]
fn native_resize_preserves_edges_and_title_bar_interior() {
    let window = RECT {
        left: -400,
        top: -100,
        right: 800,
        bottom: 700,
    };
    for (x, y, expected) in [
        (-397, -99, HTTOPLEFT),
        (794, -90, HTTOPRIGHT),
        (0, -93, HTTOP),
        (-399, 0, HTLEFT),
        (799, 0, HTRIGHT),
        (-391, 688, HTBOTTOMLEFT),
        (790, 688, HTBOTTOMRIGHT),
        (0, 699, HTBOTTOM),
        (0, -82, HTCLIENT),
    ] {
        assert_eq!(resize_hit(window, POINT { x, y }, 10, 12), expected);
    }
}
