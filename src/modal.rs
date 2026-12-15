use gpui::{prelude::*, *};

pub fn application_is_foreground() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        };
        let mut process = 0;
        unsafe {
            let foreground = GetForegroundWindow();
            let active = if foreground.is_null() {
                GetActiveWindow()
            } else {
                foreground
            };
            GetWindowThreadProcessId(active, &mut process);
        }
        process == std::process::id()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn enable_titlebar_drag(window: &Window) {
    #[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
    {
        use windows_sys::Win32::{Foundation::HWND, UI::Shell::SetWindowSubclass};
        let diagnostics = usize::from(std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some());
        // Install on the window's UI thread, before it receives mouse input.
        if unsafe {
            SetWindowSubclass(
                native_handle(window) as HWND,
                Some(caption_proc),
                CAPTION_SUBCLASS,
                diagnostics,
            )
        } == 0
        {
            log::warn!("Cannot enable native title bar movement");
        }
    }
    #[cfg(any(not(windows), all(test, feature = "ui-tests")))]
    let _ = window;
}

pub fn toggle_maximized(window: &Window) {
    #[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
    if window.is_maximized() {
        use windows_sys::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync},
        };
        // GPUI's Windows zoom always maximizes the window.
        unsafe { ShowWindowAsync(native_handle(window) as HWND, SW_RESTORE) };
        return;
    }
    window.zoom_window();
}

pub fn take_minimized_restore(window: &Window) -> bool {
    #[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, RemovePropW};
        let handle = native_handle(window) as _;
        unsafe { IsIconic(handle) == 0 && !RemovePropW(handle, MINIMIZED_PROP).is_null() }
    }
    #[cfg(any(not(windows), all(test, feature = "ui-tests")))]
    {
        let _ = window;
        false
    }
}

#[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
const CAPTION_SUBCLASS: usize = 0x52554754;
#[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
const MINIMIZED_PROP: *const u16 = windows::core::w!("GhostyGit.WasMinimized").as_ptr();

#[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
unsafe extern "system" fn caption_proc(
    handle: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    diagnostics: usize,
) -> isize {
    use windows_sys::Win32::UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, HTCAPTION, RemovePropW, SIZE_MINIMIZED, SetPropW, WM_ENTERSIZEMOVE,
            WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
            WM_NCLBUTTONDOWN, WM_SIZE, WM_SYSCOMMAND,
        },
    };
    if diagnostics != 0 && message == WM_NCHITTEST {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LAST_HIT: AtomicUsize = AtomicUsize::new(0);
        let result = unsafe { DefSubclassProc(handle, message, wparam, lparam) };
        let hit = (handle as usize).wrapping_mul(256) ^ result as usize;
        if LAST_HIT.swap(hit, Ordering::Relaxed) != hit {
            rustgit_client::diagnostic!(
                "WINDOW hit hwnd={handle:p} result={result} position={lparam}"
            );
        }
        return result;
    }
    if diagnostics != 0 && matches!(message, WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_SYSCOMMAND) {
        rustgit_client::diagnostic!(
            "WINDOW input hwnd={handle:p} message={message} wparam={wparam} lparam={lparam}"
        );
    }
    if matches!(message, WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK) && wparam == HTCAPTION as usize {
        // GPUI dispatches caption presses as client input and can consume them.
        // Enter the Windows move loop before any GPUI input callback borrows the view.
        if diagnostics != 0 {
            rustgit_client::diagnostic!("WINDOW caption_press hwnd={handle:p} message={message}");
        }
        return unsafe { DefWindowProcW(handle, message, wparam, lparam) };
    }
    if diagnostics != 0 && matches!(message, WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE) {
        rustgit_client::diagnostic!("WINDOW move_loop hwnd={handle:p} message={message}");
    }
    if message == WM_SIZE && wparam == SIZE_MINIMIZED as usize {
        // GPUI suppresses its bounds observer while the window is minimized.
        unsafe {
            SetPropW(
                handle,
                MINIMIZED_PROP,
                std::ptr::dangling_mut::<u8>().cast(),
            )
        };
    }
    if message == WM_NCDESTROY {
        // The subclass stores no allocation and must not outlive its HWND.
        unsafe {
            RemovePropW(handle, MINIMIZED_PROP);
            RemoveWindowSubclass(handle, Some(caption_proc), id);
        }
    }
    unsafe { DefSubclassProc(handle, message, wparam, lparam) }
}

pub fn drag_region() -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top_0()
        .h(px(40.))
        .window_control_area(WindowControlArea::Drag)
}

pub struct Ownership {
    #[cfg(windows)]
    parent: isize,
    #[cfg(windows)]
    restore: bool,
}

pub fn native_handle(window: &Window) -> isize {
    #[cfg(all(windows, not(all(test, feature = "ui-tests"))))]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            return handle.hwnd.get();
        }
    }
    let _ = window;
    0
}

impl Ownership {
    pub fn attach(window: &Window, parent: isize) -> Self {
        Self::attach_with_mode(window, parent, true)
    }

    pub fn popup(window: &Window, parent: isize) -> Self {
        Self::attach_with_mode(window, parent, false)
    }

    fn attach_with_mode(window: &Window, parent: isize, modal: bool) -> Self {
        if modal {
            enable_titlebar_drag(window);
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::HWND,
                UI::{
                    Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
                    WindowsAndMessaging::{
                        GWL_EXSTYLE, GWLP_HWNDPARENT, GetWindowLongPtrW, SetWindowLongPtrW,
                        WS_EX_APPWINDOW,
                    },
                },
            };
            let child = native_handle(window) as HWND;
            // Both handles belong to GPUI windows on this UI thread.
            let restore = unsafe {
                SetWindowLongPtrW(child, GWLP_HWNDPARENT, parent);
                let style = GetWindowLongPtrW(child, GWL_EXSTYLE);
                SetWindowLongPtrW(child, GWL_EXSTYLE, style & !(WS_EX_APPWINDOW as isize));
                let enabled = modal && IsWindowEnabled(parent as HWND) != 0;
                if enabled {
                    EnableWindow(parent as HWND, 0);
                }
                enabled
            };
            Self { parent, restore }
        }
        #[cfg(not(windows))]
        {
            let _ = (window, parent, modal);
            Self {}
        }
    }
}

impl Drop for Ownership {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::HWND,
                UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::IsWindow},
            };
            // The owner can close before its child during application shutdown.
            unsafe {
                if self.restore && IsWindow(self.parent as HWND) != 0 {
                    EnableWindow(self.parent as HWND, 1);
                }
            }
        }
    }
}
