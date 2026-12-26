//! Native frameless Win32 + WebView2 window for the Phone Bridge Link panel.
//! Removes the separate Edge `--app` title bar so the minimize / maximize / close controls live
//! inside `panel.html` itself (matching modern frameless Windows apps), with native snap and resize.

use std::{
    cell::RefCell,
    mem::size_of,
    ptr,
    sync::{mpsc, Mutex},
};

use webview2_com::{
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    WebMessageReceivedEventHandler,
};
use windows::{
    core::{w, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, E_POINTER, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE},
            Gdi::{CreateSolidBrush, GetMonitorInfoW, MonitorFromWindow, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        },
        System::{
            Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::MARGINS,
            HiDpi::{
                GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::ReleaseCapture,
            WindowsAndMessaging::*,
        },
    },
};

const WM_OPEN_URL: u32 = WM_APP + 10;

struct Handle {
    hwnd: isize,
    tx: mpsc::Sender<String>,
}

static WINDOW: Mutex<Option<Handle>> = Mutex::new(None);

thread_local! {
    static HOST: RefCell<Option<HostState>> = const { RefCell::new(None) };
}

struct HostState {
    ctrl: ICoreWebView2Controller,
    webview: ICoreWebView2,
    rx: mpsc::Receiver<String>,
    url: String,
}

/// Opens the Phone Bridge Link panel in a frameless WebView2 window (or focuses/navigates the
/// existing window). Falls back to `open_window` (Edge `--app` / browser) if WebView2 fails.
pub fn open(url: String) {
    {
        let mut g = WINDOW.lock().unwrap();
        if let Some(h) = g.as_ref() {
            let hwnd = HWND(h.hwnd as _);
            if unsafe { IsWindow(Some(hwnd)) }.as_bool() && h.tx.send(url.clone()).is_ok() {
                let _ = unsafe { PostMessageW(Some(hwnd), WM_OPEN_URL, WPARAM(0), LPARAM(0)) };
                return;
            }
            *g = None;
        }
    }
    std::thread::spawn(move || {
        if let Err(e) = run(url.clone()) {
            crate::log(&format!("webview2 window fallback ({e})"));
            crate::open_window(&url);
        }
    });
}

fn run(initial_url: String) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let inst = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
        let class = w!("PhoneBridgeLinkPanel");
        let bg = CreateSolidBrush(COLORREF(0x000D_0D0D));
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: bg,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let dpi = GetDpiForSystem().max(96) as i32;
        let mut wa = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
        let wa_w = wa.right - wa.left;
        let wa_h = wa.bottom - wa.top;
        let w = (1060 * dpi / 96).min(wa_w * 92 / 100);
        let h = (580 * dpi / 96).min(wa_h * 90 / 100);
        let x = wa.left + ((wa_w - w) / 2).max(0);
        let y = wa.top + ((wa_h - h) / 2).max(0);

        // WS_POPUP + WS_THICKFRAME (without WS_CAPTION) removes the OS title bar completely while
        // keeping Aero Snap, taskbar minimize/restore, resize borders, and DWM rounded corners.
        let style = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Phone Bridge Link"),
            style,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(inst),
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);

        let big = crate::tray::load_icon_size(hwnd, SM_CXICON);
        let small = crate::tray::load_icon_size(hwnd, SM_CXSMICON);
        if !big.is_invalid() {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(big.0 as isize)));
        }
        if !small.is_invalid() {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small.0 as isize)));
        }

        // Keep DWM shadow and rounded corners while WM_NCCALCSIZE removes any non-client frame.
        let margins = MARGINS { cxLeftWidth: 1, cxRightWidth: 1, cyTopHeight: 1, cyBottomHeight: 1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let round: u32 = 2; // DWMWCP_ROUND on Windows 11
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as _, size_of::<u32>() as u32);

        let (ctrl, webview) = match init_webview(hwnd, &initial_url) {
            Ok(v) => v,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };

        let (tx, rx) = mpsc::channel();
        {
            *WINDOW.lock().unwrap() = Some(Handle { hwnd: hwnd.0 as isize, tx });
        }
        HOST.with(|slot| {
            *slot.borrow_mut() = Some(HostState { ctrl, webview, rx, url: initial_url });
        });

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        HOST.with(|slot| {
            if let Some(st) = slot.borrow_mut().take() {
                let _ = st.ctrl.Close();
            }
        });
        let mut g = WINDOW.lock().unwrap();
        if g.as_ref().is_some_and(|x| x.hwnd == hwnd.0 as isize) {
            *g = None;
        }
        let _ = bg;
        let _ = HBRUSH::default();
    }
    Ok(())
}

unsafe fn init_webview(hwnd: HWND, initial_url: &str) -> Result<(ICoreWebView2Controller, ICoreWebView2), String> {
    let data_dir = crate::state_dir().join("webview2");
    let _ = std::fs::create_dir_all(&data_dir);
    let data_w = HSTRING::from(data_dir.to_string_lossy().as_ref());

    let env = {
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data_w, None, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |hr, env| {
                hr?;
                let _ = tx.send(env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                Ok(())
            }),
        )
        .map_err(|e| format!("env: {e}"))?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?
    };

    let ctrl = {
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                env.CreateCoreWebView2Controller(hwnd, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |hr, ctrl| {
                hr?;
                let _ = tx.send(ctrl.ok_or_else(|| windows::core::Error::from(E_POINTER)));
                Ok(())
            }),
        )
        .map_err(|e| format!("ctrl: {e}"))?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?
    };

    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let _ = ctrl.SetBounds(rc);
    let _ = ctrl.SetIsVisible(true);

    let webview = ctrl.CoreWebView2().map_err(|e| e.to_string())?;
    if let Ok(s) = webview.Settings() {
        let _ = s.SetAreDefaultContextMenusEnabled(false);
        let _ = s.SetAreDevToolsEnabled(false);
        let _ = s.SetIsStatusBarEnabled(false);
    }

    let mut tok = 0;
    let _ = webview.add_WebMessageReceived(
        &WebMessageReceivedEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            let mut raw = PWSTR(ptr::null_mut());
            if args.WebMessageAsJson(&mut raw).is_ok() {
                let s = CoTaskMemPWSTR::from(raw).to_string();
                if let Ok(cmd) = serde_json::from_str::<String>(&s) {
                    handle_cmd(hwnd, &cmd);
                }
            }
            Ok(())
        })),
        &mut tok,
    );

    let _ = webview.Navigate(&HSTRING::from(initial_url));
    Ok((ctrl, webview))
}

unsafe fn handle_cmd(hwnd: HWND, cmd: &str) {
    match cmd {
        "drag" => {
            let _ = ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        }
        "min" => {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        "max" => {
            let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
        }
        "close" => {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        s if s.starts_with("fit:") => {
            if !IsZoomed(hwnd).as_bool() {
                let rest = &s[4..];
                let (want_w_css, want_h_css) = match rest.split_once(':') {
                    Some((ws, hs)) => (ws.parse::<f64>().ok(), hs.parse::<f64>().ok()),
                    None => (None, rest.parse::<f64>().ok()),
                };
                if let Some(css_h) = want_h_css {
                    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let (wa_l, wa_t, wa_r, wa_b) = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
                    } else {
                        (0, 0, 1920, 1080)
                    };
                    let wa_w = wa_r - wa_l;
                    let wa_h = wa_b - wa_t;
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        let cur_w = rc.right - rc.left;
                        let cur_h = rc.bottom - rc.top;
                        let want_w = want_w_css
                            .map(|cw| ((cw.ceil() as i32) * dpi / 96).clamp(660 * dpi / 96, wa_w * 92 / 100))
                            .unwrap_or(cur_w);
                        let want_h = ((css_h.ceil() as i32) * dpi / 96).clamp(420 * dpi / 96, wa_h * 88 / 100);
                        if (cur_w - want_w).abs() > 14 || (cur_h - want_h).abs() > 14 {
                            // Keep center stable horizontally when width changes between pages.
                            let cx = (rc.left + rc.right) / 2;
                            let new_x = (cx - want_w / 2).clamp(wa_l, (wa_r - want_w).max(wa_l));
                            let new_y = if rc.top + want_h > wa_b {
                                (wa_b - want_h).max(wa_t)
                            } else {
                                rc.top
                            };
                            let _ = SetWindowPos(hwnd, None, new_x, new_y, want_w, want_h, SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                    }
                }
            }
        }
        s if s.starts_with("ht:") => {
            if let Ok(ht) = s[3..].parse::<usize>() {
                if matches!(ht, 10..=17) {
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(ht)), Some(LPARAM(0)));
                }
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCACTIVATE => LRESULT(1),
        WM_NCCALCSIZE if w.0 != 0 => {
            if IsZoomed(h).as_bool() {
                let params = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    params.rgrc[0] = mi.rcWork;
                }
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(l.0 as *mut MINMAXINFO);
            let dpi = GetDpiForSystem().max(96) as i32;
            mm.ptMinTrackSize = POINT { x: 660 * dpi / 96, y: 420 * dpi / 96 };
            LRESULT(0)
        }
        WM_SIZE => {
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            let zoomed = IsZoomed(h).as_bool();
            HOST.with(|slot| {
                if let Some(st) = slot.borrow().as_ref() {
                    let _ = st.ctrl.SetBounds(rc);
                    let _ = st.webview.ExecuteScript(&HSTRING::from(format!("window.__pbMax?.({zoomed})")), None);
                }
            });
            LRESULT(0)
        }
        WM_SETFOCUS => {
            HOST.with(|slot| {
                if let Some(st) = slot.borrow().as_ref() {
                    let _ = st.ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            });
            LRESULT(0)
        }
        WM_OPEN_URL => {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
            HOST.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    while let Ok(url) = st.rx.try_recv() {
                        if url != st.url {
                            st.url = url.clone();
                            if let Some((_, hash)) = url.split_once('#') {
                                let _ = st.webview.ExecuteScript(&HSTRING::from(format!("location.hash='#{hash}'")), None);
                            } else if !url.contains('#') {
                                let _ = st.webview.Navigate(&HSTRING::from(url.as_str()));
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
