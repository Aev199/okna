Warning: truncated output (original token count: 330518)
... 273494 bytes omitted ...

// astur — Alt-drag move/resize for Windows
//
// Hold LEFT ALT, then:
//   Left-drag   -> move the window under the cursor
//   Right-drag  -> resize from the corner nearest the cursor; a red marker
//                  shows which corner is being dragged
//
// LEFT ALT is reserved as Astur's modifier: a low-level keyboard hook blocks
// it from every application so it never triggers app menus or Alt shortcuts.
// Alt+Tab is preserved by synthesizing an injected Alt+Tab for the system.
// RIGHT ALT is untouched, so use it for normal Alt behavior.
//
// Both hooks run on this process's message-loop thread, so all drag state lives
// behind a single Mutex with effectively zero contention.

// Astur Full ships without a console window — the tray icon is the control surface
// (Settings / Quit). Release only, so debug builds keep the console for development.
// (Astur Lite, the `lite` branch, keeps its console.)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicIsize, AtomicU16, AtomicU32, AtomicU64, AtomicU8,
    Ordering,
};
use std::sync::{Condvar, LazyLock, Mutex, OnceLock};
use std::time::Instant;

mod layout;
mod yasb;
// Config now lives in the shared `astur-config` crate (the settings GUI parses the
// same model). Aliased to `config` so the rest of this file is unchanged.
use astur_config as config;
use config::{config_path, load_config, Config, HotkeyDef, WindowRule};
use layout::{
    clamp_offset, classify, columns_layout, drag_width, dwindle_layout, edge_inset, grid_layout,
    master_stack, monocle_layout, mosaic_fit, mosaic_insert, mosaic_layout, mosaic_pick,
    mosaic_resized, next_preset, park_spot, peek_px, resize_dwindle, rows_layout, scroll_to_show,
    snap_offset, split_ratio, strip_base, strip_layout, strip_layout_v, strip_spans, transpose,
    Center, StripCol, StripOut, Vis, MOSAIC_MAX,
};

use windows::core::{w, PCWSTR};
use windows::core::{IUnknown, Interface, GUID};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, BOOL, BOOLEAN, COLORREF, ERROR_CANCELLED, ERROR_DDE_FAIL, HANDLE,
    HINSTANCE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, LUID, POINT, RECT, SIZE,
    SYSTEMTIME, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BeginPaint, BitBlt, CombineRgn, CreateBitmap, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateRectRgn,
    CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint,
    EnumDisplayMonitors, ExtCreatePen, FillRect, GdiFlush, GetDC, GetMonitorInfoW, GetStockObject,
    InvalidateRect, LineTo, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, MoveToEx,
    PolyBezier, ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn,
    UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, BS_SOLID, CAPTUREBLT,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_GUI_FONT, DIB_RGB_COLORS,
    DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HGDIOBJ, HMONITOR, LOGBRUSH, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_GEOMETRIC, PS_SOLID, RGN_OR, SRCCOPY, TRANSPARENT,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenElevation, TokenUser,
    LUID_AND_ATTRIBUTES, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetConsoleCtrlHandler, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::Search::{
    IAccessor, ICommand, ICommandText, IDBCreateCommand, IDBCreateSession, IDBInitialize,
    IDataInitialize, IRowset, DBACCESSOR_ROWDATA, DBBINDING, DBMEMOWNER_PROVIDEROWNED,
    DBPARAMIO_NOTPARAM, DBPART_STATUS, DBPART_VALUE, DBSTATUS_S_OK, DBTYPE_BYREF, DBTYPE_DATE,
    DBTYPE_I8, DBTYPE_WSTR, HACCESSOR, MSDAINITIALIZE,
};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_FORCEIFHUNG, EWX_LOGOFF, EWX_REBOOT, EWX_SHUTDOWN,
    SHUTDOWN_REASON,
};
use windows::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemDirectoryW, GetTickCount, GetTickCount64,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetLastInputInfo, SendInput, ToUnicode, TrackMouseEvent, INPUT,
    INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    LASTINPUTINFO, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL,
    VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_MENU, VK_RBUTTON,
    VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItemImageFactory,
    SHCreateItemFromParsingName, SHGetFileInfoW, SHGetImageList, ShellExecuteExW, ShellExecuteW,
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOZONECHECKS, SHELLEXECUTEINFOW, SHFILEINFOW,
    SHGFI_FLAGS, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHIL_LARGE, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CopyIcon, CreateIconFromResourceEx, CreateIconIndirect, CreatePopupMenu,
    DestroyIcon, DestroyMenu, DrawIconEx, LoadIconW, PostQuitMessage, TrackPopupMenu, DI_NORMAL,
    HICON, ICONINFO, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_STRING, SC_KEYMENU, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_LBUTTONDBLCLK, WM_SYSCOMMAND,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor,
    GetDesktopWindow, GetLayeredWindowAttributes, GetMessageW, GetShellWindow, GetWindowRect,
    IsZoomed, RegisterClassW, SetCursorPos, SetLayeredWindowAttributes, SetWindowPos,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, GA_ROOT,
    GA_ROOTOWNER, HC_ACTION, HHOOK, HWND_TOPMOST, KBDLLHOOKSTRUCT, LAYERED_WINDOW_ATTRIBUTES_FLAGS,
    LLKHF_INJECTED, LWA_ALPHA, MSG, MSLLHOOKSTRUCT, SET_WINDOW_POS_FLAGS, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_RESTORE, SW_SHOWNA, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

// --- tiling additions -----------------------------------------------------
use core::ffi::c_void;
use std::collections::{HashMap, VecDeque};
use windows::core::s;
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetColorizationColor, DwmGetWindowAttribute, DwmRegisterThumbnail,
    DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_VISIBLE,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateMutexW, GetCurrentProcess, GetCurrentProcessId, GetCurrentThread,
    GetCurrentThreadId, GetGuiResources, OpenMutexW, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
    WaitForSingleObject, GR_GDIOBJECTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, SYNCHRONIZATION_ACCESS_RIGHTS, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY,
    THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Accessibility::SetWinEventHook;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::ShowWindowAsync;
use windows::Win32::UI::WindowsAndMessaging::WPF_ASYNCWINDOWPLACEMENT;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, ChangeWindowMessageFilterEx, EnumWindows, FindWindowExW, FindWindowW,
    GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowLongW, GetWindowPlacement,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic,
    IsWindow, IsWindowVisible, KillTimer, MessageBoxW, PeekMessageW, PostMessageW,
    RegisterWindowMessageW, SendMessageTimeoutW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowLongW, SetWindowPlacement, SystemParametersInfoW, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
    GWLP_USERDATA, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, GW_HWNDPREV, GW_OWNER, HWND_TOP,
    MB_ICONERROR, MB_OK, MSGFLT_ALLOW, OBJID_CURSOR, PM_REMOVE, PW_RENDERFULLCONTENT,
    SMTO_ABORTIFHUNG, SM_CXSCREEN, SM_CYSCREEN, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE,
    SPI_GETFOREGROUNDLOCKTIMEOUT, SPI_GETWORKAREA, SPI_SETDESKWALLPAPER,
    SPI_SETFOREGROUNDLOCKTIMEOUT, SPI_SETWORKAREA, SW_SHOW, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOWPLACEMENT, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_ENDSESSION, WM_ERASEBKGND, WM_PAINT, WM_SETTINGCHANGE, WM_TIMER, WM_USER, WS_CAPTION,
    WS_CHILD,
};

// =========================================================================
// Diagnostics log
// =========================================================================
// Release builds are `windows_subsystem = "windows"`, so every `println!` below
// writes to a console that does not exist, and almost every Win32 call is
// `let _ = ...`. Without a file log, nothing Astur does — a hook that failed to
// install, a config line it could not parse, a compositor that fell back — is
// visible to anyone, and a bug report can only ever be a video.
//
// Rules:
//   * NEVER log from `mouse_proc` / `keyboard_proc`. These take a lock and
//     allocate; the hooks are on the OS-wide input path (bar-to-hold #2). Hook
//     health travels through atomics and is logged by the watchdog thread.
//   * Every macro early-outs on one relaxed atomic load before formatting, so a
//     `debug!` site costs a load when the level is `error` (the default).
//   * The queue is bounded and drops oldest-first: a stuck disk must never
//     block the manager thread.

const LOG_OFF: u8 = 0;
const LOG_ERROR: u8 = 1;
const LOG_INFO: u8 = 2;
const LOG_DEBUG: u8 = 3;

static LOG_LEVEL: AtomicU8 = AtomicU8::new(LOG_OFF);
static LOGQ: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static LOGCV: Condvar = Condvar::new();
static LOG_DROPPED: AtomicU64 = AtomicU64::new(0);
static LOG_WORKER: OnceLock<()> = OnceLock::new();
const LOG_QUEUE_MAX: usize = 1024;
/// Rotate at 1 MiB into `astur.log.old`. Two files is the whole retention story.
const LOG_MAX_BYTES: u64 = 1024 * 1024;

fn log_level_from_str(s: &str) -> u8 {
    match s {
        "debug" => LOG_DEBUG,
        "info" => LOG_INFO,
        "error" => LOG_ERROR,
        _ => LOG_OFF,
    }
}

fn log_level_name(level: u8) -> &'static str {
    match level {
        LOG_DEBUG => "debug",
        LOG_INFO => "info",
        LOG_ERROR => "error",
        _ => "off",
    }
}

fn log_path() -> std::path::PathBuf {
    config_path("ASTUR_LOG", "astur.log")
}

#[inline]
fn log_on(level: u8) -> bool {
    LOG_LEVEL.load(Ordering::Relaxed) >= level
}

fn log_stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// Queue one line for the writer thread. Called by the manager, the workers and
/// the main thread — never by a hook.
fn log_push(level: u8, msg: &str) {
    if !log_on(level) {
        return;
    }
    let tag = match level {
        LOG_ERROR => "ERROR",
        LOG_INFO => "INFO ",
        _ => "DEBUG",
    };
    let line = format!("{} {} {}\r\n", log_stamp(), tag, msg);
    {
        let mut q = LOGQ.lock().unwrap_or_else(|p| p.into_inner());
        if q.len() >= LOG_QUEUE_MAX {
            q.pop_front();
            LOG_DROPPED.fetch_add(1, Ordering::Relaxed);
        }
        q.push_back(line);
    }
    // Spawned on the first line that is actually kept, so `log_level = off`
    // costs no thread at all.
    LOG_WORKER.get_or_init(|| {
        spawn_named("log", log_worker);
    });
    LOGCV.notify_one();
}

/// Write one line straight to the log file, bypassing the queue. For the panic
/// hook (`panic = "abort"` means the worker thread never runs again) and the
/// exit watchdog (TerminateProcess next) only.
fn log_sync(msg: &str) {
    use std::io::Write;
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = write!(f, "{} ERROR {}\r\n", log_stamp(), msg);
        let _ = f.flush();
    }
}

/// Sole writer. Blocks on the condvar; batches whatever accumulated.
fn log_worker() {
    use std::io::Write;
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    loop {
        let batch: Vec<String> = {
            let mut q = LOGQ.lock().unwrap_or_else(|p| p.into_inner());
            while q.is_empty() {
                q = LOGCV.wait(q).unwrap_or_else(|p| p.into_inner());
            }
            q.drain(..).collect()
        };
        let dropped = LOG_DROPPED.swap(0, Ordering::Relaxed);
        if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > LOG_MAX_BYTES {
            let _ = std::fs::rename(&path, path.with_extension("log.old"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            if dropped > 0 {
                let _ = write!(
                    f,
                    "{} ERROR log queue full: {dropped} lines dropped\r\n",
                    log_stamp()
                );
            }
            for line in batch {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

macro_rules! log_error {
    ($($arg:tt)*) => {
        if log_on(LOG_ERROR) { log_push(LOG_ERROR, &format!($($arg)*)) }
    };
}
macro_rules! log_info {
    ($($arg:tt)*) => {
        if log_on(LOG_INFO) { log_push(LOG_INFO, &format!($($arg)*)) }
    };
}
macro_rules! log_debug {
    ($($arg:tt)*) => {
        if log_on(LOG_DEBUG) { log_push(LOG_DEBUG, &format!($($arg)*)) }
    };
}

// =========================================================================
// Latency probes and counters
// =========================================================================
// "Faster" is a claim until it has a number. These are the numbers: stage
// timers on the switch / glide / retile / manager paths, a SetWindowPos count,
// WinEvent intake counters and the LL-hook delivery delay.
//
// Rules:
//   * Stage timers exist only at log_level = debug. `Probe::start` returns an
//     inert probe otherwise, so a disabled probe costs one relaxed load and a
//     branch per mark: no clock read, no formatting, no allocation.
//   * One log line per operation, through the normal async queue, so a probe
//     never adds disk I/O to the path it measures.
//   * Never a Probe on `mouse_proc` / `keyboard_proc`. The hooks only do a
//     relaxed fetch_max on HOOK_DELAY_MAX, and only at debug level.

/// Stage stopwatch for one operation. Each `mark` records microseconds since
/// `start`; the line is logged when the probe drops, so an early return still
/// reports how far it got.
struct Probe(Option<(Instant, String)>);

impl Probe {
    fn start(name: &str) -> Probe {
        Probe(log_on(LOG_DEBUG).then(|| (Instant::now(), name.to_string())))
    }

    fn on(&self) -> bool {
        self.0.is_some()
    }

    fn mark(&mut self, stage: &str) {
        if let Some((t0, line)) = &mut self.0 {
            use std::fmt::Write;
            let _ = write!(line, " {stage}=+{}us", t0.elapsed().as_micros());
        }
    }

    /// Free-form context (`format_args!` so nothing is formatted when off).
    fn note(&mut self, text: std::fmt::Arguments) {
        if let Some((_, line)) = &mut self.0 {
            use std::fmt::Write;
            let _ = write!(line, " {text}");
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        if let Some((t0, line)) = self.0.take() {
            log_push(
                LOG_DEBUG,
                &format!("probe {line} total={}us", t0.elapsed().as_micros()),
            );
        }
    }
}

/// A timestamp only when probes are on (for hand-offs like dispatch -> pickup).
fn probe_now() -> Option<Instant> {
    log_on(LOG_DEBUG).then(Instant::now)
}

/// Upper median and maximum of per-frame timings, for the compositor probes.
/// Sorts in place; (0, 0) when there were no frames.
fn p50_max(v: &mut [u32]) -> (u32, u32) {
    if v.is_empty() {
        return (0, 0);
    }
    v.sort_unstable();
    (v[v.len() / 2], v[v.len() - 1])
}

/// Every SetWindowPos Astur issues on a real window (set_pos_raw, commit_rect,
/// live dragging). Diagnostics, and the per-Cmd probe line reports the delta.
static SWP_CALLS: AtomicU64 = AtomicU64::new(0);

/// WinEvent intake counters, bumped on the main thread by `win_event_proc`
/// (and the manager, for Add). Relaxed adds; totals since start.
const EVC_SHOW: usize = 0;
const EVC_HIDE: usize = 1;
const EVC_DESTROY: usize = 2;
const EVC_FOREGROUND: usize = 3;
const EVC_NAMECHANGE: usize = 4;
/// Every LOCATIONCHANGE the hook delivers, counted BEFORE the object filter.
const EVC_LOCATION: usize = 5;
/// The subset of those that are the cursor (id_object == OBJID_CURSOR, -9).
const EVC_LOCATION_CURSOR: usize = 6;
/// Cmd::Add commands the manager processed.
const EVC_ADD: usize = 7;
/// SHOWs the style prefilter dropped (child / tool / no-activate windows).
const EVC_SHOW_STYLE: usize = 8;
/// NAMECHANGE refreshes folded into one already queued (BAR-10).
const EVC_BAR_REFRESH_FOLDED: usize = 9;
/// Top-level UNCLOAKEDs, counted before the foreground gate (#16): a
/// virtual-desktop switch adds one per window on the new desktop.
const EVC_UNCLOAKED: usize = 10;
const EVC_NAMES: [&str; 11] = [
    "show",
    "hide",
    "destroy",
    "foreground",
    "namechange",
    "location",
    "location_cursor",
    "add",
    "show_style_skipped",
    "bar_refresh_folded",
    "uncloaked",
];
static EV_COUNTS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

#[inline]
fn ev_count(slot: usize) {
    EV_COUNTS[slot].fetch_add(1, Ordering::Relaxed);
}

/// Worst LL-hook delivery delay (ms) since the watchdog last read it: the OS
/// input timestamp against GetTickCount on arrival. Written by the hooks with a
/// relaxed fetch_max, only at debug level.
static HOOK_DELAY_MAX: AtomicU32 = AtomicU32::new(0);

/// Hook side of HOOK_DELAY_MAX. Hook-legal: one tick read and one relaxed
/// atomic, no lock, no allocation.
#[inline]
fn hook_delay_note(event_time: u32) {
    // Signed: an event stamped a tick after our read must not wrap to 49 days.
    let late = unsafe { GetTickCount() }.wrapping_sub(event_time) as i32;
    if late > 0 {
        HOOK_DELAY_MAX.fetch_max(late as u32, Ordering::Relaxed);
    }
}

/// One line of counters, for diagnostics and the watchdog's debug tick.
fn counters_line() -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for (name, n) in EVC_NAMES.iter().zip(EV_COUNTS.iter()) {
        let _ = write!(s, "{name}={} ", n.load(Ordering::Relaxed));
    }
    let gdi = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    // A flag stuck at true is a bar title frozen for good with no error
    // anywhere (BAR-10), so it is shown next to the queue it gates.
    let _ = write!(
        s,
        "swp={} swp_skipped={} gdi={gdi} cmdq={} bar_refresh_queued={} focus_refused={} focus_missed={} winevent_failed={:#x} {}",
        SWP_CALLS.load(Ordering::Relaxed),
        SWP_SKIPPED.load(Ordering::Relaxed),
        CMDQ.lock().unwrap().len(),
        BAR_REFRESH_QUEUED.load(Ordering::Relaxed),
        FOCUS_REFUSED.load(Ordering::Relaxed),
        FOCUS_MISSED.load(Ordering::Relaxed),
        WINEVENT_HOOKS_FAILED.load(Ordering::Relaxed),
        wp_counters()
    );
    s
}

// =========================================================================
// Thread scheduling
// =========================================================================
// Every Astur window but the hidden focus sink (#25, held only while focus is
// on nothing) is WS_EX_NOACTIVATE, so the process is rarely in focus:
// Windows gives it at best Medium QoS (Low when no bar is visible), and every
// thread runs at NORMAL. Under load a hook callback, a command wake-up or an
// animation frame then queues behind the user's own busy threads, and on a
// hybrid CPU on battery it can land on an efficiency core (EVENTS-12). So the
// threads a user waits on are raised a little and opted into HighQoS. Not
// measured here; the expected gain is ~0 on an idle desktop on AC.
//
// Hard rules (each one is a way to break the hooks or starve the desktop):
//   * Nothing below THREAD_PRIORITY_NORMAL. The icon, filesearch, stats,
//     wallpaper, state, mru, config-watcher, ipc and capture threads all hold
//     std Mutexes (SRW locks: no priority inheritance) that the main, manager
//     and launcher threads also take. A starved holder can keep the main
//     thread blocked past LowLevelHooksTimeout, and Windows then removes the
//     hooks without a word.
//   * Manager >= compositors, so a compositor can never outrun the placement
//     it is covering and reveal it early.
//   * The main thread (hooks, WinEvents, bars, tray, marker) at most HIGHEST,
//     never TIME_CRITICAL: bar GDI paints would then preempt the apps.
//   * No MMCSS: its DisplayPostProcessing class is scheduled above DWM and
//     audio. Plain SetThreadPriority in the normal class tops out at 15,
//     below MMCSS's 16+, so it cannot starve either.
//   * No process-wide IGNORE_TIMER_RESOLUTION and no priority-class change:
//     std::thread::sleep already uses a high-resolution waitable timer, and
//     whether process-level power state reaches the apps Astur launches is
//     undocumented. Thread-level settings sidestep that question.
//   * None of these threads busy-waits: each blocks on a condvar or a message
//     loop when idle, so raising them costs nothing at rest.

/// The threads Astur raises: the ones between an input and what it causes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThreadRole {
    /// LL hooks, WinEvents, bars, tray and marker (the process main thread).
    Main,
    /// Owns all window state and runs every command.
    Manager,
    /// glide_worker and transition_worker: the cosmetic overlays.
    Compositor,
    /// The Alt+Space picker: keystroke to repaint.
    Launcher,
}

fn role_priority(role: ThreadRole) -> THREAD_PRIORITY {
    match role {
        ThreadRole::Manager => THREAD_PRIORITY_HIGHEST,
        ThreadRole::Main | ThreadRole::Compositor | ThreadRole::Launcher => {
            THREAD_PRIORITY_ABOVE_NORMAL
        }
    }
}

/// Raise the calling thread for `role` and opt it into HighQoS. Called first
/// thing in each such thread: a new thread starts at NORMAL whatever its
/// parent runs at. A refusal (HighQoS needs Windows 10 1709+) is logged and
/// the thread carries on at whatever it got.
fn raise_current_thread(role: ThreadRole) {
    unsafe {
        if let Err(e) = SetThreadPriority(GetCurrentThread(), role_priority(role)) {
            log_info!("{role:?} thread: priority unchanged ({e})");
        }
        // ControlMask EXECUTION_SPEED with StateMask 0 = "never throttle this
        // thread's execution speed", i.e. explicit HighQoS.
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        if let Err(e) = SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            &state as *const _ as *const c_void,
            core::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        ) {
            log_info!("{role:?} thread: HighQoS not set ({e})");
        }
    }
}

/// std::thread::spawn with a name (std sets it through SetThreadDescription,
/// resolved at run time), so WPA, a debugger and a crash dump can tell the
/// threads apart. Fails exactly like std::thread::spawn: a panic.
fn spawn_named<F>(name: &str, f: F)
where
    F: FnOnce() + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(f)
        .expect("failed to spawn thread");
}

// =========================================================================
// DPI
// =========================================================================
// Astur declares per-monitor-v2 awareness in `main()`, so every rect it reads
// from Win32 and every rect it hands back is in PHYSICAL pixels on the monitor
// concerned. Before that (<= 2.1.2) Windows virtualised the whole desktop to
// 96 DPI and tiles landed in the top-left 1/scale of a scaled screen — GitHub
// issue #5.
//
// The consequence is that every pixel in the config is a LOGICAL pixel at 100%
// and has to be scaled by the DPI of the monitor the chrome is drawn on before
// it becomes a real pixel. Tiling geometry needs no scaling at all: the work
// area already arrives in physical pixels.
//
// The scaling is applied inside the `bar_*` / `la_*` accessor functions rather
// than at 60-odd call sites, so a call site cannot forget. Each accessor reads
// one atomic holding the DPI of the surface currently being drawn:
//   * `BAR_PAINT_DPI` — set at the top of `paint_bar` from that bar's own
//     window DPI. All bar painting is on the main thread, one bar at a time.
//   * `UI_DPI` — set when the launcher or the system menu places itself. Both
//     are single popups that live on one monitor at a time.

const DPI_BASE: u32 = 96;

/// DPI of the bar currently being painted (96 until the first paint).
static BAR_PAINT_DPI: AtomicU32 = AtomicU32::new(DPI_BASE);
/// DPI of the monitor the launcher / system menu was last placed on.
static UI_DPI: AtomicU32 = AtomicU32::new(DPI_BASE);

/// Scale a configured (logical, 100%) pixel value to physical pixels.
#[inline]
fn dpi_px(px: i32, dpi: u32) -> i32 {
    if dpi == DPI_BASE {
        return px;
    }
    ((px as i64 * dpi as i64) / DPI_BASE as i64) as i32
}

#[inline]
fn bar_dpi() -> u32 {
    BAR_PAINT_DPI.load(Ordering::Relaxed)
}

#[inline]
fn ui_dpi() -> u32 {
    UI_DPI.load(Ordering::Relaxed)
}

/// Effective DPI of one monitor (96 = 100%). Per-monitor, so a mixed-DPI desk
/// is handled correctly. Falls back to 96 when the query fails.
unsafe fn monitor_dpi(hmon: isize) -> u32 {
    let (mut x, mut y) = (DPI_BASE, DPI_BASE);
    if GetDpiForMonitor(
        HMONITOR(hmon as *mut c_void),
        MDT_EFFECTIVE_DPI,
        &mut x,
        &mut y,
    )
    .is_err()
    {
        return DPI_BASE;
    }
    x.max(DPI_BASE)
}

/// DPI of the monitor a window is on, via the window itself (correct even
/// mid-move between two monitors of different scale).
unsafe fn window_dpi(h: HWND) -> u32 {
    let d = GetDpiForWindow(h);
    if d == 0 {
        DPI_BASE
    } else {
        d.max(DPI_BASE)
    }
}

/// DPI of the monitor under a screen point.
unsafe fn dpi_at(pt: POINT) -> u32 {
    monitor_dpi(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize)
}

// --- tunables -------------------------------------------------------------
const MIN_W: i32 = 120;
const MIN_H: i32 = 80;
// When grabbing a maximized window, shrink it to this fraction of the monitor
// work area (in each dimension) and center it on the cursor.
const RESTORE_NUM: i32 = 1;
const RESTORE_DEN: i32 = 2;
// Red L-shaped corner bracket shown while resizing: total arm length and the
// thickness of each arm (px).
const MARK_LEN: i32 = 28;
const MARK_THICK: i32 = 4;
/// DPI of the monitor the current drag started on. Sampled once at button-down
/// (never per WM_MOUSEMOVE — the hook is on the OS-wide input path), so the
/// bracket and the drag outline are the same physical size at every scale.
static DRAG_DPI: AtomicU32 = AtomicU32::new(DPI_BASE);
#[inline]
fn drag_dpi() -> u32 {
    DRAG_DPI.load(Ordering::Relaxed)
}
// Top corners sit on the very top edge; lift the bracket up slightly so it reads
// as hugging the corner instead of sitting inside the title bar.
const MARK_TOP_LIFT: i32 = 8;
// Window class for the transient workspace-slide overlay.
const SLIDE_CLASS: PCWSTR = w!("astur_slide");

/// Longest configured animation_ms whose slide / glide overlays let input
/// through (SWITCH-14).
const CLICK_THROUGH_MAX_MS: i32 = 250;

/// Shortest glide on a scrolling strip (owner decision D4, the tuning knob).
/// At most CLICK_THROUGH_MAX_MS, so a floored glide stays click-through.
const STRIP_GLIDE_MIN_MS: i32 = 200;
const _: () = assert!(STRIP_GLIDE_MIN_MS <= CLICK_THROUGH_MAX_MS);

/// Extended style for the slide and glide overlays. Up to
/// CLICK_THROUGH_MAX_MS they are layered + transparent, so clicks, the wheel
/// and Alt+drag go straight to the real windows, which are already at their
/// final place underneath; before, the overlay ate every work-area click for
/// the whole animation (140-245 ms at the defaults), and an Alt+drag started
/// in that window grabbed the overlay itself (WindowFromPoint skips only
/// layered + transparent windows; drag_root_at now refuses an overlay, so
/// such a drag is lost rather than misdirected). The trade-off, accepted:
/// during the animation a click acts on the final layout while old or
/// in-between frames still show. At the default 140 ms that is under
/// reaction time, like the animations-off path; the config allows up to
/// 2000 ms, where a misdirected click would be noticeable, so longer
/// animations keep blocking input.
fn overlay_ex_style(animation_ms: i32) -> WINDOW_EX_STYLE {
    let base = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    if animation_ms <= CLICK_THROUGH_MAX_MS {
        base | WS_EX_LAYERED | WS_EX_TRANSPARENT
    } else {
        base
    }
}

/// A layered overlay shows nothing until it has attributes, so a failed SLWA
/// would leave the switch running uncovered with frame 0 never on screen.
/// Makes it opaque (alpha 255; never UpdateLayeredWindow, which fails after
/// SLWA and would break the GetDC blits). false = drop this overlay: the
/// caller treats it like a failed CreateWindowExW. Logged once.
unsafe fn overlay_make_visible(overlay: HWND, ex_style: WINDOW_EX_STYLE) -> bool {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !ex_style.contains(WS_EX_LAYERED) {
        return true;
    }
    if SetLayeredWindowAttributes(overlay, COLORREF(0), 255, LWA_ALPHA).is_ok() {
        return true;
    }
    if !LOGGED.swap(true, Ordering::Relaxed) {
        log_error!("overlay SetLayeredWindowAttributes failed; that switch or glide ran uncovered");
    }
    false
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    None,
    Move,
    Resize,
}

struct Drag {
    mode: Mode,
    generation: u64,
    hwnd: isize,
    // cursor position when the drag began (screen coords)
    origin_x: i32,
    origin_y: i32,
    // window rect when the drag began
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
    // for resize: which corner is being dragged
    left: bool,
    top: bool,
    // Latest pointer geometry, sampled by the manager once per frame.
    // The hook never renders a preview or positions a foreign window.
    cur_x: i32,
    cur_y: i32,
    cur_w: i32,
    cur_h: i32,
}

impl Drag {
    const fn new() -> Self {
        Drag {
            mode: Mode::None,
            generation: 0,
            hwnd: 0,
            origin_x: 0,
            origin_y: 0,
            win_x: 0,
            win_y: 0,
            win_w: 0,
            win_h: 0,
            left: false,
            top: false,
            cur_x: 0,
            cur_y: 0,
            cur_w: 0,
            cur_h: 0,
        }
    }
}

static STATE: Mutex<Drag> = Mutex::new(Drag::new());

// Live drag sampling is independent of mouse polling rate. The same manager
// owns live samples and final drops: no worker can overwrite a released rect.
const DRAG_FRAME_TIME: std::time::Duration = std::time::Duration::from_micros(8_333);
const DRAG_RETRY_TIME: std::time::Duration = std::time::Duration::from_millis(100);
static RETILE_AFTER_DRAG: AtomicBool = AtomicBool::new(false);
static NATIVE_DRAG: AtomicIsize = AtomicIsize::new(0);
// The window a native drag started on and its GetWindowRect size then (w <<
// 32 | h), set at MOVESIZESTART: a mosaic drop tells a title-bar move from a
// resize by it, not by the slot (an app can refuse a slot narrower than its
// minimum size). Taken once by that window's DragResized.
static NATIVE_DRAG_FROM: AtomicIsize = AtomicIsize::new(0);
static NATIVE_DRAG_SIZE: AtomicU64 = AtomicU64::new(0);

/// MOVESIZESTART: note `h`'s size. Not for a maximised window: Windows
/// restores it during the drag, so its start size says nothing about a
/// resize (the slot comparison decides). IsZoomed and GetWindowRect send
/// the app no message, so this is safe in the WinEvent callback on a hung
/// app.
unsafe fn native_drag_start(h: isize) {
    let mut r = RECT::default();
    let ok = !IsZoomed(hwnd_from(h)).as_bool() && GetWindowRect(hwnd_from(h), &mut r).is_ok();
    let size = (((r.right - r.left) as u32 as u64) << 32) | (r.bottom - r.top) as u32 as u64;
    NATIVE_DRAG_SIZE.store(size, Ordering::Relaxed);
    NATIVE_DRAG_FROM.store(if ok { h } else { 0 }, Ordering::Release);
}

/// The size native_drag_start noted for `h`, taken once.
fn native_drag_start_size(h: isize) -> Option<(i32, i32)> {
    NATIVE_DRAG_FROM
        .compare_exchange(h, 0, Ordering::Acquire, Ordering::Relaxed)
        .ok()?;
    let v = NATIVE_DRAG_SIZE.load(Ordering::Relaxed);
    Some(((v >> 32) as i32, v as i32))
}

/// Whether a mosaic drop resized its window rather than moved it: more than
/// RESIZE_SLOP_PX apart on either axis. A native drag with a noted start
/// size compares that with its release size (`end`, both GetWindowRect);
/// otherwise the slot with the dropped frame `got`.
fn mosaic_drop_resized(
    start: Option<(i32, i32)>,
    end: (i32, i32),
    slot: (i32, i32),
    got: (i32, i32),
) -> bool {
    let (a, b) = start.map_or((slot, got), |s| (s, end));
    (a.0 - b.0).abs() > RESIZE_SLOP_PX || (a.1 - b.1).abs() > RESIZE_SLOP_PX
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DragFrame {
    hwnd: isize,
    rect: RECT,
    resize: bool,
}

struct DragPlacement {
    frame: DragFrame,
    before: RECT,
    sent: Instant,
}

fn drag_placement_pending(before: RECT, live: RECT, frame: DragFrame) -> bool {
    let at_target = live.left == frame.rect.left
        && live.top == frame.rect.top
        && (!frame.resize || live == frame.rect);
    live == before && !at_target
}

fn drag_frame(s: &Drag, last: Option<DragFrame>, generation: u64) -> Option<DragFrame> {
    // A fast release/re-grab can replace STATE before its lifecycle commands
    // are processed. Never sample the new drag ahead of the old final drop.
    if s.mode == Mode::None || s.generation != generation {
        return None;
    }
    let frame = DragFrame {
        hwnd: s.hwnd,
        rect: RECT {
            left: s.cur_x,
            top: s.cur_y,
            right: s.cur_x + s.cur_w,
            bottom: s.cur_y + s.cur_h,
        },
        resize: s.mode == Mode::Resize,
    };
    (Some(frame) != last).then_some(frame)
}

/// Manager only, including the final move on release. SWP_NOSIZE preserves the
/// app's DPI-adjusted size when a move crosses monitors at different scales.
unsafe fn place_drag(frame: DragFrame) -> bool {
    let r = frame.rect;
    let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING;
    if !frame.resize {
        flags |= SWP_NOSIZE;
    }
    last_sent_forget(frame.hwnd);
    SWP_CALLS.fetch_add(1, Ordering::Relaxed);
    SetWindowPos(
        hwnd_from(frame.hwnd),
        None,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        foreign_swp_flags(flags, ASYNC_WINDOW_POS.load(Ordering::Relaxed)),
    )
    .is_ok()
}

/// Copy under STATE, then release it before any Win32 call. A busy app must
/// never hold the input hook's mutex while processing a position request.
unsafe fn place_drag_frame(last: &mut Option<DragPlacement>, generation: u64) {
    let frame = drag_frame(
        &STATE.lock().unwrap(),
        last.as_ref().map(|p| p.frame),
        generation,
    );
    let Some(frame) = frame else { return };
    let hwnd = hwnd_from(frame.hwnd);
    let before = window_rect_of(frame.hwnd);
    if !IsWindowVisible(hwnd).as_bool() || IsHungAppWindow(hwnd).as_bool() {
        return;
    }
    if let Some(pending) = last.as_ref() {
        // Do not post a frame's worth of requests into a slow app every tick.
        // Wait for its geometry to progress; a bounded retry also lets apps
        // that reject/constrain a rectangle respond to a later pointer target.
        if pending.frame.hwnd == frame.hwnd
            && drag_placement_pending(pending.before, before, pending.frame)
            && pending.sent.elapsed() < DRAG_RETRY_TIME
        {
            return;
        }
    }
    if place_drag(frame) {
        *last = Some(DragPlacement {
            frame,
            before,
            sent: Instant::now(),
        });
    }
}

fn begin_drag(src: isize, generation: u64) {
    // The click is swallowed: with a passed-through Win or Alt held, its
    // release would open Start or a menu bar.
    unsafe { mask_main() };
    cancel_glide();
    // Wakes the idle manager; subsequent mouse moves only replace STATE.
    push_cmd(Cmd::DragStarted(src, generation));
}

/// Commit the final resize rect in one SetWindowPos (posted, not
/// waited on, with async placement: see `foreign_swp_flags`). Runs on the
/// MANAGER thread (DragMoved/DragResized/DragUnmaximize handlers), never on a
/// hook. Handles floating windows (which keep this dropped rect) and tiled ones
/// (which retile over it) alike.
unsafe fn commit_rect(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
    last_sent_forget(hwnd);
    SWP_CALLS.fetch_add(1, Ordering::Relaxed);
    let _ = SetWindowPos(
        hwnd_from(hwnd),
        None,
        x,
        y,
        w,
        h,
        foreign_swp_flags(
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            ASYNC_WINDOW_POS.load(Ordering::Relaxed),
        ),
    );
}

/// Post, rather than wait for, every SetWindowPos on an app's window (config
/// `async_window_pos`, default on; TILE-1). A synchronous cross-process
/// SetWindowPos returns only after that app's thread has handled the move
/// (WM_NCCALCSIZE, WM_WINDOWPOSCHANGED, its WM_SIZE relayout), so a retile
/// cost the SUM of every changed app's handling, serially on the manager
/// thread, and one hung app stalled it without limit. Posted, each app handles
/// its own request in parallel: the layout is done after the slowest app, and
/// the manager is free for the next command at once.
///
/// This does NOT make the manager hang-proof. These stay synchronous and can
/// still block on a hung app: switch_plain's ShowWindow hide/show, the
/// refresh_monitors re-show, Cmd::Add's hide, the scratchpad show/hide,
/// SW_RESTORE, BringWindowToTop and SetWindowLongW. Only commands that just
/// place windows stop waiting.
///
/// Consequences handled elsewhere, because a SetWindowPos no longer means the
/// window is there yet: the cursor warp centres on the requested tile, not the
/// live rect (`center_cursor_on`); drag drops place directly without a capture;
/// the border correction rejects a read that straddles a landing
/// (`adjust_for_border`). Set by apply_hook_config; a reload that turns it off
/// while a posted move is still queued can land that older rect after a newer
/// synchronous one, once, until the next retile.
static ASYNC_WINDOW_POS: AtomicBool = AtomicBool::new(true);

/// Flags for a SetWindowPos on an app's (foreign) window: `base`, plus
/// SWP_ASYNCWINDOWPOS when async placement is on. Every such call goes through
/// here (set_pos_raw, commit_rect, place_drag) so the requests
/// one window gets are all posted, FIFO in its queue, or all synchronous:
/// mixing the two could land an older rect after a newer one. ShowWindow and
/// SetWindowPlacement stay synchronous; each is followed, in the same call, by
/// a posted SetWindowPos, so the newest rect still lands last. Exception:
/// unpark_window with `reveal` (exit restore, rescue of a hidden entry)
/// always posts, move and placement alike. Nothing places after an exit, and
/// a rescued hidden window is adopted only once its posted show (queued
/// ahead of the move) has run.
fn foreign_swp_flags(base: SET_WINDOW_POS_FLAGS, async_on: bool) -> SET_WINDOW_POS_FLAGS {
    if async_on {
        base | SWP_ASYNCWINDOWPOS
    } else {
        base
    }
}

/// A screen rect as WINDOWPLACEMENT's rcNormalPosition. For a top-level window
/// without WS_EX_TOOLWINDOW that is workspace coordinates: screen coordinates
/// shifted by where the work area starts inside its monitor (a top or left
/// taskbar), `work_off` = rcWork origin minus rcMonitor origin. NOT minus the
/// work area's own screen origin: on a secondary monitor that would restore the
/// window onto the primary one. Tool windows use screen coordinates as is.
fn placement_to_workspace(r: RECT, work_off: (i32, i32), toolwindow: bool) -> RECT {
    if toolwindow {
        return r;
    }
    RECT {
        left: r.left - work_off.0,
        top: r.top - work_off.1,
        right: r.right - work_off.0,
        bottom: r.bottom - work_off.1,
    }
}

/// Un-maximize straight to `r` (screen coordinates) in one synchronous
/// SetWindowPlacement: one app relayout, to the right size. Only showCmd and
/// the normal rect change; flags and the min/max positions are the window's
/// own. SW_SHOWNORMAL activates like the SW_RESTORE it replaces (a floating
/// drop never gets a focus_window of its own). False when it did not take, or
/// the window is somehow still maximised: the caller falls back to SW_RESTORE.
unsafe fn unmaximize_to(hwnd: HWND, r: RECT) -> bool {
    let mut wp = WINDOWPLACEMENT {
        length: core::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if GetWindowPlacement(hwnd, &mut wp).is_err() {
        return false;
    }
    let mut mi = MONITORINFO {
        cbSize: core::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
        return false;
    }
    let work_off = (
        mi.rcWork.left - mi.rcMonitor.left,
        mi.rcWork.top - mi.rcMonitor.top,
    );
    let tool = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
    wp.rcNormalPosition = placement_to_workspace(r, work_off, tool);
    wp.showCmd = SW_SHOWNORMAL.0 as u32;
    SetWindowPlacement(hwnd, &wp).is_ok() && !IsZoomed(hwnd).as_bool()
}

// =========================================================================
// Tile placement is instant: one SetWindowPos per window. Astur renders no
// window pixels (DWM does), so the only positional "animation" possible was
// interpolating SetWindowPos over time — it landed windows unreliably across
// apps and cost a per-frame cross-process DWM round-trip, so it was removed in
// favour of going straight to the target. The workspace-switch slide (a GDI
// compositor over screen captures in its own overlay, see run_transition) is a
// separate cosmetic effect and is kept; ease_in_out_cubic below paces it.
// =========================================================================
/// Symmetric ease: slow start, fast middle, slow stop. Avoids the big first-frame
/// leap an ease-OUT gives a slide (which read as "jumpy").
#[inline]
fn ease_in_out_cubic(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - (u * u * u) / 2.0
    }
}

/// The incoming image's opacity at fade progress `t`: exactly 0 (the outgoing
/// frame, what frame 0 shows) for t <= 0, exactly 255 (the incoming snapshot,
/// pixel-aligned with the real windows underneath) for t >= 1. The slide's
/// symmetric ease, not an ease-out: ease-out put up to 43% of a 100 ms fade
/// on the first composed frame (a hard start), then spent its last 40%
/// changing by under 7% (a dead tail). Both curves peak at slope 3, so the
/// largest one-frame step (~42% at 100 ms, ~32% at 140 ms, 60 Hz) is the
/// same; it only moves to mid-fade, where the two images are already mixed.
#[inline]
fn fade_alpha(t: f64) -> u8 {
    (255.0 * ease_in_out_cubic(t.clamp(0.0, 1.0))).round() as u8
}

/// Workspace-switch animation style. Parsed once per switch from the config
/// string; cheap enough not to cache.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WsAnim {
    Off,
    Slide,
    Fade,
}

impl WsAnim {
    fn from_cfg(cfg: &Config) -> WsAnim {
        // Back-compat: workspace_slide = false forces off regardless of the style.
        if !cfg.workspace_slide {
            return WsAnim::Off;
        }
        match cfg.workspace_anim.as_str() {
            "off" => WsAnim::Off,
            "fade" => WsAnim::Fade,
            _ => WsAnim::Slide,
        }
    }
}

/// The rect set_pos_raw last sent each window, for skip-unchanged placement.
/// Every caller is the manager thread (tests aside); the mutex is the guard
/// for anything else, never contended. Any other path that queues a move on a
/// foreign window (commit_rect, place_drag) forgets the window here, so a
/// skip can never strand a move of theirs still in flight. sync_managed
/// prunes untracked windows; a recycled HWND is caught by the live-rect half.
static LAST_SENT: Mutex<Option<HashMap<isize, RECT>>> = Mutex::new(None);

/// Placements set_pos_raw skipped as already in place. Diagnostics, next to
/// SWP_CALLS in the counters line.
static SWP_SKIPPED: AtomicU64 = AtomicU64::new(0);

/// Can a placement to `target` be skipped? Only when the window is there now
/// (`live`, GetWindowRect) AND the last rect Astur sent it is `target`. Live
/// alone is not enough with posted placement: a read can predate an earlier
/// move still queued in the app, which would then land after the skip. Sent
/// alone misses the app or the user moving the window since.
fn placement_unchanged(live: Option<RECT>, sent: Option<RECT>, target: RECT) -> bool {
    live == Some(target) && sent == Some(target)
}

fn last_sent_forget(h: isize) {
    if let Some(m) = LAST_SENT.lock().unwrap().as_mut() {
        m.remove(&h);
    }
}

/// Move a window with no activation/zorder side effects (instant tile placement
/// and the workspace-slide reveal). Posted when async placement is on. Skipped
/// when the window is already at `r` (placement_unchanged): each move wakes
/// the app's UI thread for a relayout, and a switch re-places every incoming
/// window that is usually already there.
unsafe fn set_pos_raw(h: isize, r: RECT) {
    // Exit restore under way or done: a placement now would re-park a window
    // it brought back (backstop for a command that outlived its wait).
    if EXITING.load(Ordering::Relaxed) {
        return;
    }
    let mut live = RECT::default();
    let live = GetWindowRect(hwnd_from(h), &mut live)
        .is_ok()
        .then_some(live);
    {
        let mut sent = LAST_SENT.lock().unwrap();
        let sent = sent.get_or_insert_with(HashMap::new);
        if placement_unchanged(live, sent.get(&h).copied(), r) {
            SWP_SKIPPED.fetch_add(1, Ordering::Relaxed);
            return;
        }
        // Recorded before the call. If it fails the window is elsewhere, and
        // the live half keeps the next placement from being skipped.
        sent.insert(h, r);
    }
    SWP_CALLS.fetch_add(1, Ordering::Relaxed);
    let _ = SetWindowPos(
        hwnd_from(h),
        None,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        foreign_swp_flags(
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSENDCHANGING,
            ASYNC_WINDOW_POS.load(Ordering::Relaxed),
        ),
    );
}

// Set by the keyboard hook while the reserved main key (MAIN_VK: Left Alt or
// Caps Lock) is physically held; it is blocked from apps. Never set when the
// main key is passed through (Win, Alt, Ctrl+Win).
static MAIN_DOWN: AtomicBool = AtomicBool::new(false);
// True while we are feeding the system a synthetic Alt so Alt+Tab keeps working
// despite the physical Alt being blocked from everything.
static FAKE_ALT: AtomicBool = AtomicBool::new(false);
// Handle of the red corner-marker overlay window.
static MARKER_HWND: AtomicIsize = AtomicIsize::new(0);
// True only while a move/resize drag is in progress. Lets the global mouse hook
// skip the STATE mutex on every mouse-move when nothing is being dragged — and
// system-wide mouse-move is the single hottest path through this process.
static ANY_DRAG: AtomicBool = AtomicBool::new(false);

#[inline]
unsafe fn vk_down(vk: VIRTUAL_KEY) -> bool {
    (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0
}

/// True for any modifier key's virtual-key code. The low-level keyboard hook
/// reports the SPECIFIC left/right codes (`VK_LSHIFT`/`VK_RSHIFT`, `VK_LMENU`,
/// `VK_LCONTROL`…), never the generic aggregate (`VK_SHIFT` etc.). Capture modes
/// (launcher / system menu) MUST let these fall through to the system: swallowing
/// a modifier key-up while a menu is open leaves the global async key state (what
/// `GetAsyncKeyState` reads) reporting that modifier stuck down — the "phantom
/// Shift" bug when a menu is opened with Alt+Shift+Space and Shift is released
/// before the menu closes. Includes the generic codes for injected events too.
/// Win and a reserved Caps Lock count too: Win can be the main key, and the
/// reserved key's own tracking runs after the capture modes, which would
/// otherwise eat its release and leave it held for good. A Win press while
/// a popup is open reaches the shell (it may open Start over the launcher).
#[inline]
fn is_modifier_vk(vk: u32) -> bool {
    vk == VK_SHIFT.0 as u32
        || vk == VK_LSHIFT.0 as u32
        || vk == VK_RSHIFT.0 as u32
        || vk == VK_MENU.0 as u32
        || vk == VK_LMENU.0 as u32
        || vk == VK_RMENU.0 as u32
        || vk == VK_CONTROL.0 as u32
        || vk == VK_LCONTROL.0 as u32
        || vk == VK_RCONTROL.0 as u32
        || vk == VK_LWIN.0 as u32
        || vk == VK_RWIN.0 as u32
        || vk == MAIN_VK.load(Ordering::Relaxed)
}

/// Does a reserved Left Alt swallow this key when no hotkey claims it? Apps
/// never see Left Alt, so Alt+key arrived as the bare key: Alt+D typed 'd',
/// Alt+Delete deleted the selection, Alt+F4 sent F4. Yes for keys that type,
/// edit or navigate. No for modifiers and Win (a swallowed modifier up sticks
/// it down, see `is_modifier_vk`), Tab (the Alt+Tab path owns it), PrintScreen,
/// Pause, the lock and IME keys, F13-F24 (macro keys), and the volume, media,
/// browser and launch keys: they act system-wide and type nothing, and an
/// unknown key keeps today's pass-through. Keyed by VK only, so a configurable
/// reserved main key reuses it as is.
#[inline]
fn swallow_unbound(vk: u32) -> bool {
    match vk {
        0x08 | 0x0C | 0x0D | 0x1B => true, // Backspace, Clear (numpad 5), Enter, Esc
        0x20..=0x28 | 0x2D | 0x2E => true, // Space, PgUp/Dn, End, Home, arrows, Ins, Del
        0x30..=0x39 | 0x41..=0x5A => true, // digits, letters
        0x5D | 0x60..=0x6F | 0x70..=0x7B => true, // Apps, numpad, F1-F12
        0xBA..=0xC2 | 0xDB..=0xDF | 0xE2 => true, // OEM punctuation, ABNT, ISO < > key
        _ => false,
    }
}

/// Per VK, the fate of its last down that would have reached an app (the end
/// of `keyboard_proc`; every other path swallows its down): 0 none, 1 passed,
/// 2 swallowed by `swallow_unbound`. Its up is swallowed exactly when that
/// down was, Alt released or not. A key already passed stays passed through
/// its auto-repeats, or a repeat under a fresh Left Alt would eat the up and
/// leave the key stuck down in the app. Hook thread only. A stale 2 (an up the
/// hook never saw) clears on the next press that passes, or is spent by the
/// next up the hook sees, which still passes if the OS holds the key (a down
/// it took while the hook was blind). An up the launcher / power menu capture
/// sees zeroes its slot too (it returns before the tail), or a stale 1 would
/// pass the next Left Alt+key bare. main_reset zeroes every slot.
static UNBOUND_KEY: [AtomicU8; 256] = [const { AtomicU8::new(0) }; 256];

/// Is the main key held? For the mouse (move, resize, Alt+wheel) and the
/// focus-follows-mouse pause.
#[inline]
unsafe fn main_held() -> bool {
    let vk = MAIN_VK.load(Ordering::Relaxed);
    if vk != 0 {
        // Trust the hook flag, but fall back to the live key state: a down the
        // hook missed (held at startup, an elevated foreground, unhooked) went
        // to the OS, so its async state is down. A swallowed one never is.
        return MAIN_DOWN.load(Ordering::Relaxed) || vk_down(VIRTUAL_KEY(vk as u16));
    }
    // Passed through to apps, so the async state is right.
    let bits = MAIN_BITS.load(Ordering::Relaxed);
    (bits & config::MOD_ALT == 0 || vk_down(VK_MENU))
        && (bits & config::MOD_WIN == 0 || vk_down(VK_LWIN) || vk_down(VK_RWIN))
        && (bits & config::MOD_CTRL == 0 || vk_down(VK_CONTROL))
}

// ---- hotkey table (the keyboard hook's whole lookup) ----

/// Every hotkey, indexed by `config::Bind::slot` (modifier set << 8 | VK);
/// a value is `config::Bind::entry`, 0 = unbound. 32 KiB of .bss. A key press
/// costs one atomic load here: no lock, no allocation, no scan (it replaced
/// three Mutexes and their linear scans). Written only by `publish_binds`.
static BINDS: [AtomicU32; 32 * 256] = [const { AtomicU32::new(0) }; 32 * 256];
/// VK of the reserved main key (VK_LMENU 0xA4, VK_CAPITAL 0x14), 0 when the
/// main key is passed through to apps. Left Alt until the first config
/// applies, which is today's default.
static MAIN_VK: AtomicU32 = AtomicU32::new(0xA4);
/// `MainKey::bits` of the main key, for `main_held` and the mouse mask.
static MAIN_BITS: AtomicU8 = AtomicU8::new(config::MOD_ALT);
/// Look chords up even while no reserved main key is held: the main key is
/// passed through, or some bind holds no reserved key (WIN+G under Left
/// Alt). False in the default config, so a key press with Left Alt up costs
/// what it always did: two loads.
static BIND_LIVE: AtomicBool = AtomicBool::new(false);
/// Read Win's state for a chord. Off under a reserved key with no Win bind:
/// Left Alt always ignored a held Win (LAlt+Win+J ran LAlt+J's action), and
/// it saves two calls per press.
static WIN_LIVE: AtomicBool = AtomicBool::new(false);
/// Serialises `publish_binds` (the watcher, IPC and manager reloads can
/// overlap). Never taken by a hook.
static BINDS_WRITE: Mutex<()> = Mutex::new(());
/// Sent to the marker window when the main key changes: the hold state of
/// the old one is meaningless (`main_reset` on the hooks' thread).
const WM_KEYS_RESET: u32 = WM_USER + 9;
/// The mask key: an unassigned VK. See `needs_mask`.
const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
/// A mouse chord (drag, eaten wheel) ran under a passed-through Win / Alt
/// main key: mask at that key's next up, not at the trigger. A mouse gesture
/// presses no other key, so Win / Alt keeps auto-repeating through it, and a
/// repeat after a trigger-time mask makes the release look lone again: Start
/// (or the menu bar) opens (#35; AutoHotkey's #MenuMaskKey masks at the up
/// for this reason). Set by `mask_main`, spent by keyboard_proc at a Win /
/// Alt up (injected too), dropped there at a fresh Win / Alt press (its up
/// was missed) and by `main_reset`. Both hooks run on one thread, so Relaxed
/// is enough.
static MASK_ON_UP: AtomicBool = AtomicBool::new(false);

/// Fill the hook's table from compiled binds and switch the main key. Each
/// slot goes straight from its old value to its new one (no zeroing pass),
/// so a press that lands mid-rewrite runs its key's old or new action, never
/// nothing. The flags follow with Release; the hook reads them with Acquire.
fn publish_binds(main: config::MainKey, binds: &[config::Bind]) {
    let mut table = vec![0u32; BINDS.len()];
    for b in binds {
        table[b.slot()] = b.entry();
    }
    let reserved = main.reserved_vk();
    // The bit only a held reserved key sets (Left Alt's ALT, Caps Lock's HYPER).
    let held_bit = if reserved == 0 { 0 } else { main.bits() };
    let _w = BINDS_WRITE.lock().unwrap();
    for (slot, &e) in BINDS.iter().zip(&table) {
        if slot.load(Ordering::Relaxed) != e {
            slot.store(e, Ordering::Release);
        }
    }
    let live = reserved == 0 || binds.iter().any(|b| b.mods & held_bit == 0);
    let win = reserved == 0 || binds.iter().any(|b| b.mods & config::MOD_WIN != 0);
    BIND_LIVE.store(live, Ordering::Release);
    WIN_LIVE.store(win, Ordering::Release);
    MAIN_BITS.store(main.bits(), Ordering::Release);
    if MAIN_VK.swap(reserved, Ordering::AcqRel) != reserved {
        let marker = MARKER_HWND.load(Ordering::Relaxed);
        if marker != 0 {
            unsafe {
                let _ = PostMessageW(hwnd_from(marker), WM_KEYS_RESET, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// The modifier set of a key press, spelled as `config::Bind::mods`. 0 when
/// no Alt, Win or reserved key is held: every bind holds one (compile_keys
/// refuses the rest), so plain typing stops after the first checks.
/// GetAsyncKeyState only for keys that reach the OS: a reserved key's own
/// presses are swallowed, so its async state never changes (MAIN_DOWN does).
#[inline]
unsafe fn live_mods(main_vk: u32, held: bool) -> u8 {
    let mut m = 0;
    if main_vk == VK_LMENU.0 as u32 {
        if held {
            m |= config::MOD_ALT; // Right Alt stays the apps' Alt
        }
    } else if vk_down(VK_MENU) {
        m |= config::MOD_ALT;
    }
    if WIN_LIVE.load(Ordering::Acquire) && (vk_down(VK_LWIN) || vk_down(VK_RWIN)) {
        m |= config::MOD_WIN;
    }
    if held && main_vk == VK_CAPITAL.0 as u32 {
        m |= config::MOD_HYPER;
    }
    if m == 0 {
        return 0;
    }
    if vk_down(VK_CONTROL) {
        m |= config::MOD_CTRL;
    }
    if vk_down(VK_SHIFT) {
        m |= config::MOD_SHIFT;
    }
    m
}

/// Must a bound chord (or a main-key drag / wheel) inject the mask key? Yes
/// when it holds a Win or Alt that apps see: on release the shell would open
/// Start, or the app its menu bar, as it saw a lone Win / Alt press. Any key
/// event in between stops that, and VK 0xE8 is unassigned, so nothing acts
/// on it (AutoHotkey's #MenuMaskKey; win-hotkeys, behind komorebi's whkd and
/// Seelen, sends 0xE8 when it blocks a key). A keyboard chord sends it at the
/// trigger, as win-hotkeys does; a mouse chord at the main key's up
/// (`MASK_ON_UP`). Reserved Left Alt never reaches apps, so its ALT needs none.
fn needs_mask(alt_reserved: bool, mods: u8) -> bool {
    mods & config::MOD_WIN != 0 || (mods & config::MOD_ALT != 0 && !alt_reserved)
}

unsafe fn inject_mask() {
    inject_key(VK_MASK, false);
    inject_key(VK_MASK, true);
}

/// A drag or wheel took a click under a passed-through Win or Alt main key:
/// mask its release (`MASK_ON_UP`, `needs_mask`). One store, no SendInput in
/// the mouse hook.
unsafe fn mask_main() {
    let mods = MAIN_BITS.load(Ordering::Relaxed);
    if MAIN_VK.load(Ordering::Relaxed) == 0 && needs_mask(false, mods) {
        MASK_ON_UP.store(true, Ordering::Relaxed);
    }
}

/// Any wheel under a held passed-through Win or Alt main key: mask its
/// release, as a drag does, or the shell sees a lone Win press and release and
/// opens Start (an app its menu bar). Eaten (bar, launcher, power menu) or
/// passed to the app (a monitor not scrolling, #35): the release is the same.
/// The MAIN_VK load first, so a reserved key (nothing to mask) costs no
/// key-state reads.
#[inline]
unsafe fn mask_wheel() {
    if MAIN_VK.load(Ordering::Relaxed) == 0 && main_held() {
        mask_main();
    }
}

/// Run a bound chord (keyboard hook, first press only). The launcher and
/// power menu open right here, as they always did; the rest is a command.
unsafe fn run_bind(e: u32) {
    let Some((action, arg)) = config::decode_bind(e) else {
        return;
    };
    let post = |hwnd: &AtomicIsize, open: &AtomicBool, other: &AtomicBool, msg, a| {
        let h = hwnd.load(Ordering::Relaxed);
        if h != 0 && !other.load(Ordering::Relaxed) && !open.swap(true, Ordering::Relaxed) {
            let _ = PostMessageW(hwnd_from(h), msg, WPARAM(a), LPARAM(0));
        }
    };
    match action {
        config::Action::Launcher => post(
            &LAUNCHER_HWND,
            &LAUNCHER_OPEN,
            &SYSMENU_OPEN,
            WM_LAUNCHER,
            LA_OPEN,
        ),
        config::Action::SystemMenu => post(
            &SYSMENU_HWND,
            &SYSMENU_OPEN,
            &LAUNCHER_OPEN,
            WM_SYSMENU,
            SM_OPEN,
        ),
        _ => {
            if let Some(c) = bind_cmd(action, arg) {
                push_cmd(c);
            }
        }
    }
}

/// A hotkey action's manager command. None for the two the hook runs itself.
fn bind_cmd(action: config::Action, arg: u16) -> Option<Cmd> {
    use config::Action as A;
    let edge = |last, carry| Cmd::ColumnEdge { last, carry };
    Some(match action {
        A::Launcher | A::SystemMenu => return None,
        A::FocusNext => Cmd::FocusDir(1),
        A::FocusPrev => Cmd::FocusDir(-1),
        A::SwapNext => Cmd::SwapDir(1),
        A::SwapPrev => Cmd::SwapDir(-1),
        A::ShrinkMaster => Cmd::ResizeMaster(-0.05),
        A::GrowMaster => Cmd::ResizeMaster(0.05),
        // The manager turns ResizeTile back into ResizeMaster off scrolling.
        A::ShrinkTile => Cmd::ResizeTile(-0.1),
        A::GrowTile => Cmd::ResizeTile(0.1),
        A::PromoteMaster => Cmd::PromoteMaster,
        A::ToggleTiling => Cmd::ToggleTiling,
        A::ToggleTabbed => Cmd::ToggleTabbed,
        A::ToggleFloat => Cmd::ToggleFloat,
        A::CloseWindow => Cmd::CloseFocused,
        A::CycleWidth => Cmd::CycleWidth,
        A::CycleHeight => Cmd::CycleHeight,
        A::CenterColumn => Cmd::CenterColumn,
        A::ConsumeLeft => Cmd::ConsumeOrExpel(-1),
        A::ConsumeRight => Cmd::ConsumeOrExpel(1),
        A::FirstColumn => edge(false, false),
        A::LastColumn => edge(true, false),
        A::MoveFirstColumn => edge(false, true),
        A::MoveLastColumn => edge(true, true),
        A::Terminal => Cmd::LaunchTerminal,
        A::Browser => Cmd::LaunchBrowser,
        A::FocusLeft => Cmd::FocusGeo(Dir::Left),
        A::FocusUp => Cmd::FocusGeo(Dir::Up),
        A::FocusRight => Cmd::FocusGeo(Dir::Right),
        A::FocusDown => Cmd::FocusGeo(Dir::Down),
        A::MoveLeft => Cmd::MoveGeo(Dir::Left),
        A::MoveUp => Cmd::MoveGeo(Dir::Up),
        A::MoveRight => Cmd::MoveGeo(Dir::Right),
        A::MoveDown => Cmd::MoveGeo(Dir::Down),
        A::NextLayout => Cmd::CycleLayout(1),
        A::PreviousLayout => Cmd::CycleLayout(-1),
        A::SwitchWorkspace => Cmd::Switch(arg as usize),
        A::MoveToWorkspace => Cmd::MoveToWs(arg as usize),
        A::Extra => Cmd::Extra(arg as usize),
    })
}

/// Forget a main-key hold whose release the hook cannot see: it lands on
/// another desktop (UAC, Ctrl+Alt+Del, lock screen), on an elevated
/// foreground (UIPI) or while the hooks are gone; or the main key changed.
/// A latched MAIN_DOWN turns every left click into a suppressed drag, every
/// Tab into Alt+Tab, and eats J/K/digits (and, via swallow_unbound, all
/// typing) until the key is pressed again. Nothing is injected: the release
/// the hook missed went to the OS, and one still to come is passed through by
/// keyboard_proc while the OS has the key down. Main thread only (the hooks'
/// own thread), so it never interleaves with keyboard_proc.
unsafe fn main_reset(why: &str) {
    if MAIN_DOWN.swap(false, Ordering::Relaxed) {
        log_info!("main key hold forgotten ({why})");
    }
    FAKE_ALT.store(false, Ordering::Relaxed);
    // A missed Win / Alt up would mask the next lone Start tap. Not the only
    // guard: the elevated-foreground reset runs only while a hold is tracked
    // (never for a passed-through key's mouse chord), so keyboard_proc also
    // drops the flag at the next fresh Win / Alt press.
    MASK_ON_UP.store(false, Ordering::Relaxed);
    // The switcher commits on a Left Alt release that will never come.
    if ALT_SWITCHER_MODE.swap(false, Ordering::Relaxed) {
        let h = LAUNCHER_HWND.load(Ordering::Relaxed);
        if h != 0 {
            let _ = PostMessageW(hwnd_from(h), WM_LAUNCHER, WPARAM(LA_CLOSE), LPARAM(0));
        }
    }
    // A hotkey whose key-up was missed would eat its next press, and a
    // passed key's missed up would let its next Left Alt chord through bare.
    for p in &PRESSED {
        p.store(false, Ordering::Relaxed);
    }
    for k in &UNBOUND_KEY {
        k.store(0, Ordering::Relaxed);
    }
}

/// Is a bound chord's key down as far as the hook knows (its PRESSED slot
/// set, its key-up not seen yet)?
fn hotkey_held() -> bool {
    PRESSED.iter().any(|p| p.load(Ordering::Relaxed))
}

#[inline]
fn drag_active() -> bool {
    ANY_DRAG.load(Ordering::Relaxed)
}

/// Does this marker-window message end Astur (exit restore, then quit)?
/// WM_CLOSE, or WM_ENDSESSION with wParam TRUE (the session really ends).
/// Never WM_QUERYENDSESSION or WM_ENDSESSION(FALSE): the shutdown can still
/// be cancelled there (an app refuses, the user cancels) and Astur keeps
/// running. DefWindowProc answers WM_QUERYENDSESSION TRUE.
fn exit_restore_msg(msg: u32, wparam: usize) -> bool {
    msg == WM_CLOSE || (msg == WM_ENDSESSION && wparam != 0)
}

/// WM_CLOSE on a bar, tab bar, launcher, power menu or slide overlay: hand it
/// to the marker, whose WM_CLOSE is the exit. `taskkill` without /F posts
/// WM_CLOSE only to the process's visible top-level windows, never the hidden
/// marker; DefWindowProc destroyed the bars and Astur ran on headless (a
/// destroyed launcher / power menu also left its capture flag eating every
/// key). All are WS_EX_NOACTIVATE, so Alt+F4 never reaches them.
unsafe fn close_to_marker() -> LRESULT {
    let marker = hwnd_from(MARKER_HWND.load(Ordering::Relaxed));
    let _ = PostMessageW(marker, WM_CLOSE, WPARAM(0), LPARAM(0));
    LRESULT(0)
}

/// WndProc for the marker window: nothing custom, the class brush paints it red.
unsafe extern "system" fn marker_wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if exit_restore_msg(msg, w.0) {
        // Graceful teardown paths for the no-console (windows-subsystem) build:
        // WM_CLOSE from a script, or from `taskkill` without /F via the bars
        // (`close_to_marker`: it posts only to visible windows, so every bar
        // forwards one); a logoff/shutdown that goes ahead ends in
        // WM_ENDSESSION(TRUE). Reveal every managed window and leave: the
        // restore is one-way (EXITING, set only by the restore, so a repeat
        // close skips it). (Hard kills skip all of this; the crash-rescue file
        // covers those on the next launch.)
        if !EXITING.load(Ordering::SeqCst) {
            restore_all_windows();
        }
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if msg == WM_DISPLAYCHANGE || msg == WM_DPICHANGED {
        // Do NOTHING synchronously here. Resolution, monitor add/remove and
        // scale changes all arrive as these two messages, often several in a
        // row, and the rebuild moves windows — which delivers more of them.
        // See `request_bar_rebuild`. The wallpaper crops are the wrong size
        // from this moment, not from when the manager gets to RefreshMonitors:
        // `wp_invalidate` is an atomic bump plus a condvar poke, nothing that
        // moves a window or sends a message.
        wp_invalidate();
        request_bar_rebuild(true);
        return LRESULT(0);
    } else if msg == WM_SETTINGCHANGE && w.0 == SPI_SETDESKWALLPAPER.0 as usize {
        // The wallpaper changed (us, Settings, a slideshow app): every cached
        // crop now shows the old one. Falls through to DefWindowProc.
        wp_invalidate();
    } else if msg == WM_SETTINGCHANGE && w.0 == SPI_SETWORKAREA.0 as usize {
        // A work area moved with no display change of its own: the taskbar
        // Explorer puts on a newly attached monitor can land after the
        // WM_DISPLAYCHANGE refresh, and auto-hide or an appbar changes it too.
        // Work areas are read only by enumerate_monitors, so without this the
        // tiles sit under that taskbar until the next display change
        // (TILE-11). Same coalesced request, nothing synchronous here (see
        // `request_bar_rebuild`), but only the work areas are re-read unless a
        // display change is folded into it. Falls through to DefWindowProc.
        request_bar_rebuild(false);
    } else if msg != 0 && msg == TASKBAR_CREATED_MSG.load(Ordering::Relaxed) {
        // Explorer (re)started: the wallpaper window is a new one.
        wp_explorer_restarted();
    } else if msg != 0 && msg == RESTART_MSG.load(Ordering::Relaxed) {
        // Settings' "Restart Astur now". Not once an exit restore began.
        if !EXITING.load(Ordering::SeqCst) {
            sysmenu_exec(SysAct::RestartAstur);
        }
        return LRESULT(0);
    } else if msg == WM_REBUILD_BARS {
        // The deferred rebuild, running on a clean stack.
        BARS_REBUILD_PENDING.store(false, Ordering::Relaxed);
        if !REBUILD_DISPLAY.swap(false, Ordering::Relaxed) {
            // Work area only (SPI_SETWORKAREA). Bars sit on the monitor rect,
            // not the work area, so nothing here moves; the manager re-reads
            // the work areas and does nothing if none changed.
            push_cmd(Cmd::RefreshWorkAreas);
            return LRESULT(0);
        }
        seed_fullscreen_windows();
        // Snapshots and per-DPI fonts were sized for the old scale.
        bar_fonts_clear();
        tab_bars_repaint();
        bar_icons_retire();
        bar_icons_sweep();
        ensure_bars();
        push_cmd(Cmd::RefreshMonitors);
        return LRESULT(0);
    } else if msg == WM_TAB_BARS {
        tab_bars_sync();
        return LRESULT(0);
    } else if msg == WM_RELOAD {
        // Config changed: drop the per-DPI fonts and rebuild bars (must happen
        // on this thread so it can't race a paint; they are rebuilt lazily on
        // the next paint, one per monitor DPI). Bar icons are NOT cleared (a
        // reload used to re-extract every one, LAUNCH-13): only a size no bar
        // uses now is retired, and freed once no snapshot can hold it.
        bar_fonts_clear();
        tab_bars_repaint();
        bar_icons_retire();
        bar_icons_sweep();
        if BAR_HEIGHT.load(Ordering::Relaxed) == 0 {
            for b in BARS.lock().unwrap().iter() {
                let _ = ShowWindow(hwnd_from(b.hwnd), SW_HIDE);
            }
        }
        // With no bar it drops the hidden bars' wheel areas: else the wheel
        // over that strip (RSB's, now) still went to Astur's own bar.
        ensure_bars();
    } else if msg == WM_REARM_HOOKS && !EXITING.load(Ordering::Relaxed) {
        // Watchdog says the OS dropped our hooks. Re-install on this thread —
        // low-level hooks belong to the thread that pumps their messages.
        // Never once an exit restore began: it removed them on purpose
        // (unhook_input), and a request posted before that is still queued
        // ahead of WM_QUIT. Falls through to DefWindowProc then.
        let hinst = HINSTANCE(
            GetModuleHandleW(None)
                .map(|m| m.0)
                .unwrap_or(core::ptr::null_mut()),
        );
        if install_hooks(hinst) {
            let n = HOOK_REARMS.fetch_add(1, Ordering::Relaxed) + 1;
            // First per watchdog episode at ERROR, then debug (see hook_watchdog).
            if !REARM_LOGGED.swap(true, Ordering::Relaxed) {
                log_error!("input hooks re-armed (re-arm #{n})");
            } else {
                log_debug!("input hooks re-armed (re-arm #{n})");
            }
        } else {
            log_error!("input hooks re-arm FAILED; Astur is deaf until restart");
        }

        // A main-key release while unhooked may have been missed.
        main_reset("hooks re-armed");
    } else if msg == WM_KEYS_RESET {
        main_reset("main key changed");
        return LRESULT(0);
    } else if msg == WM_BAR_MODE_CHANGED {
        // A maximized/fullscreen app entered or left one monitor. Rebuild only
        // bar runtime geometry; manager/window layout must not disturb the app.
        ensure_bars();
        // Tab bars hide over a fullscreen shown tab (see tab_bars_sync).
        tab_bars_sync();
    }
    DefWindowProcW(h, msg, w, l)
}

/// Inject one synthetic key event. Used to feed the system a real Alt (and Tab)
/// for the Alt+Tab passthrough while the physical Left Alt is blocked from
/// apps, and the mask key. Our own hook skips injected input.
unsafe fn inject_key(vk: VIRTUAL_KEY, up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    SendInput(&[input], core::mem::size_of::<INPUT>() as i32);
}

/// Low-level keyboard hook. A reserved main key (Left Alt, the default, or
/// Caps Lock) is blocked from every application so it never triggers menus
/// or Alt shortcuts; under reserved Left Alt, Alt+Tab is preserved by
/// synthesizing an injected Alt+Tab for the system while swallowing the
/// physical keys. A passed-through main key (Win, Alt, Ctrl+Win) reaches apps;
/// only bound keys are swallowed, with the mask key (`needs_mask`).
unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    hook_alive_stamp();
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if log_on(LOG_DEBUG) {
            hook_delay_note(kb.time);
        }
        // Let our own synthetic events through — this is how Alt+Tab reaches the
        // system despite the physical Alt being blocked.
        let injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
        // A mouse chord's mask (MASK_ON_UP): sent before this Win / Alt up,
        // which then passes. Injected ups count too: a remapped Win
        // (PowerToys, AutoHotkey, On-Screen Keyboard) is injected, and Astur
        // injects no Win / Alt while the flag can be set (send_chord's Win
        // down is a fresh press). A fresh press (the hook runs before the
        // async state updates, so a repeat reads down) drops a flag whose up
        // the hook never saw (an elevated foreground took it). Idle cost: one
        // load per key event.
        if MASK_ON_UP.load(Ordering::Relaxed) && matches!(kb.vkCode, 0x5B | 0x5C | 0xA4 | 0xA5) {
            if matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
                MASK_ON_UP.store(false, Ordering::Relaxed);
                inject_mask();
            } else if !vk_down(VIRTUAL_KEY(kb.vkCode as u16)) {
                MASK_ON_UP.store(false, Ordering::Relaxed);
            }
        }
        if !injected {
            let msg = wparam.0 as u32;
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
            // A keydown reveals a running motion (typing must reach the real
            // windows now), on whichever return this hook takes. Not a bare
            // modifier (it moves nothing and starts the next chord), and not
            // an Astur hotkey: its queued command re-aims the motion, so the
            // hotkey block below disarms this.
            let mut reveal = MotionReveal(
                down && !is_modifier_vk(kb.vkCode) && GLIDE_BUSY.load(Ordering::Acquire),
            );

            // Clear the auto-repeat guard on release.
            if up && (kb.vkCode as usize) < 256 {
                PRESSED[kb.vkCode as usize].store(false, Ordering::Relaxed);
            }
            // System-menu capture mode: route nav keys to the power menu while open.
            if SYSMENU_OPEN.load(Ordering::Relaxed) {
                let vk = kb.vkCode;
                if !is_modifier_vk(vk) {
                    if down {
                        let hs = SYSMENU_HWND.load(Ordering::Relaxed);
                        if hs != 0 {
                            let hwnd = hwnd_from(hs);
                            let post = |a: usize| {
                                let _ = PostMessageW(hwnd, WM_SYSMENU, WPARAM(a), LPARAM(0));
                            };
                            if vk == VK_ESCAPE.0 as u32 {
                                // Esc steps back one level (cancel confirm -> back to
                                // root -> close from root), same as Left/Backspace —
                                // so Esc in a submenu returns to the menu, not exit.
                                post(SM_BACK);
                            } else if vk == VK_RETURN.0 as u32 {
                                post(SM_ACTIVATE);
                            } else if vk == VK_UP.0 as u32 {
                                post(SM_UP);
                            } else if vk == VK_DOWN.0 as u32 {
                                post(SM_DOWN);
                            } else if vk == VK_LEFT.0 as u32 || vk == VK_BACK.0 as u32 {
                                post(SM_BACK);
                            }
                        }
                    } else if up {
                        // This return skips the hook tail's UNBOUND_KEY swap.
                        if let Some(s) = UNBOUND_KEY.get(vk as usize) {
                            s.store(0, Ordering::Relaxed);
                        }
                        if vk_down(VIRTUAL_KEY(vk as u16)) {
                            // Held from before the popup opened: its down
                            // reached the OS, so the up must pass or the key
                            // sticks down. (The hook runs before the async
                            // state updates.)
                            return CallNextHookEx(None, code, wparam, lparam);
                        }
                    }
                    return LRESULT(1); // swallow all non-modifier keys while open
                }
            }

            // Launcher capture mode: while the picker is open, route keys to it
            // and swallow them from the system. Modifiers fall through so the
            // main key's own bookkeeping (MAIN_DOWN / FAKE_ALT) still runs.
            if LAUNCHER_OPEN.load(Ordering::Relaxed) {
                let vk = kb.vkCode;
                if !is_modifier_vk(vk) {
                    if down {
                        let hl = LAUNCHER_HWND.load(Ordering::Relaxed);
                        if hl != 0 {
                            let hwnd = hwnd_from(hl);
                            let post = |a: usize, d: isize| {
                                let _ = PostMessageW(hwnd, WM_LAUNCHER, WPARAM(a), LPARAM(d));
                            };
                            if vk == VK_ESCAPE.0 as u32 {
                                post(LA_CLOSE, 0);
                            } else if vk == VK_RETURN.0 as u32 {
                                // Shift+Enter on a file opens its containing folder.
                                if vk_down(VK_SHIFT) {
                                    post(LA_ACTIVATE_ALT, 0);
                                } else {
                                    post(LA_ACTIVATE, 0);
                                }
                            } else if vk == VK_TAB.0 as u32 {
                                if ALT_SWITCHER_MODE.load(Ordering::Relaxed) {
                                    post(if vk_down(VK_SHIFT) { LA_UP } else { LA_DOWN }, 0);
                                } else {
                                    post(LA_TAB, 0); // toggle the wide column view
                                }
                            } else if vk == 0x74 {
                                // VK_F5
                                post(LA_REFRESH, 0);
                            } else if vk == VK_BACK.0 as u32 {
                                post(LA_BACK, 0);
                            } else if vk == VK_UP.0 as u32 {
                                post(LA_UP, 0);
                            } else if vk == VK_DOWN.0 as u32 {
                                post(LA_DOWN, 0);
                            } else if vk == VK_SPACE.0 as u32 {
                                post(LA_CHAR, ' ' as isize);
                            } else {
                                // Pack vk + scancode + Shift/CapsLock; the launcher
                                // thread runs ToUnicode (honours Shift — capitals and
                                // calculator symbols like + * ( ) — which
                                // MAPVK_VK_TO_CHAR did not). No conversion on the hook.
                                let shift = vk_down(VK_SHIFT);
                                let caps = (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0;
                                let packed = (vk as isize & 0xFFFF)
                                    | ((kb.scanCode as isize & 0xFFFF) << 16)
                                    | ((shift as isize) << 32)
                                    | ((caps as isize) << 33);
                                post(LA_KEY, packed);
                            }
                        }
                    } else if up {
                        // As in the power menu above.
                        if let Some(s) = UNBOUND_KEY.get(vk as usize) {
                            s.store(0, Ordering::Relaxed);
                        }
                        if vk_down(VIRTUAL_KEY(vk as u16)) {
                            return CallNextHookEx(None, code, wparam, lparam);
                        }
                    }
                    return LRESULT(1); // swallow all non-modifier keys while open
                }
            }

            // The reserved main key (Left Alt or Caps Lock): tracked here and
            // never shown to apps. Runs after the capture modes, which pass it
            // (is_modifier_vk), so an open popup can't eat its release.
            let main_vk = MAIN_VK.load(Ordering::Acquire);
            if main_vk != 0 && kb.vkCode == main_vk {
                if down {
                    MAIN_DOWN.store(true, Ordering::Relaxed);
                } else if up {
                    MAIN_DOWN.store(false, Ordering::Relaxed);
                    if ALT_SWITCHER_MODE.swap(false, Ordering::Relaxed) {
                        let h = LAUNCHER_HWND.load(Ordering::Relaxed);
                        if h != 0 {
                            let _ = PostMessageW(
                                hwnd_from(h),
                                WM_LAUNCHER,
                                WPARAM(LA_ACTIVATE),
                                LPARAM(0),
                            );
                        }
                    }
                    // Release the synthetic Alt so the system task switcher commits.
                    if FAKE_ALT.swap(false, Ordering::Relaxed) {
                        inject_key(VK_MENU, true);
                    } else if vk_down(VIRTUAL_KEY(main_vk as u16)) {
                        // The OS took this key's down (the hook was blind:
                        // elevated foreground, secure desktop (Alt+Y on UAC),
                        // unhooked, or held at startup). Swallowing the up
                        // would leave it down for every app and main_held()
                        // true for good: the phantom-Shift bug, for the main
                        // key. The hook runs before the async state updates,
                        // so this reads the state before this release.
                        return CallNextHookEx(None, code, wparam, lparam);
                    }
                }
                return LRESULT(1); // apps never see the reserved main key
            }
            let held = MAIN_DOWN.load(Ordering::Relaxed);
            let alt_reserved = main_vk == VK_LMENU.0 as u32;

            // Alt+Tab (and Alt+Shift+Tab) under reserved Left Alt: drive the
            // switcher with injected keys and swallow the physical Tab so it
            // isn't counted twice. Before the bind lookup: compile_keys
            // refuses any Left Alt + Tab bind.
            if kb.vkCode == VK_TAB.0 as u32 && held && alt_reserved {
                if ALT_TAB_REPLACE.load(Ordering::Relaxed) {
                    if down && !LAUNCHER_OPEN.swap(true, Ordering::Relaxed) {
                        ALT_SWITCHER_MODE.store(true, Ordering::Relaxed);
                        let h = LAUNCHER_HWND.load(Ordering::Relaxed);
                        if h != 0 {
                            let _ = PostMessageW(
                                hwnd_from(h),
                                WM_LAUNCHER,
                                WPARAM(LA_OPEN_SWITCHER),
                                LPARAM(0),
                            );
                        } else {
                            LAUNCHER_OPEN.store(false, Ordering::Relaxed);
                            ALT_SWITCHER_MODE.store(false, Ordering::Relaxed);
                        }
                    }
                } else if down {
                    if !FAKE_ALT.swap(true, Ordering::Relaxed) {
                        inject_key(VK_MENU, false);
                    }
                    inject_key(VK_TAB, false);
                    inject_key(VK_TAB, true);
                }
                return LRESULT(1);
            }

            // A bound chord (launcher, power menu, tiling keys, workspaces,
            // extra_hotkeys): one table load, swallowed from apps. With the
            // default config and Left Alt up this is two atomic loads.
            let vk = kb.vkCode as usize;
            if down
                && vk < 256
                && (held || BIND_LIVE.load(Ordering::Acquire))
                && !is_modifier_vk(kb.vkCode)
            {
                let m = live_mods(main_vk, held);
                let e = if m == 0 {
                    0
                } else {
                    BINDS[(m as usize) << 8 | vk].load(Ordering::Acquire)
                };
                if e != 0 {
                    reveal.0 = false;
                    // swap(true): run only on the first down (debounce
                    // auto-repeat), re-armed by the key-up store above.
                    if !PRESSED[vk].swap(true, Ordering::Relaxed) {
                        if needs_mask(alt_reserved, m) {
                            inject_mask();
                        }
                        run_bind(e);
                    }
                    return LRESULT(1);
                }
            }

            // Reserved main key + a key no hotkey claimed: the app would get it
            // bare (Alt+D typed 'd', Alt+Delete deleted), so typing, editing and
            // navigation keys are swallowed (swallow_unbound). Not while the
            // system Alt+Tab switcher holds the synthetic Alt (FAKE_ALT): keys
            // pressed there are its own. See UNBOUND_KEY for the matching ups.
            // A passed-through main key never swallows an unbound key (held
            // is never set then).
            if vk < 256 {
                if down {
                    let eat = UNBOUND_KEY[vk].load(Ordering::Relaxed) != 1
                        && held
                        && !FAKE_ALT.load(Ordering::Relaxed)
                        && swallow_unbound(kb.vkCode);
                    UNBOUND_KEY[vk].store(if eat { 2 } else { 1 }, Ordering::Relaxed);
                    if eat {
                        // Like a hotkey: nothing reaches a window, so a running
                        // motion has no reason to be cut.
                        reveal.0 = false;
                        // A Win, or an Alt apps see, held as well would see a
                        // lone press and release once this key is gone: Start
                        // (or the app's menu bar) opens. Masked as a hotkey
                        // is; the reads run on this eat path only, never
                        // while typing.
                        if vk_down(VK_LWIN)
                            || vk_down(VK_RWIN)
                            || (!alt_reserved && vk_down(VK_MENU))
                        {
                            inject_mask();
                        }
                        return LRESULT(1);
                    }
                } else if up
                    && UNBOUND_KEY[vk].swap(0, Ordering::Relaxed) == 2
                    && !vk_down(VIRTUAL_KEY(kb.vkCode as u16))
                {
                    // vk_down: the OS holds the key (a down it took while the
                    // hook was blind), so its up must pass or the key sticks.
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Shape the marker window into an L-bracket hugging the given corner.
unsafe fn set_marker_shape(left: bool, top: bool) {
    let raw = MARKER_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let s = dpi_px(MARK_LEN, drag_dpi());
    let t = dpi_px(MARK_THICK, drag_dpi()).max(1);
    // Horizontal arm hugs the top or bottom edge; vertical arm the left/right.
    let (hy0, hy1) = if top { (0, t) } else { (s - t, s) };
    let (vx0, vx1) = if left { (0, t) } else { (s - t, s) };
    let horiz = CreateRectRgn(0, hy0, s, hy1);
    let vert = CreateRectRgn(vx0, 0, vx1, s);
    let region = CreateRectRgn(0, 0, 0, 0);
    CombineRgn(region, horiz, vert, RGN_OR);
    let _ = DeleteObject(HGDIOBJ(horiz.0));
    let _ = DeleteObject(HGDIOBJ(vert.0));
    // The window takes ownership of `region`; the system frees it later.
    SetWindowRgn(hwnd_from(raw), region, BOOL(1));
}

/// Position the L-bracket so its corner sits exactly on the dragged corner.
/// Hook thread; Astur's own window (created on this thread), never a foreign
/// one. `first` = the drag's first placement: only that one raises it topmost
/// and shows it. Every later move is a plain move: the size depends only on
/// DRAG_DPI, sampled once per drag, and re-asserting TOPMOST + SHOWWINDOW on
/// every mouse move re-ran the z-order and show work for nothing.
unsafe fn show_marker(corner_x: i32, corner_y: i32, left: bool, top: bool, first: bool) {
    let raw = MARKER_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let len = dpi_px(MARK_LEN, drag_dpi());
    let x = if left { corner_x } else { corner_x - len };
    let y = if top {
        corner_y - dpi_px(MARK_TOP_LIFT, drag_dpi())
    } else {
        corner_y - len
    };
    let (after, flags) = if first {
        (HWND_TOPMOST, SWP_NOACTIVATE | SWP_SHOWWINDOW)
    } else {
        (HWND::default(), SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE)
    };
    let _ = SetWindowPos(hwnd_from(raw), after, x, y, len, len, flags);
}

unsafe fn hide_marker() {
    let raw = MARKER_HWND.load(Ordering::Relaxed);
    if raw != 0 {
        let _ = ShowWindow(hwnd_from(raw), SW_HIDE);
    }
}

#[inline]
fn hwnd_from(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// Resolve the top-level window under a screen point, ignoring desktop/shell.
unsafe fn root_window_at(pt: POINT) -> Option<HWND> {
    let h = WindowFromPoint(pt);
    if h.0.is_null() {
        return None;
    }
    let root = GetAncestor(h, GA_ROOT);
    if root.0.is_null() || root == GetDesktopWindow() || root == GetShellWindow() {
        return None;
    }
    Some(root)
}

/// root_window_at for an Alt-drag: a tab bar stands for its column's shown
/// tab (GWLP_USERDATA, written by tab_bars_sync on this same thread), so
/// Alt-dragging a tabbed column by its bar drags the column, and the bar
/// itself is never dragged off its column. A slide or motion overlay still
/// up (one longer than CLICK_THROUGH_MAX_MS takes clicks) is never dragged:
/// None, the click only reveals it. Neither is a shell surface (Start, Quick
/// Settings, the notification centre, the taskbar), which used to move and
/// resize like an app: None, so the Alt+click reaches it as a plain click.
/// Hook-legal: user32 reads into a stack buffer, no lock, no allocation; and
/// only on an Alt+click.
unsafe fn drag_root_at(pt: POINT) -> Option<HWND> {
    let h = root_window_at(pt)?;
    let mut buf = [0u16; 64];
    let n = (GetClassNameW(h, &mut buf).max(0) as usize).min(buf.len());
    let class = &buf[..n];
    if class.iter().copied().eq("astur_tabs".encode_utf16()) {
        let shown = GetWindowLongPtrW(h, GWLP_USERDATA);
        return (shown != 0).then(|| hwnd_from(shown));
    }
    let style = GetWindowLongW(h, GWL_STYLE) as u32;
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    (!never_dragged(style, ex, class)).then_some(h)
}

/// Is this window off limits to Alt-drag? The same windows tiling refuses
/// by style or class (show_rejected_by_style, BLOCK_CLASSES): shell flyouts,
/// tooltips, the taskbar, and Astur's own surfaces (the slide overlay among
/// them). Allocation-free, for the mouse hook.
fn never_dragged(style: u32, ex: u32, class: &[u16]) -> bool {
    // A captioned tool window is an app's own palette (an OBS dock, a
    // Paint.NET tool window): it still drags, or the refused Alt+press would
    // land on the app as a real click-drag. Flyouts, tooltips and OSDs have
    // no caption.
    let captioned = style & WS_CAPTION.0 == WS_CAPTION.0;
    (show_rejected_by_style(style, ex) && !captioned)
        || BLOCK_CLASSES
            .iter()
            .any(|c| class.iter().copied().eq(c.encode_utf16()))
}

/// Work area (excludes taskbar) of the monitor under a screen point.
unsafe fn work_area_at(pt: POINT) -> RECT {
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: core::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(mon, &mut mi).as_bool() {
        return mi.rcWork;
    }
    // Fallback: the real primary work area. A hardcoded 1920x1080 was tolerable
    // while the process was DPI-unaware and every desktop looked like a 96-DPI
    // one; now that rects are physical it would be actively wrong on a 4K or
    // scaled screen.
    let mut wa = RECT::default();
    if SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        Some(&mut wa as *mut RECT as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .is_ok()
        && wa.right > wa.left
        && wa.bottom > wa.top
    {
        return wa;
    }
    RECT {
        left: 0,
        top: 0,
        right: GetSystemMetrics(SM_CXSCREEN).max(640),
        bottom: GetSystemMetrics(SM_CYSCREEN).max(480),
    }
}

/// Does a wheel event at `pt` scroll a strip (Alt+wheel over a scrolling
/// monitor)? The gates in cost order, all lock-free: one atomic load (no
/// scrolling monitor = done), no Alt-drag in progress, the Alt state, the
/// published rects. Hook-legal.
#[inline]
unsafe fn alt_wheel_scrolls(pt: POINT) -> bool {
    SCROLLMON_N.load(Ordering::Relaxed) != 0 && !drag_active() && main_held() && scrollmon_at(pt)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Proof of life for the watchdog. One relaxed store; hook-legal.
    hook_alive_stamp();
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    if log_on(LOG_DEBUG) {
        hook_delay_note(info.time);
    }
    let pt = info.pt;
    let msg = wparam.0 as u32;
    let suppress = LRESULT(1);
    // A click (any button) or the wheel (either axis) reveals a running motion
    // now, except an Alt+wheel that scrolls a strip: the command it queues
    // re-aims the motion.
    if GLIDE_BUSY.load(Ordering::Acquire)
        && (matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        ) || (matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) && !alt_wheel_scrolls(pt)))
    {
        cancel_glide();
    }

    // Popup mouse routing (launcher + system menu). Closed = one atomic load, the
    // common case. Open: a click OUTSIDE dismisses (eaten, so it doesn't also act
    // on whatever is underneath); the WHEEL inside scrolls the list (eaten, so the
    // app under the popup doesn't scroll — wheel routing to unfocused windows is a
    // user setting, the hook is deterministic). Clicks INSIDE fall through: the
    // popups are NOACTIVATE but still receive mouse messages directly, and their
    // wndprocs handle hover-select and click-activate.
    if LAUNCHER_OPEN.load(Ordering::Relaxed) {
        let inside = pt.x >= LAUNCHER_RECT_L.load(Ordering::Relaxed)
            && pt.x < LAUNCHER_RECT_R.load(Ordering::Relaxed)
            && pt.y >= LAUNCHER_RECT_T.load(Ordering::Relaxed)
            && pt.y < LAUNCHER_RECT_B.load(Ordering::Relaxed);
        let hl = LAUNCHER_HWND.load(Ordering::Relaxed);
        if hl != 0 {
            if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && !inside {
                let _ = PostMessageW(hwnd_from(hl), WM_LAUNCHER, WPARAM(LA_CLOSE), LPARAM(0));
                return suppress; // eat the dismissing click so it doesn't also act
            }
            if msg == WM_MOUSEWHEEL && inside {
                // Wheel delta rides the high word of mouseData (signed, ±120/notch).
                let delta = ((info.mouseData >> 16) as u16 as i16) as isize;
                let step: isize = if delta > 0 { 1 } else { -1 };
                let _ = PostMessageW(hwnd_from(hl), WM_LAUNCHER, WPARAM(LA_SCROLL), LPARAM(step));
                mask_wheel();
                return suppress;
            }
        }
    }
    if SYSMENU_OPEN.load(Ordering::Relaxed) {
        let inside = pt.x >= SYSMENU_RECT_L.load(Ordering::Relaxed)
            && pt.x < SYSMENU_RECT_R.load(Ordering::Relaxed)
            && pt.y >= SYSMENU_RECT_T.load(Ordering::Relaxed)
            && pt.y < SYSMENU_RECT_B.load(Ordering::Relaxed);
        let hs = SYSMENU_HWND.load(Ordering::Relaxed);
        if hs != 0 {
            if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && !inside {
                let _ = PostMessageW(hwnd_from(hs), WM_SYSMENU, WPARAM(SM_CLOSE), LPARAM(0));
                return suppress;
            }
            if msg == WM_MOUSEWHEEL && inside {
                let delta = ((info.mouseData >> 16) as u16 as i16) as isize;
                let act = if delta > 0 { SM_UP } else { SM_DOWN };
                let _ = PostMessageW(hwnd_from(hs), WM_SYSMENU, WPARAM(act), LPARAM(0));
                mask_wheel();
                return suppress;
            }
        }
    }
    // Wheel over a status bar: route to that bar (volume widget / workspace
    // cycle). The bar is NOACTIVATE so the wheel would otherwise go to the
    // focused app. Idle cost: one atomic load; per-slot checks are plain loads
    // (the hook may not lock). Eaten so the app underneath doesn't also scroll.
    if msg == WM_MOUSEWHEEL && BARS_HOT.load(Ordering::Relaxed) {
        for i in 0..MAX_BARS {
            let hb = BARHIT_HWND[i].load(Ordering::Relaxed);
            if hb == 0 {
                continue;
            }
            if pt.x >= BARHIT_L[i].load(Ordering::Relaxed)
                && pt.x < BARHIT_R[i].load(Ordering::Relaxed)
                && pt.y >= BARHIT_T[i].load(Ordering::Relaxed)
                && pt.y < BARHIT_B[i].load(Ordering::Relaxed)
            {
                // The signed delta itself, not just its sign: the bar turns
                // partial notches into whole steps. Still one post, no lock.
                let delta = ((info.mouseData >> 16) as u16 as i16) as isize;
                let _ = PostMessageW(
                    hwnd_from(hb),
                    WM_BAR_WHEEL,
                    WPARAM(delta as usize),
                    LPARAM(pt.x as isize),
                );
                mask_wheel();
                return suppress;
            }
        }
    }
    // Alt+wheel / Alt+horizontal wheel over a scrolling monitor: scroll the
    // strip under the cursor one column per whole notch, or per 120 of a
    // swipe's partial deltas, rate-limited (see scroll_wheel_steps).
    // Gates in cost order, all lock-free: the message, then
    // alt_wheel_scrolls. Only then the push, like a hotkey (and, like one, it
    // re-aims a running motion instead of cancelling it, see the top of this
    // hook). Eaten so the app underneath doesn't also
    // scroll. Not mid Alt-drag: retiles wait for the drop then, so the view
    // would not move and the drop zones would be judged on the old one.
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) && alt_wheel_scrolls(pt) {
        let raw = ((info.mouseData >> 16) as u16 as i16) as i32;
        // Wheel down is negative and means right; a tilt or swipe right is
        // positive.
        let delta = if msg == WM_MOUSEHWHEEL { raw } else { -raw };
        let mut acc = SCROLL_WHEEL_ACC.load(Ordering::Relaxed);
        let mut latch = SCROLL_WHEEL_LATCH.load(Ordering::Relaxed);
        let mut stepped = SCROLL_WHEEL_STEP_T.load(Ordering::Relaxed);
        let steps = scroll_wheel_steps(
            &mut acc,
            &mut latch,
            &mut stepped,
            SCROLL_WHEEL_T.load(Ordering::Relaxed),
            info.time,
            delta,
        );
        SCROLL_WHEEL_ACC.store(acc, Ordering::Relaxed);
        SCROLL_WHEEL_LATCH.store(latch, Ordering::Relaxed);
        SCROLL_WHEEL_STEP_T.store(stepped, Ordering::Relaxed);
        SCROLL_WHEEL_T.store(info.time, Ordering::Relaxed);
        mask_main();
        if steps != 0 {
            push_cmd(Cmd::ScrollWheel {
                steps,
                carry: vk_down(VK_SHIFT),
                x: pt.x,
                y: pt.y,
            });
        }
        return suppress;
    }

    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        mask_wheel();
    }
    // A plain click on a peek sliver reveals its column and never reaches the
    // app (see PEEK_N). Gates in cost order: message, the idle count, the
    // published slivers, no main key (Alt-drag below keeps it), and the
    // window really under the cursor (not a menu, toast or floating window
    // over the sliver).
    if msg == WM_LBUTTONDOWN && PEEK_N.load(Ordering::Relaxed) != 0 {
        let h = peek_at(pt);
        if h != 0 && !main_held() && root_window_at(pt).is_some_and(|r| r.0 as isize == h) {
            PEEK_UP.store(true, Ordering::Relaxed);
            push_cmd(Cmd::PeekClick(h));
            return suppress;
        }
    }
    if msg == WM_LBUTTONUP && PEEK_UP.swap(false, Ordering::Relaxed) {
        return suppress;
    }
    match msg {
        WM_LBUTTONDOWN if main_held() && !drag_active() => {
            // Sample the scale once per drag; the overlay sizes below read it.
            DRAG_DPI.store(dpi_at(pt), Ordering::Relaxed);
            if let Some(hwnd) = drag_root_at(pt) {
                let mut rect = RECT::default();
                if IsZoomed(hwnd).as_bool() {
                    // Un-maximize + place is the MANAGER's job. ShowWindow on a
                    // foreign window drives that process's message loop, and a
                    // busy app would blow the LowLevelHooksTimeout — at which
                    // point Windows silently unhooks Astur and every hotkey,
                    // the launcher and Alt-drag die with no error (review B-02;
                    // this had regressed after the 2026-07-10 clean-up).
                    // The hook only predicts the rect (pure arithmetic) and
                    // seeds the drag from it, so the real window follows the cursor
                    // from the first WM_MOUSEMOVE.
                    let work = work_area_at(pt);
                    let w = ((work.right - work.left) * RESTORE_NUM / RESTORE_DEN).max(MIN_W);
                    let h = ((work.bottom - work.top) * RESTORE_NUM / RESTORE_DEN).max(MIN_H);
                    let mut x = pt.x - w / 2;
                    let mut y = pt.y - h / 2;
                    x = x.clamp(work.left, (work.right - w).max(work.left));
                    y = y.clamp(work.top, (work.bottom - h).max(work.top));
                    push_cmd(Cmd::DragUnmaximize(
                        hwnd.0 as isize,
                        RECT {
                            left: x,
                            top: y,
                            right: x + w,
                            bottom: y + h,
                        },
                    ));
                    let mut s = STATE.lock().unwrap();
                    s.mode = Mode::Move;
                    s.generation = s.generation.wrapping_add(1);
                    s.hwnd = hwnd.0 as isize;
                    s.origin_x = pt.x;
                    s.origin_y = pt.y;
                    s.win_x = x;
                    s.win_y = y;
                    s.win_w = w;
                    s.win_h = h;
                    s.cur_x = x;
                    s.cur_y = y;
                    s.cur_w = w;
                    s.cur_h = h;
                    let (src, generation) = (s.hwnd, s.generation);
                    ANY_DRAG.store(true, Ordering::Relaxed);
                    drop(s);
                    begin_drag(src, generation);
                    return suppress;
                } else if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let mut s = STATE.lock().unwrap();
                    s.mode = Mode::Move;
                    s.generation = s.generation.wrapping_add(1);
                    s.hwnd = hwnd.0 as isize;
                    s.origin_x = pt.x;
                    s.origin_y = pt.y;
                    s.win_x = rect.left;
                    s.win_y = rect.top;
                    s.win_w = rect.right - rect.left;
                    s.win_h = rect.bottom - rect.top;
                    s.cur_x = rect.left;
                    s.cur_y = rect.top;
                    s.cur_w = rect.right - rect.left;
                    s.cur_h = rect.bottom - rect.top;
                    let (src, generation) = (s.hwnd, s.generation);
                    ANY_DRAG.store(true, Ordering::Relaxed);
                    drop(s);
                    begin_drag(src, generation);
                    return suppress;
                }
            }
        }
        WM_RBUTTONDOWN if main_held() && !drag_active() => {
            DRAG_DPI.store(dpi_at(pt), Ordering::Relaxed);
            if let Some(hwnd) = drag_root_at(pt) {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    let cx = (rect.left + rect.right) / 2;
                    let cy = (rect.top + rect.bottom) / 2;
                    let left = pt.x < cx;
                    let top = pt.y < cy;
                    let corner_x = if left { rect.left } else { rect.right };
                    let corner_y = if top { rect.top } else { rect.bottom };
                    set_marker_shape(left, top);
                    show_marker(corner_x, corner_y, left, top, true);
                    let mut s = STATE.lock().unwrap();
                    s.mode = Mode::Resize;
                    s.generation = s.generation.wrapping_add(1);
                    s.hwnd = hwnd.0 as isize;
                    s.origin_x = pt.x;
                    s.origin_y = pt.y;
                    s.win_x = rect.left;
                    s.win_y = rect.top;
                    s.win_w = rect.right - rect.left;
                    s.win_h = rect.bottom - rect.top;
                    s.left = left;
                    s.top = top;
                    s.cur_x = rect.left;
                    s.cur_y = rect.top;
                    s.cur_w = rect.right - rect.left;
                    s.cur_h = rect.bottom - rect.top;
                    let (src, generation) = (s.hwnd, s.generation);
                    ANY_DRAG.store(true, Ordering::Relaxed);
                    drop(s);
                    begin_drag(src, generation);
                    return suppress;
                }
            }
        }
        WM_MOUSEMOVE if ANY_DRAG.load(Ordering::Relaxed) => {
            // NOTE: do NOT suppress mouse-move events. Returning 1 here would
            // freeze the physical cursor, so `pt` never advances and the window
            // can't follow. We reposition the window and let the move pass through.
            //
            // We also can't trust GetAsyncKeyState for the drag button here: the
            // button-down was suppressed, so the OS thinks it's up. The drag is
            // ended only by the matching button-up event below.
            //
            // The ANY_DRAG guard keeps every other process's mouse-move off the
            // STATE mutex entirely — only an active drag reaches this lock.
            let mut s = STATE.lock().unwrap();
            match s.mode {
                Mode::Move => {
                    let nx = s.win_x + (pt.x - s.origin_x);
                    let ny = s.win_y + (pt.y - s.origin_y);
                    s.cur_x = nx;
                    s.cur_y = ny;
                    s.cur_w = s.win_w;
                    s.cur_h = s.win_h;
                }
                Mode::Resize => {
                    // Drag the nearest corner; the opposite corner stays fixed.
                    let dx = pt.x - s.origin_x;
                    let dy = pt.y - s.origin_y;
                    let mut x = s.win_x;
                    let mut y = s.win_y;
                    let mut w;
                    let mut h;
                    if s.left {
                        x = s.win_x + dx;
                        w = s.win_w - dx;
                    } else {
                        w = s.win_w + dx;
                    }
                    if s.top {
                        y = s.win_y + dy;
                        h = s.win_h - dy;
                    } else {
                        h = s.win_h + dy;
                    }
                    if w < MIN_W {
                        if s.left {
                            x = s.win_x + (s.win_w - MIN_W);
                        }
                        w = MIN_W;
                    }
                    if h < MIN_H {
                        if s.top {
                            y = s.win_y + (s.win_h - MIN_H);
                        }
                        h = MIN_H;
                    }
                    s.cur_x = x;
                    s.cur_y = y;
                    s.cur_w = w;
                    s.cur_h = h;
                    let corner_x = if s.left { x } else { x + w };
                    let corner_y = if s.top { y } else { y + h };
                    show_marker(corner_x, corner_y, s.left, s.top, false);
                }
                Mode::None => {}
            }
        }
        // ANY_DRAG guard: every button-up system-wide lands here, and the hook
        // may not take STATE without an atomic saying there is a drag to end
        // (bar-to-hold #2). It is stored on this thread right after every mode
        // change, so it equals `mode != None` wherever the hook reads it.
        WM_LBUTTONUP if ANY_DRAG.load(Ordering::Relaxed) => {
            let mut s = STATE.lock().unwrap();
            if s.mode == Mode::Move {
                let h = s.hwnd;
                let (cx, cy, cw, ch) = (s.cur_x, s.cur_y, s.cur_w, s.cur_h);
                s.mode = Mode::None;
                ANY_DRAG.store(false, Ordering::Relaxed);
                drop(s);
                // The same manager orders this after every live sample.
                push_cmd(Cmd::DragMoved(
                    h,
                    pt.x,
                    pt.y,
                    RECT {
                        left: cx,
                        top: cy,
                        right: cx + cw,
                        bottom: cy + ch,
                    },
                ));
                return suppress;
            }
        }
        WM_RBUTTONUP if ANY_DRAG.load(Ordering::Relaxed) => {
            let mut s = STATE.lock().unwrap();
            if s.mode == Mode::Resize {
                let h = s.hwnd;
                let (cx, cy, cw, ch) = (s.cur_x, s.cur_y, s.cur_w, s.cur_h);
                s.mode = Mode::None;
                ANY_DRAG.store(false, Ordering::Relaxed);
                drop(s);
                // Apply the final ratio/rect after every live sample.
                push_cmd(Cmd::DragResized(
                    h,
                    Some(RECT {
                        left: cx,
                        top: cy,
                        right: cx + cw,
                        bottom: cy + ch,
                    }),
                ));
                hide_marker();
                return suppress;
            }
        }
        _ => {}
    }

    CallNextHookEx(None, code, wparam, lparam)
}

// =========================================================================
// Tiling window manager
//
// A dedicated manager thread owns all monitor/workspace state; the input/event
// hooks only push lightweight commands onto a queue and return immediately, so
// the low-level hooks never block on SetWindowPos/EnumWindows.
//
// Each monitor owns its own set of workspaces (GlazeWM style) and is
// tiled independently on its own work area. Windows are positioned with
// individual SetWindowPos calls (restore-then-place) — a robust approach used
// by komorebi; a single DeferWindowPos batch can fail wholesale if one window
// misbehaves, leaving everything un-tiled.
// =========================================================================

/// A spatial direction for arrow-key focus/move.
#[derive(Clone, Copy)]
enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Commands sent from the hooks to the manager thread.
enum Cmd {
    /// Adopt (or follow) a window. The u32 is the WinEvent that asked, so a
    /// rejection can say what triggered it.
    Add(isize, u32),
    Remove(isize),
    /// App-driven hide: untrack unless the window is visible again by then.
    RemoveHidden(isize),
    Focused(isize),
    ActivateWindow(isize),
    /// A click on this window's peek sliver: ActivateWindow, but only while
    /// it is still on its monitor's active workspace (a click queued behind
    /// a switch away must not switch back).
    PeekClick(isize),
    FocusDir(i32),
    SwapDir(i32),
    PromoteMaster,
    ResizeMaster(f32),
    Switch(usize),
    YasbFocus(yasb::Focus),
    MoveToWs(usize),
    ToggleTiling,
    ToggleFloat,
    CloseFocused,
    /// This window was minimized or restored: re-tile its own monitor, if it
    /// is tiled there (`retile_for_target`, resolved when processed).
    RetileFor(isize),
    RefreshMonitors,
    /// A work area may have moved with no display change (SPI_SETWORKAREA).
    RefreshWorkAreas,
    // The hook stores geometry; the manager places live samples and final drops.
    DragStarted(isize, u64),
    /// Alt+left-drag started on a MAXIMIZED window: un-maximize it and put it
    /// at the predicted restored rect. `ShowWindow(SW_RESTORE)` drives the
    /// target's own message loop, so it must never run on the hook.
    DragUnmaximize(isize, RECT),
    DragMoved(isize, i32, i32, RECT), // dropped after Alt+left-drag: (hwnd, x, y, final rect)
    DragResized(isize, Option<RECT>), // released after resize; None = read the live rect
    LaunchTerminal,                   // Alt+Enter
    LaunchBrowser,                    // Alt+Shift+Enter
    FocusGeo(Dir),                    // Alt+arrow: focus the window in a direction
    MoveGeo(Dir),                     // Alt+Shift+arrow: move the window in a direction
    FocusMouse(isize),                // focus-follows-mouse: cursor hovered this window
    BarClick(isize, usize),           // bar pill clicked: (monitor hmon, local workspace)
    BarFocus(isize),                  // bar app-button clicked: focus this window
    BarCycle(isize, i32),             // bar wheel: (monitor hmon, +1 next / -1 prev workspace)
    /// A bar widget clicked with a click action: which bar, widget
    /// (BarWidget as u8), button (0 left, 1 right, 2 middle) and music
    /// button (`sub`). The manager reads the action from its config, so the
    /// bar never carries a string.
    BarAction {
        hmon: isize,
        wgt: u8,
        button: u8,
        sub: u8,
    },
    Extra(usize), // compiled extra-hotkey index; strings stay off the hook path
    SetLayout(String),
    /// Alt+Y / Alt+Shift+Y: this workspace's next (> 0) / previous layout.
    /// Not SetLayout("next"): that String would allocate on the hook path.
    CycleLayout(i8),
    ToggleScratchpad,
    /// Config changed; apply live. true = full (an explicit reload redoes
    /// everything), false = only the groups that differ from mgr.cfg.
    Reload(Box<Config>, bool),
    /// The focused window renamed itself (browser tab, editor file, download
    /// progress). Nothing to re-tile — the manager loop repaints the bar after
    /// every command, and `update_bar` only repaints monitors whose data
    /// changed. That diff saves the repaint, not the tick (update_bar's title
    /// reads plus sync_managed), so at most one is ever queued: see
    /// `bar_refresh_gate`. Why that matters is an unmeasured assumption: at
    /// normal title rates the queue never grows; it bounds kHz title spam and
    /// renames piling up behind a long command (BAR-10).
    BarRefresh,
    // Scrolling-layout keys (plan/scrolling.md "Keys"). No-ops off scrolling
    // monitors, except ResizeTile, which is Alt+Shift+H/L's old ResizeMaster
    // there. Signed counts and directions: < 0 left/up, > 0 right/down.
    ScrollFocus(i32), // focus the column n columns over (extra hotkeys)
    ScrollMove(i32),  // move the focused column n columns over (extra hotkeys)
    /// Alt+wheel at (x, y), which the hook found over a scrolling monitor:
    /// ScrollFocus(steps), or ScrollMove(steps) with `carry` (Shift), on the
    /// strip under the cursor rather than the focused monitor's.
    ScrollWheel {
        steps: i32,
        carry: bool,
        x: i32,
        y: i32,
    },
    CycleWidth,          // Alt+R
    CycleHeight,         // Alt+Shift+R
    CenterColumn,        // Alt+C
    ConsumeOrExpel(i32), // Alt+[ / Alt+]
    ToggleTabbed,        // Alt+Shift+T
    MaximizeColumn,      // full-width toggle (Alt+M is PromoteMaster, which maps here)
    /// Alt+Home / End: focus the first / last column; `carry` (Shift) moves
    /// the focused column there instead.
    ColumnEdge {
        last: bool,
        carry: bool,
    },
    ResizeTile(f32), // Alt+Shift+H / L: the focused tile's share of its column
    /// A tab-bar click: (any window of the column, tab index).
    TabClick(isize, usize),
}

impl Cmd {
    /// Variant name for the manager's per-command probe line.
    fn name(&self) -> &'static str {
        match self {
            Cmd::Add(..) => "Add",
            Cmd::Remove(_) => "Remove",
            Cmd::RemoveHidden(_) => "RemoveHidden",
            Cmd::Focused(_) => "Focused",
            Cmd::ActivateWindow(_) => "ActivateWindow",
            Cmd::PeekClick(_) => "PeekClick",
            Cmd::FocusDir(_) => "FocusDir",
            Cmd::SwapDir(_) => "SwapDir",
            Cmd::PromoteMaster => "PromoteMaster",
            Cmd::ResizeMaster(_) => "ResizeMaster",
            Cmd::Switch(_) => "Switch",
            Cmd::YasbFocus(_) => "YasbFocus",
            Cmd::MoveToWs(_) => "MoveToWs",
            Cmd::ToggleTiling => "ToggleTiling",
            Cmd::ToggleFloat => "ToggleFloat",
            Cmd::CloseFocused => "CloseFocused",
            Cmd::RetileFor(_) => "RetileFor",
            Cmd::RefreshMonitors => "RefreshMonitors",
            Cmd::RefreshWorkAreas => "RefreshWorkAreas",
            Cmd::DragStarted(..) => "DragStarted",
            Cmd::DragUnmaximize(..) => "DragUnmaximize",
            Cmd::DragMoved(..) => "DragMoved",
            Cmd::DragResized(..) => "DragResized",
            Cmd::LaunchTerminal => "LaunchTerminal",
            Cmd::LaunchBrowser => "LaunchBrowser",
            Cmd::FocusGeo(_) => "FocusGeo",
            Cmd::MoveGeo(_) => "MoveGeo",
            Cmd::FocusMouse(_) => "FocusMouse",
            Cmd::BarClick(..) => "BarClick",
            Cmd::BarFocus(_) => "BarFocus",
            Cmd::BarCycle(..) => "BarCycle",
            Cmd::BarAction { .. } => "BarAction",
            Cmd::Extra(_) => "Extra",
            Cmd::SetLayout(_) => "SetLayout",
            Cmd::CycleLayout(_) => "CycleLayout",
            Cmd::ToggleScratchpad => "ToggleScratchpad",
            Cmd::Reload(..) => "Reload",
            Cmd::BarRefresh => "BarRefresh",
            Cmd::ScrollFocus(_) => "ScrollFocus",
            Cmd::ScrollMove(_) => "ScrollMove",
            Cmd::ScrollWheel { .. } => "ScrollWheel",
            Cmd::CycleWidth => "CycleWidth",
            Cmd::CycleHeight => "CycleHeight",
            Cmd::CenterColumn => "CenterColumn",
            Cmd::ConsumeOrExpel(_) => "ConsumeOrExpel",
            Cmd::ToggleTabbed => "ToggleTabbed",
            Cmd::MaximizeColumn => "MaximizeColumn",
            Cmd::ColumnEdge { .. } => "ColumnEdge",
            Cmd::ResizeTile(_) => "ResizeTile",
            Cmd::TabClick(..) => "TabClick",
        }
    }
}

static CMDQ: Mutex<VecDeque<Cmd>> = Mutex::new(VecDeque::new());
static CMDCV: Condvar = Condvar::new();
// While true, programmatic show/hide must not be mistaken for app events.
static SUPPRESS: AtomicBool = AtomicBool::new(false);
// Windows Astur itself hid for a workspace switch. SUPPRESS alone is NOT enough
// to filter their EVENT_OBJECT_HIDE: WinEvents are out-of-context (queued to the
// main thread), so the tail of a hide batch can arrive AFTER the manager cleared
// SUPPRESS — Cmd::Remove then untracked live windows, leaving them hidden and
// orphaned ("windows on other workspaces died"). Membership here says "this hide
// was ours — ignore it". Not touched by the LL input hooks, so a lock is fine.
static HIDDEN_BY_US: Mutex<Option<std::collections::HashSet<isize>>> = Mutex::new(None);

/// Every programmatic hide marks here first, so this is also where a hidden
/// window turns cold: SW_HIDE drops its DWM surface (WARM).
fn mark_hidden_by_us(h: isize) {
    warm_forget(h);
    HIDDEN_BY_US
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(h);
}

fn unmark_hidden_by_us(h: isize) {
    if let Some(s) = HIDDEN_BY_US.lock().unwrap().as_mut() {
        s.remove(&h);
    }
}

fn was_hidden_by_us(h: isize) -> bool {
    HIDDEN_BY_US
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.contains(&h))
}
// De-duplicates auto-repeat key-downs for our hotkeys.
// Per-VK auto-repeat guard. Atomic (not a Mutex) so the keyboard hook — on the
// OS-wide input path — never takes a lock to debounce a held hotkey.
static PRESSED: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
// Every window the manager currently tracks (across all monitors/workspaces).
// Kept in sync by the manager so the shutdown handler can reveal them all.
static MANAGED: Mutex<Vec<isize>> = Mutex::new(Vec::new());
// O(1) window -> (monitor, workspace) lookup, rebuilt by sync_managed once per
// command (it already walks every window, so this is free). `locate` reads it.
static INDEX: Mutex<Option<HashMap<isize, (usize, usize)>>> = Mutex::new(None);
// Mirror of cfg.focus_follows_mouse readable by the poll thread without the cfg.
static FOLLOW_MOUSE: AtomicBool = AtomicBool::new(false);
// Last window seen as foreground, to collapse duplicate foreground events.
static LAST_FG: AtomicIsize = AtomicIsize::new(0);
// now_ms() when LAST_FG last changed: claim_empty_focus leaves a foreground
// alone that is older than its command (no Windows pick took it).
static LAST_FG_MS: AtomicU64 = AtomicU64::new(0);
// Config-driven window-class filters, populated once at startup so the hooks and
// is_manageable can read them without threading the whole Config through.
static IGNORE_CLASSES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FLOAT_CLASSES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static WINDOW_RULES: Mutex<Vec<WindowRule>> = Mutex::new(Vec::new());
static SCRATCHPAD_HWND: AtomicIsize = AtomicIsize::new(0);
static SCRATCHPAD_PENDING_AT: AtomicU64 = AtomicU64::new(0);
static SCRATCHPAD_HIDDEN: AtomicBool = AtomicBool::new(false);
static WINDOW_MRU: Mutex<VecDeque<isize>> = Mutex::new(VecDeque::new());
static WALLPAPER_REQ: Mutex<Option<String>> = Mutex::new(None);
static WALLPAPER_CV: Condvar = Condvar::new();
static WALLPAPER_LAST: Mutex<String> = Mutex::new(String::new());
static STATE_REQ: Mutex<Option<String>> = Mutex::new(None);
static STATE_CV: Condvar = Condvar::new();
static MRU_REQ: Mutex<Option<String>> = Mutex::new(None);
static MRU_CV: Condvar = Condvar::new();
static LAUNCHER_MRU: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
static MRU_TICK: AtomicU64 = AtomicU64::new(0);
fn apply_hook_config(cfg: &Config) {
    // Every startup and every reload comes through here, so this is the one
    // place the log level has to be applied.
    LOG_LEVEL.store(log_level_from_str(&cfg.log_level), Ordering::Relaxed);
    // Logged at ERROR — the default level — because a key Astur did not
    // understand is a setting the user believes is in effect and is not.
    for key in &cfg.unknown_keys {
        log_error!("config line not understood (ignored): {key}");
    }
    FOLLOW_MOUSE.store(cfg.focus_follows_mouse, Ordering::Relaxed);
    // Logged at startup and on each reload: which placement mode ran is the
    // first question for a misplaced-window report.
    ASYNC_WINDOW_POS.store(cfg.async_window_pos, Ordering::Relaxed);
    log_info!(
        "window placement: {} (async_window_pos = {})",
        if cfg.async_window_pos {
            "posted"
        } else {
            "synchronous"
        },
        cfg.async_window_pos
    );
    *IGNORE_CLASSES.lock().unwrap() = cfg.ignore_classes.clone();
    *FLOAT_CLASSES.lock().unwrap() = cfg.float_classes.clone();
    *WINDOW_RULES.lock().unwrap() = cfg.window_rules.clone();
    // Hotkeys: a shortcut that does nothing or costs something is a setting
    // the user believes is in effect, so errors and warnings log at ERROR
    // (the default level); a replaced Windows shortcut is only INFO.
    let keys = config::compile_keys(cfg);
    for i in &keys.issues {
        let what = i.action.label();
        if i.level == config::Level::Info {
            log_info!("hotkey {} ({what}): {}", i.chord, i.text);
        } else {
            log_error!("hotkey {} ({what}): {}", i.chord, i.text);
        }
    }
    if cfg.alt_tab_replacement && cfg.main_key != config::MainKey::LAlt {
        // Its Tab path needs the reserved Left Alt (keyboard_proc).
        log_error!("alt_tab_replacement works only with main_key = lalt; Windows' Alt+Tab runs");
    }
    publish_binds(cfg.main_key, &keys.binds);
}

// ---- status bar (one per monitor) ----
/// A bar window bound to one monitor.
#[derive(Clone, Copy)]
struct BarWin {
    hwnd: isize,
    hmon: isize,
}
static BARS: Mutex<Vec<BarWin>> = Mutex::new(Vec::new());
// HINSTANCE stashed so the display-change handler can create bars for new monitors.
static BAR_HINST: AtomicIsize = AtomicIsize::new(0);
// Bar geometry, set at startup so ensure_bars works without a Config in hand.
static BAR_HEIGHT: AtomicIsize = AtomicIsize::new(0); // 0 = bar disabled
static BAR_BOTTOM: AtomicBool = AtomicBool::new(false);
static BAR_FONT_SIZE: AtomicIsize = AtomicIsize::new(0); // 0 = auto from height
                                                         // Width of each workspace pill in px, and the bar text height, set from config.
static BAR_CELL: AtomicIsize = AtomicIsize::new(34);
// Font family name, read on the main thread when (re)building the font.
static BAR_FONT_NAME: Mutex<String> = Mutex::new(String::new());
// navbar `font_weight` (bar and tab-bar fonts), read when building a font.
static BAR_FONT_WEIGHT: AtomicIsize = AtomicIsize::new(600);
// Horizontal padding from each screen edge (px), read at paint time.
static BAR_PADDING: AtomicIsize = AtomicIsize::new(8);
// Live system stats (percent 0..100, or -1 = unavailable), filled by stats_worker
// and read at paint time. Gated by STATS_ON so the worker idles when no stat
// widget is enabled.
static STATS_ON: AtomicBool = AtomicBool::new(false);
static STAT_CPU: AtomicIsize = AtomicIsize::new(-1);
static STAT_MEM: AtomicIsize = AtomicIsize::new(-1);
static STAT_BAT: AtomicIsize = AtomicIsize::new(-1);
// On mains power (ACLineStatus = 1): the battery glyph shows charging and a
// low level is not an alert.
static STAT_BAT_AC: AtomicBool = AtomicBool::new(false);
// An up 802.11 interface exists: the net glyph is wifi, else ethernet.
static STAT_NET_WIFI: AtomicBool = AtomicBool::new(false);
// Network rates in bytes/s (-1 = unavailable) and speaker volume (0..100 / -1),
// polled by stats_worker; volume also updates instantly on a bar wheel/click.
static NET_ON: AtomicBool = AtomicBool::new(false);
static VOL_ON: AtomicBool = AtomicBool::new(false);
static STAT_NET_D: AtomicIsize = AtomicIsize::new(-1);
static STAT_NET_U: AtomicIsize = AtomicIsize::new(-1);
static STAT_VOL: AtomicIsize = AtomicIsize::new(-1);
static STAT_MUTE: AtomicBool = AtomicBool::new(false);
static MEDIA_TEXT: Mutex<String> = Mutex::new(String::new());
static MEDIA_ON: AtomicBool = AtomicBool::new(false);
// The disk and custom widgets' values, filled by slow_worker (its own thread:
// a dead network share can block GetDiskFreeSpaceExW and a command can run
// for seconds, neither of which may stall the stats worker's volume
// changes). u64::MAX = unknown: the disk widget hides.
static DISK_ON: AtomicBool = AtomicBool::new(false);
// The keyboard widget is listed: only then does the 1 s tick read the
// foreground thread's layout (#30: off by default, and a per-second
// GetKeyboardLayout of the foreground app is a keylogger tell to AV).
static KBD_ON: AtomicBool = AtomicBool::new(false);
static DISK_ROOT: Mutex<String> = Mutex::new(String::new());
static STAT_DISK_FREE: AtomicU64 = AtomicU64::new(u64::MAX);
static STAT_DISK_TOTAL: AtomicU64 = AtomicU64::new(u64::MAX);
static CUSTOM_ON: AtomicBool = AtomicBool::new(false);
static CUSTOM_CMD: Mutex<String> = Mutex::new(String::new());
static CUSTOM_EVERY: AtomicU32 = AtomicU32::new(10); // seconds
static CUSTOM_TEXT: Mutex<String> = Mutex::new(String::new());
/// apply_bar_statics wakes slow_worker: a changed drive or command runs now.
static SLOW_WAKE: LazyLock<(Mutex<bool>, Condvar)> =
    LazyLock::new(|| (Mutex::new(false), Condvar::new()));
/// `monitors` as config::bar_monitor_mask: which screens get a bar
/// (ensure_bars_inner; reserve_bar reads the same mask from the config).
static BAR_MON_MASK: AtomicU64 = AtomicU64::new(!config::BAR_PRIMARY_ONLY);
/// The clock format shows seconds: the clock tick lands just after each
/// second instead of every 1000 ms from whenever the bar was made.
static BAR_SECONDS: AtomicBool = AtomicBool::new(false);

// ---- bar v2 style/behaviour (ensure_bars + the mouse hook read these) ----
static BAR_FLOATING: AtomicBool = AtomicBool::new(false);
static BAR_MARGIN: AtomicIsize = AtomicIsize::new(8);
static BAR_RADIUS: AtomicIsize = AtomicIsize::new(12);
static BAR_AUTOHIDE: AtomicBool = AtomicBool::new(false);
static BAR_WHEEL_WS: AtomicBool = AtomicBool::new(true);
// Top-level app HWND -> HMONITOR for every visible maximized/fullscreen app.
// Main-thread WinEvents maintain this map. Bars only read it while rebuilding,
// never from hook or paint hot paths.
static FULLSCREEN_WINDOWS: Mutex<Option<HashMap<isize, isize>>> = Mutex::new(None);

// Hook-visible bar hit rects, lock-free (the mouse hook may not take locks).
// Slot i is bar i's on-screen rect while it accepts wheel input; hwnd 0 = empty.
// BARS_HOT short-circuits the whole check to one atomic load when idle.
const MAX_BARS: usize = 8;
static BARS_HOT: AtomicBool = AtomicBool::new(false);
/// One-shot guard so an overflowing bar array reports itself exactly once.
static BARHIT_FULL_LOGGED: AtomicBool = AtomicBool::new(false);
static BARHIT_HWND: [AtomicIsize; MAX_BARS] = [const { AtomicIsize::new(0) }; MAX_BARS];
static BARHIT_L: [AtomicI32; MAX_BARS] = [const { AtomicI32::new(0) }; MAX_BARS];
static BARHIT_T: [AtomicI32; MAX_BARS] = [const { AtomicI32::new(0) }; MAX_BARS];
static BARHIT_R: [AtomicI32; MAX_BARS] = [const { AtomicI32::new(0) }; MAX_BARS];
static BARHIT_B: [AtomicI32; MAX_BARS] = [const { AtomicI32::new(0) }; MAX_BARS];

/// Publish (or clear, with w=0 rects) a bar's wheel hit rect for the hook.
fn barhit_publish(hwnd: isize, r: Option<RECT>) {
    // Reuse the slot already holding this hwnd, else the first empty one.
    let slot = (0..MAX_BARS)
        .find(|&i| BARHIT_HWND[i].load(Ordering::Relaxed) == hwnd)
        .or_else(|| (0..MAX_BARS).find(|&i| BARHIT_HWND[i].load(Ordering::Relaxed) == 0));
    let Some(i) = slot else {
        // More than MAX_BARS monitors: this bar silently loses wheel routing.
        // Rare, but it used to be invisible. Log it once — the fixed array has
        // to stay (the hook reads it lock-free).
        if !BARHIT_FULL_LOGGED.swap(true, Ordering::Relaxed) {
            log_error!("more than {MAX_BARS} bars: wheel routing dropped for bar {hwnd:#x}");
        }
        return;
    };
    match r {
        Some(r) => {
            BARHIT_L[i].store(r.left, Ordering::Relaxed);
            BARHIT_T[i].store(r.top, Ordering::Relaxed);
            BARHIT_R[i].store(r.right, Ordering::Relaxed);
            BARHIT_B[i].store(r.bottom, Ordering::Relaxed);
            BARHIT_HWND[i].store(hwnd, Ordering::Relaxed);
        }
        None => {
            BARHIT_HWND[i].store(0, Ordering::Relaxed);
        }
    }
}

/// Per-bar paint layout published for same-thread mouse hit-testing (mark /
/// app-button / widget ranges move with the configurable zones). Built by
/// `bar_hits` from the same layout paint draws.
#[derive(Default, Clone)]
struct BarLayout {
    pills: Vec<(i32, i32)>,       // each workspace mark's x-range
    apps: Vec<(i32, i32, isize)>, // (x0, x1, hwnd)
    vol: (i32, i32),              // volume widget x-range (0,0 = not shown)
    hits: Vec<BarHit>,            // widgets with a click action
    hover: bool,                  // `hover` was on for this layout
    pill_under: u32,              // the colour under the marks / app buttons,
    app_under: u32,               // which a hover highlight tints
}

/// One clickable widget (or music button) on a bar: its x-range, the range
/// its hover highlight covers, which widget (BarWidget as u8) and button
/// (`sub`, the music buttons 0..3), its [left, right, middle] actions
/// (BAR_ACTIONS indices) and the colour under it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct BarHit {
    x0: i32,
    x1: i32,
    vis: (i32, i32),
    wgt: u8,
    sub: u8,
    acts: [u8; 3],
    under: u32,
}
/// BAR_HOVER_ID with nothing under the pointer.
const NO_HOVER: i64 = i64::MIN;
/// The hover target's key (`hover_target`) on the bar in BAR_HOVER_HWND.
/// Main thread only (bar_wndproc): a move repaints only when it changes.
static BAR_HOVER_ID: AtomicI64 = AtomicI64::new(NO_HOVER);
static BAR_LAYOUTS: Mutex<Option<HashMap<isize, BarLayout>>> = Mutex::new(None);
static BAR_HOVER_HWND: AtomicIsize = AtomicIsize::new(0);
static BAR_HOVER_APP: AtomicIsize = AtomicIsize::new(0);
/// The bar holding a TME_LEAVE request (0 = none). Main thread only (bar_wndproc).
static BAR_LEAVE_ARMED: AtomicIsize = AtomicIsize::new(0);
/// Partial wheel delta per bar (keyed by its monitor), towards the next whole
/// workspace step. Main thread only (bar_wndproc).
static BAR_WHEEL_ACC: Mutex<Option<HashMap<isize, i32>>> = Mutex::new(None);

/// Whole workspace steps in one wheel event, carrying partial notches in
/// `acc` (> 0 = up). The remainder resets when the direction flips, so a
/// half-notch the other way never counts towards this one.
fn wheel_steps(acc: &mut i32, delta: i32) -> i32 {
    const WHEEL_DELTA: i32 = 120;
    if *acc != 0 && (*acc > 0) != (delta > 0) {
        *acc = 0;
    }
    *acc += delta;
    let steps = *acc / WHEEL_DELTA;
    *acc -= steps * WHEEL_DELTA;
    steps
}

// Hook-visible full rects (rcMonitor) of the scrolling monitors: Alt+wheel
// scrolls a strip only over one, and the mouse hook may not lock to ask the
// manager (the BARHIT pattern). The manager republishes after every command
// and writes only on a change (scrollmon_publish). SCROLLMON_N = 0 is the
// idle short-circuit: one atomic load per wheel event.
const MAX_SCROLLMONS: usize = 8;
static SCROLLMON_N: AtomicU32 = AtomicU32::new(0);
static SCROLLMON_L: [AtomicI32; MAX_SCROLLMONS] = [const { AtomicI32::new(0) }; MAX_SCROLLMONS];
static SCROLLMON_T: [AtomicI32; MAX_SCROLLMONS] = [const { AtomicI32::new(0) }; MAX_SCROLLMONS];
static SCROLLMON_R: [AtomicI32; MAX_SCROLLMONS] = [const { AtomicI32::new(0) }; MAX_SCROLLMONS];
static SCROLLMON_B: [AtomicI32; MAX_SCROLLMONS] = [const { AtomicI32::new(0) }; MAX_SCROLLMONS];
// Alt+wheel partial delta towards the next whole column (> 0 = right) and the
// hook timestamp of the last Alt+wheel event. Mouse-hook thread only.
static SCROLL_WHEEL_ACC: AtomicI32 = AtomicI32::new(0);
static SCROLL_WHEEL_T: AtomicU32 = AtomicU32::new(0);
// Direction of the swipe that already stepped (scroll_wheel_steps), 0 = none,
// and the hook timestamp of that step.
static SCROLL_WHEEL_LATCH: AtomicI32 = AtomicI32::new(0);
static SCROLL_WHEEL_STEP_T: AtomicU32 = AtomicU32::new(0);
/// A pause this long between Alt+wheel events starts a fresh count, so the
/// leftover of one touchpad swipe never counts towards the next.
const SCROLL_WHEEL_GAP_MS: u32 = 300;
/// A swipe steps at most once per this long (D6), so a touchpad's fast
/// stream and its momentum tail do not run the strip away. The feel knob.
const SCROLL_SWIPE_STEP_MS: u32 = 150;

/// Publish the scrolling monitors' full rects for the mouse hook. A no-op
/// when they did not change, which is nearly always. While they change the
/// count reads 0, so a hook reading after that store skips the slots. Not a
/// seqlock: a hook that loaded the old count just before can still mix old
/// and new edges of one slot. That misroutes at most that one wheel event (to
/// the app, or a ScrollWheel the manager drops when no scrolling monitor is
/// under the point), only at a republish, so it is left at that.
fn scrollmon_publish(rects: &[RECT]) {
    let n = rects.len().min(MAX_SCROLLMONS);
    let same = SCROLLMON_N.load(Ordering::Relaxed) as usize == n
        && rects.iter().take(n).enumerate().all(|(i, r)| {
            SCROLLMON_L[i].load(Ordering::Relaxed) == r.left
                && SCROLLMON_T[i].load(Ordering::Relaxed) == r.top
                && SCROLLMON_R[i].load(Ordering::Relaxed) == r.right
                && SCROLLMON_B[i].load(Ordering::Relaxed) == r.bottom
        });
    if same {
        return;
    }
    SCROLLMON_N.store(0, Ordering::Release);
    for (i, r) in rects.iter().take(n).enumerate() {
        SCROLLMON_L[i].store(r.left, Ordering::Relaxed);
        SCROLLMON_T[i].store(r.top, Ordering::Relaxed);
        SCROLLMON_R[i].store(r.right, Ordering::Relaxed);
        SCROLLMON_B[i].store(r.bottom, Ordering::Relaxed);
    }
    SCROLLMON_N.store(n as u32, Ordering::Release);
}

/// Is `pt` on a published scrolling monitor? Hook-legal: atomic loads only.
#[inline]
fn scrollmon_at(pt: POINT) -> bool {
    let n = (SCROLLMON_N.load(Ordering::Acquire) as usize).min(MAX_SCROLLMONS);
    (0..n).any(|i| {
        pt.x >= SCROLLMON_L[i].load(Ordering::Relaxed)
            && pt.x < SCROLLMON_R[i].load(Ordering::Relaxed)
            && pt.y >= SCROLLMON_T[i].load(Ordering::Relaxed)
            && pt.y < SCROLLMON_B[i].load(Ordering::Relaxed)
    })
}

// Hook-visible peek slivers: each part of a Peek tile within `2 * peek +
// outer` of a strip's strip-axis edges (peek_slivers), with its window.
// A plain left click there is Astur's: the hook eats it (and its button-up)
// and pushes PeekClick, because the left
// sliver is the window's caption-button corner and a quick click would
// otherwise close the app before the reveal moves it. Written by the manager
// after every command (strip_after_command); PEEK_N = 0 is the idle
// short-circuit, and 0 while the slots are rewritten (a click in that
// instant reaches the app, the 2.4 behaviour).
const MAX_PEEKS: usize = 16;
static PEEK_N: AtomicU32 = AtomicU32::new(0);
static PEEK_L: [AtomicI32; MAX_PEEKS] = [const { AtomicI32::new(0) }; MAX_PEEKS];
static PEEK_T: [AtomicI32; MAX_PEEKS] = [const { AtomicI32::new(0) }; MAX_PEEKS];
static PEEK_R: [AtomicI32; MAX_PEEKS] = [const { AtomicI32::new(0) }; MAX_PEEKS];
static PEEK_B: [AtomicI32; MAX_PEEKS] = [const { AtomicI32::new(0) }; MAX_PEEKS];
static PEEK_HWND: [AtomicIsize; MAX_PEEKS] = [const { AtomicIsize::new(0) }; MAX_PEEKS];
// The hook ate a left button-down on a sliver: eat the matching up too.
static PEEK_UP: AtomicBool = AtomicBool::new(false);

/// The hook's click region of a Peek tile's slot `raw`: its parts inside
/// the tile `area` within `2 * peek + outer` of the strip-axis edges (left
/// and right, or top and bottom on a `vertical` strip). That holds a whole
/// end sliver (up to 2 * peek wide, layout::strip_base) but never more of a
/// half-visible column (`scroll_center = always`). `peek` is the px in
/// effect (layout::peek_px); 0 gives no region.
fn peek_slivers(
    area: RECT,
    outer: i32,
    peek: i32,
    vertical: bool,
    raw: RECT,
) -> impl Iterator<Item = RECT> {
    let band = 2 * peek + outer;
    let bands = if vertical {
        [
            RECT {
                bottom: area.top + band,
                ..area
            },
            RECT {
                top: area.bottom - band,
                ..area
            },
        ]
    } else {
        [
            RECT {
                right: area.left + band,
                ..area
            },
            RECT {
                left: area.right - band,
                ..area
            },
        ]
    };
    bands
        .into_iter()
        .filter(move |b| peek > 0 && rects_overlap(b, &raw))
        .map(move |b| RECT {
            left: b.left.max(raw.left),
            top: b.top.max(raw.top),
            right: b.right.min(raw.right),
            bottom: b.bottom.min(raw.bottom),
        })
}

/// Publish the peek slivers for the mouse hook (extra ones past MAX_PEEKS
/// are not routed: their clicks reach the app).
fn peek_publish(slivers: &[(RECT, isize)]) {
    let n = slivers.len().min(MAX_PEEKS);
    PEEK_N.store(0, Ordering::Release);
    for (i, (r, h)) in slivers.iter().take(n).enumerate() {
        PEEK_L[i].store(r.left, Ordering::Relaxed);
        PEEK_T[i].store(r.top, Ordering::Relaxed);
        PEEK_R[i].store(r.right, Ordering::Relaxed);
        PEEK_B[i].store(r.bottom, Ordering::Relaxed);
        PEEK_HWND[i].store(*h, Ordering::Relaxed);
    }
    PEEK_N.store(n as u32, Ordering::Release);
}

/// The window whose peek sliver is under `pt`, or 0. Hook-legal: atomic
/// loads only.
fn peek_at(pt: POINT) -> isize {
    let n = (PEEK_N.load(Ordering::Acquire) as usize).min(MAX_PEEKS);
    (0..n)
        .find(|&i| {
            pt.x >= PEEK_L[i].load(Ordering::Relaxed)
                && pt.x < PEEK_R[i].load(Ordering::Relaxed)
                && pt.y >= PEEK_T[i].load(Ordering::Relaxed)
                && pt.y < PEEK_B[i].load(Ordering::Relaxed)
        })
        .map_or(0, |i| PEEK_HWND[i].load(Ordering::Relaxed))
}

/// A queued sliver click still acts: its window is on its monitor's active
/// workspace. A switch away processed first drops it (no bounce back).
fn peek_click_live(mgr: &Manager, h: isize) -> bool {
    mgr.locate(h)
        .is_some_and(|(mi, wi)| wi == mgr.monitors[mi].active)
}

/// Whole columns in one Alt+wheel event (`delta` > 0 = right), carrying
/// partial deltas in `acc` like the bar's wheel_steps. `last` and `now` are
/// hook timestamps (ms, wrapping): a pause over SCROLL_WHEEL_GAP_MS drops the
/// carried remainder first. A notched wheel steps per notch (a whole 120
/// inside a running swipe waits like the rest). A swipe (partial
/// deltas: a touchpad, a smooth wheel) steps one column per 120 of delta (a
/// step's remainder carries), at most once per SCROLL_SWIPE_STEP_MS: `latch` is the direction it last
/// stepped (0 = none) at `stepped`, and while that cools down at most one
/// more step waits in `acc`. A pause or a reversal clears it. Pure, so the
/// hook's arithmetic is testable.
fn scroll_wheel_steps(
    acc: &mut i32,
    latch: &mut i32,
    stepped: &mut u32,
    last: u32,
    now: u32,
    delta: i32,
) -> i32 {
    if now.wrapping_sub(last) > SCROLL_WHEEL_GAP_MS {
        *acc = 0;
        *latch = 0;
    }
    if delta.signum() != *latch {
        *latch = 0; // a reversal; wheel_steps drops the remainder
    }
    let steps = wheel_steps(acc, delta);
    if steps == 0 || (delta % 120 == 0 && *latch == 0) {
        return steps;
    }
    if *latch != 0 && now.wrapping_sub(*stepped) < SCROLL_SWIPE_STEP_MS {
        *acc = steps.signum() * 120;
        return 0;
    }
    // One column per event: a second whole step waits like the cooldown's.
    if steps.abs() > 1 {
        *acc += steps.signum() * 120;
    }
    *latch = steps.signum();
    *stepped = now;
    steps.signum()
}

/// Fold the Alt+wheel scrolls queued right behind `c` into it: a flick
/// queues one per notch, each otherwise a full retile, re-aim and tail. Only
/// the same kind (carry), direction and strip (`mon_of` the point) fold, so
/// the sum lands where the steps one by one would (moves and focus both stop
/// at the strip end). Returns how many were folded.
fn fold_scrolls(
    c: &mut Cmd,
    q: &mut VecDeque<Cmd>,
    mon_of: impl Fn(i32, i32) -> Option<usize>,
) -> usize {
    let Cmd::ScrollWheel { steps, carry, x, y } = c else {
        return 0;
    };
    let mon = mon_of(*x, *y);
    let mut n = 0;
    while let Some(&Cmd::ScrollWheel {
        steps: s,
        carry: k,
        x: nx,
        y: ny,
    }) = q.front()
    {
        if k != *carry || s.signum() != steps.signum() || mon_of(nx, ny) != mon {
            break;
        }
        *steps += s;
        q.pop_front();
        n += 1;
    }
    n
}

/// Auto-hide runtime state per bar window (bar/main thread only). `y_cur` eases
/// toward shown/hidden each AH_TIMER tick, so the bar slides rather than pops.
/// `strip` is the reveal band on the bar's docked screen edge.
#[derive(Clone, Copy)]
struct AhBar {
    x: i32,
    w: i32,
    h: i32,
    y_shown: i32,
    y_hidden: i32,
    y_cur: f64,
    shown: bool,
    strip: RECT,
    /// Cursor grab tolerance around the bar, physical px on ITS monitor.
    tol: i32,
}
static AH_BARS: Mutex<Option<HashMap<isize, AhBar>>> = Mutex::new(None);
const AH_TIMER_ID: usize = 4;

/// Sliding workspace-pill highlight. While an entry is present for a monitor,
/// paint_bar draws the accent pill at an interpolated position between the old
/// and new pill INDEX instead of snapping (indices, not x's: with configurable
/// zones the pills' origin is only known at paint time). Keyed by HMONITOR,
/// driven by a fast WM_TIMER on the bar window.
struct PillAnim {
    from: f64, // pill units; fractional when a slide was retargeted mid-way
    to_i: i32,
    start: Instant,
}
static PILL_ANIM: Mutex<Option<HashMap<isize, PillAnim>>> = Mutex::new(None);
const PILL_ANIM_MS: f64 = 160.0;

fn pill_anim_set(hmon: isize, from_i: i32, to_i: i32) {
    let mut guard = PILL_ANIM.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    // Read the in-flight position under the same lock as the insert, so no
    // paint can see a position between the two.
    let next = pill_retarget(map.get(&hmon), from_i, to_i, Instant::now());
    map.insert(hmon, next);
}

/// A new slide to `to_i`. Mid-slide it starts from where the highlight IS:
/// seeding from `from_i` (update_bar's previous target) made a second switch
/// jump back to that target first. Easing, duration and start are unchanged.
fn pill_retarget(cur: Option<&PillAnim>, from_i: i32, to_i: i32, now: Instant) -> PillAnim {
    let from = match cur.map(|a| pill_pos(a, now)) {
        Some((pos, false)) => pos,
        _ => from_i as f64,
    };
    PillAnim {
        from,
        to_i,
        start: now,
    }
}

/// Where `a` puts the highlight at `now` (pill units), and whether it arrived.
fn pill_pos(a: &PillAnim, now: Instant) -> (f64, bool) {
    let t = (now.saturating_duration_since(a.start).as_secs_f64() * 1000.0 / PILL_ANIM_MS).min(1.0);
    (
        a.from + (a.to_i as f64 - a.from) * ease_in_out_cubic(t),
        t >= 1.0,
    )
}

fn pill_anim_clear(hmon: isize) {
    if let Some(m) = PILL_ANIM.lock().unwrap().as_mut() {
        m.remove(&hmon);
    }
}

/// Current highlight position (in pill units) for a monitor's pill animation and
/// whether it's done. None = no animation running (paint at the active pill).
fn pill_anim_pos(hmon: isize) -> Option<(f64, bool)> {
    let g = PILL_ANIM.lock().unwrap();
    let a = g.as_ref()?.get(&hmon)?;
    Some(pill_pos(a, Instant::now()))
}

/// Per-monitor paint data. One entry per drawn pill: `slots[i]` is the local
/// workspace index that pill maps to (so a click resolves straight to a
/// workspace even when empty pills are hidden), `labels[i]` is the number to
/// print, `occupied` bit i marks a pill whose workspace has windows, and
/// `active` is the pill index of the shown workspace (usize::MAX if none).
/// `apps` lists the active workspace's windows (hwnd + cached exe HICON) for
/// the app-buttons widget.
#[derive(Clone, PartialEq)]
struct BarApp {
    hwnd: isize,
    icon: isize,
    label: String,
}

#[derive(Clone, PartialEq)]
struct MonBar {
    hmon: isize,
    slots: Vec<usize>,
    labels: Vec<String>,
    active: usize,
    occupied: u64,
    title: String,
    apps: Vec<BarApp>,
    layout: String, // the layout of this monitor's shown workspace (#28)
    /// `workspace_apps`: per mark, up to 3 cached app icons (WS_ICON_PX;
    /// 0 / -1 = placeholder) of that workspace's windows. Empty when off.
    ws_icons: Vec<Vec<isize>>,
}

/// Logical size of a workspace mark's app icons (`workspace_apps`): small
/// enough for a 24 px bar, and one more size in BAR_ICON_CACHE.
const WS_ICON_PX: i32 = 16;

/// `MonBar::occupied` holds one bit per pill, and a monitor never has more
/// pills than `workspaces`: a cap past 64 needs a wider mask.
const _: () = assert!(config::MAX_WORKSPACES <= u64::BITS as usize);

/// One bar widget slot; the navbar zone lists resolve to these at update time.
/// In `config::BAR_WIDGETS` order, so `w as usize` indexes both (tested).
#[derive(Clone, Copy, PartialEq, Debug)]
enum BarWidget {
    Workspaces,
    Apps,
    Title,
    Layout,
    Cpu,
    Mem,
    Net,
    Volume,
    Battery,
    Date,
    Clock,
    Media,
    Separator,
    Spacer,
    Keyboard,
    Disk,
    Uptime,
    Custom,
    MediaControls,
    Logo,
}
const WIDGETS_N: usize = BarWidget::Logo as usize + 1;

/// Resolve one configured zone: widget names -> widgets, honouring the show_*
/// toggles (a widget must be listed AND enabled to draw). The widgets from
/// keyboard on have no toggle: listed is shown.
fn zone_widgets(names: &[String], cfg: &Config) -> Vec<BarWidget> {
    names
        .iter()
        .filter_map(|n| match n.as_str() {
            "workspaces" => Some(BarWidget::Workspaces),
            "apps" if cfg.bar_show_apps => Some(BarWidget::Apps),
            "title" if cfg.bar_show_title => Some(BarWidget::Title),
            "layout" if cfg.bar_show_layout => Some(BarWidget::Layout),
            "cpu" if cfg.bar_show_cpu => Some(BarWidget::Cpu),
            "mem" if cfg.bar_show_mem => Some(BarWidget::Mem),
            "net" if cfg.bar_show_net => Some(BarWidget::Net),
            "volume" if cfg.bar_show_volume => Some(BarWidget::Volume),
            "battery" if cfg.bar_show_battery => Some(BarWidget::Battery),
            "date" if cfg.bar_show_date => Some(BarWidget::Date),
            "clock" if cfg.bar_show_clock => Some(BarWidget::Clock),
            "media" if cfg.bar_show_media => Some(BarWidget::Media),
            "separator" => Some(BarWidget::Separator),
            "spacer" => Some(BarWidget::Spacer),
            "keyboard" => Some(BarWidget::Keyboard),
            "disk" => Some(BarWidget::Disk),
            "uptime" => Some(BarWidget::Uptime),
            "custom" => Some(BarWidget::Custom),
            "media_controls" => Some(BarWidget::MediaControls),
            "logo" => Some(BarWidget::Logo),
            _ => None,
        })
        .collect()
}

/// The four bar colours with the theme applied. Each colour is independently
/// `auto` (None — resolves to the shared dark/light preset in `astur-config`)
/// or an explicit user COLORREF that always wins. Explicit tri-state replaced
/// two failed heuristics: per-field default-matching mixed presets with custom
/// colours (black on black), and all-or-nothing froze the bar dark forever the
/// moment ANY colour had ever been touched.
fn themed_bar_colors(cfg: &Config) -> (u32, u32, u32, u32) {
    bar_colors(cfg, THEME_LIGHT.load(Ordering::Relaxed))
}

/// `themed_bar_colors` for an explicit theme.
fn bar_colors(cfg: &Config, light: bool) -> (u32, u32, u32, u32) {
    let r = bar_roles(cfg, light);
    (r.bg, r.fg, r.accent, r.muted)
}

/// The Windows accent colour (COLORREF) for `palette = system`; NO_ACCENT
/// until read or when DWM does not say. apply_theme reads it, at startup and
/// on every reload, as `theme = auto` reads the light/dark switch: neither
/// follows a later change in Windows by itself.
static SYS_ACCENT: AtomicU32 = AtomicU32::new(NO_ACCENT);
const NO_ACCENT: u32 = u32::MAX;

/// DwmGetColorizationColor as a COLORREF (it answers 0xAARRGGBB; the alpha
/// is a blend weight for the frame, not part of the colour).
fn read_sys_accent() -> u32 {
    let mut argb = 0u32;
    let mut opaque = BOOL(0);
    // SAFETY: both out-params point at live locals.
    match unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) } {
        Ok(()) => ((argb & 0xFF) << 16) | (argb & 0xFF00) | ((argb >> 16) & 0xFF),
        Err(_) => NO_ACCENT,
    }
}

/// Every bar colour for `cfg` at a theme: the palette's roles under the
/// pinned keys (astur-config), then the Windows accent for `palette = system`.
fn bar_roles(cfg: &Config, light: bool) -> config::BarRoles {
    system_roles(
        cfg,
        cfg.bar_roles(light),
        SYS_ACCENT.load(Ordering::Relaxed),
    )
}

/// `palette = system` with the Windows accent `sys` known: it replaces the
/// palette's accent unless `accent` is pinned, and the text on it is black
/// or white by its luminance unless `accent_fg` is pinned. Pure.
fn system_roles(cfg: &Config, mut r: config::BarRoles, sys: u32) -> config::BarRoles {
    if cfg.bar_palette != "system" || sys == NO_ACCENT {
        return r;
    }
    if cfg.bar_accent.is_none() {
        r.accent = sys;
    }
    if cfg.bar_accent_fg.is_none() {
        r.accent_fg = config::text_on(r.accent);
    }
    r
}

/// How the active workspace is marked (navbar `workspace_style`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum WsStyle {
    Box,
    Pill,
    Underline,
    Dot,
}

/// navbar `shape` (through `effective_bar_shape`, so `floating` still works).
#[derive(Clone, Copy, PartialEq, Debug)]
enum BarShape {
    Strip,
    Floating,
    Islands,
    Pills,
}

/// The look paint needs beyond the four classic colours, resolved once per
/// snapshot so paint parses nothing. Sizes are logical px.
#[derive(Clone, Copy, PartialEq, Debug)]
struct BarStyle {
    surface: u32,
    accent_fg: u32,
    border: u32,
    alert: u32, // low battery: the palette's red swatch
    border_w: i32,
    radius: i32,
    island_pad: i32,
    ws: WsStyle,
    shape: BarShape,
    /// Each widget's own pill colour (`widget_colors`, pills shape only),
    /// indexed by BarWidget: None = the surface.
    fills: [Option<u32>; WIDGETS_N],
    /// A pinned `accent_fg`: the text on every coloured pill. None = black
    /// or white per fill (`config::text_on`), because one auto colour per
    /// theme was unreadable on some fills (Nord light yellow: 1.4:1).
    pill_fg: Option<u32>,
    sep: SepStyle,
    /// `hover`: a soft highlight behind the clickable item under the pointer.
    hover: bool,
    title_bold: bool,
    /// Each widget's click actions [left, right, middle] as indices into
    /// config::BAR_ACTIONS (0 = none), resolved once per snapshot so the
    /// bar's mouse handling compares bytes and never parses on the main
    /// thread. The manager resolves the action's argument itself.
    clicks: [[u8; 3]; WIDGETS_N],
}

/// navbar `separator_style`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SepStyle {
    Line,
    Dot,
    Powerline,
}

/// The BAR_ACTIONS index of action `name` (0 = none for an unknown one).
fn action_index(name: &str) -> u8 {
    config::BAR_ACTIONS
        .iter()
        .position(|a| a.0 == name)
        .unwrap_or(0) as u8
}

fn bar_style(cfg: &Config, r: &config::BarRoles) -> BarStyle {
    let mut clicks = [[0u8; 3]; WIDGETS_N];
    for (i, name) in config::BAR_WIDGETS.iter().enumerate().take(WIDGETS_N) {
        for (b, slot) in clicks[i].iter_mut().enumerate() {
            *slot = action_index(cfg.bar_click(name, b).0);
        }
    }
    let mut fills = [None; WIDGETS_N];
    for (name, _) in &cfg.bar_widget_colors {
        // zone_widgets is the name -> widget map; a widget it drops is
        // switched off, never drawn, so it needs no colour.
        match zone_widgets(std::slice::from_ref(name), cfg).first() {
            Some(&w) if cfg.effective_bar_shape() == "pills" => {
                fills[w as usize] = cfg.bar_widget_fill(name, r)
            }
            _ => {}
        }
    }
    BarStyle {
        surface: r.surface,
        accent_fg: r.accent_fg,
        border: cfg.bar_border.unwrap_or(r.muted),
        alert: r.swatches[0],
        fills,
        pill_fg: cfg.bar_accent_fg,
        border_w: cfg.bar_border_width,
        radius: cfg.bar_radius,
        island_pad: cfg.bar_island_padding,
        ws: match cfg.bar_workspace_style.as_str() {
            "pill" => WsStyle::Pill,
            "underline" => WsStyle::Underline,
            "dot" => WsStyle::Dot,
            _ => WsStyle::Box,
        },
        shape: match cfg.effective_bar_shape() {
            "floating" => BarShape::Floating,
            "islands" => BarShape::Islands,
            "pills" => BarShape::Pills,
            _ => BarShape::Strip,
        },
        sep: match cfg.bar_separator_style.as_str() {
            "dot" => SepStyle::Dot,
            "powerline" => SepStyle::Powerline,
            _ => SepStyle::Line,
        },
        hover: cfg.bar_hover,
        title_bold: cfg.bar_title_bold,
        clicks,
    }
}

/// Everything the bars paint. Replaced wholesale by the manager each update.
#[derive(Clone)]
struct BarData {
    bg: u32,
    fg: u32,
    accent: u32,
    inactive: u32,
    style: BarStyle,
    clock_24h: bool,
    date_format: String,
    clock_format: String,
    icon_mode: String,
    show_app_labels: bool,
    show_tooltips: bool,
    cpu_format: String,
    mem_format: String,
    battery_format: String,
    net_format: String,
    volume_format: String,
    icon_cpu: String,
    icon_mem: String,
    icon_battery: String,
    icon_net: String,
    icon_volume: String,
    keyboard_format: String,
    disk_format: String,
    icon_disk: String,
    uptime_format: String,
    custom_format: String,
    /// Paint selects the icon font: a glyph icon mode, or the music buttons
    /// (always glyphs) are listed. Otherwise no face check, no extra font.
    icon_font: bool,
    /// Workspace marks fit their labels (`mark_widths`): `workspace_label`
    /// is not auto, or `workspace_apps` is on.
    ws_fit: bool,
    tiling: bool,
    left: Vec<BarWidget>,
    center: Vec<BarWidget>,
    right: Vec<BarWidget>,
    mons: Vec<MonBar>,
}

impl BarData {
    fn new() -> Self {
        BarData {
            bg: 0x00261B1A,
            fg: 0x00F5CAC0,
            accent: 0x00FFAA66,
            inactive: 0x00895F56,
            style: {
                let cfg = Config::defaults();
                bar_style(&cfg, &cfg.bar_roles(false))
            },
            clock_24h: true,
            date_format: String::new(),
            clock_format: "HH:mm".to_string(),
            icon_mode: "both".to_string(),
            show_app_labels: false,
            show_tooltips: true,
            cpu_format: "{value}%".to_string(),
            mem_format: "RAM {value}%".to_string(),
            battery_format: "BAT {value}%".to_string(),
            net_format: "{down} {up}".to_string(),
            volume_format: "VOL {value}%".to_string(),
            icon_cpu: String::new(),
            icon_mem: String::new(),
            icon_battery: String::new(),
            icon_net: String::new(),
            icon_volume: String::new(),
            keyboard_format: String::new(),
            disk_format: String::new(),
            icon_disk: String::new(),
            uptime_format: String::new(),
            custom_format: String::new(),
            icon_font: false,
            ws_fit: false,
            tiling: true,
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
            mons: Vec::new(),
        }
    }
}

static BAR: LazyLock<Mutex<BarData>> = LazyLock::new(|| Mutex::new(BarData::new()));
// Custom message: manager asks a bar to repaint.
const WM_BAR_REFRESH: u32 = WM_USER + 1;
// Custom message: manager seeds a pill-highlight slide (wparam=from pill index,
// lparam=to pill index — paint resolves indices to x's, zones move the origin).
const WM_PILL_ANIM: u32 = WM_USER + 3;
// Custom message from the LL mouse hook: wheel over this bar (wparam: 1=up,
// 0=down; lparam = screen x of the cursor).
const WM_BAR_WHEEL: u32 = WM_USER + 4;
// Custom message to the marker window: per-monitor fullscreen bar mode changed.
const WM_BAR_MODE_CHANGED: u32 = WM_USER + 5;
// SetTimer id for the pill-slide animation (distinct from the clock tick).
const PILL_TIMER_ID: usize = 2;
// Custom message (to the marker window): config changed, rebuild bars on the
// main thread.
const WM_RELOAD: u32 = WM_USER + 2;
// Custom message (to the marker window): the watchdog believes the low-level
// hooks are gone. Re-arming must happen on the thread that owns them.
const WM_REARM_HOOKS: u32 = WM_USER + 6;
// Custom message (to the marker window): rebuild bar geometry, once, OUTSIDE
// the message that asked for it. See `request_bar_rebuild`.
const WM_REBUILD_BARS: u32 = WM_USER + 7;
// Custom message (to the marker window): the manager published new tab bars
// (TAB_SNAPSHOT); create, move, repaint and destroy them on the main thread.
const WM_TAB_BARS: u32 = WM_USER + 8;
// SetTimer id for the bar clock tick.
const BAR_TIMER_ID: usize = 1;

// =========================================================================
// Hook watchdog
// =========================================================================
// Windows silently removes a low-level hook whose proc overruns
// HKEY_CURRENT_USER\Control Panel\Desktop\LowLevelHooksTimeout (300 ms by
// default). There is no message, no error and no callback: Astur simply
// becomes a running process that does nothing — Alt-drag, every hotkey, the
// launcher and the system menu all stop, with no way for the user to tell why.
// Before this watchdog existed the only recovery was for the user to guess and
// restart the app (review B-03).
//
// The detector is deliberately dumb: the hooks stamp an atomic (a relaxed store
// of the tick count — no lock, no allocation, hook-legal), and this thread asks
// the OS when input last happened. Input recently, no callback for a while, and
// the hooks are gone.

/// Last time either hook proc ran (GetTickCount64 ms).
static HOOK_TICK: AtomicU64 = AtomicU64::new(0);
static MOUSE_HOOK_H: AtomicIsize = AtomicIsize::new(0);
static KBD_HOOK_H: AtomicIsize = AtomicIsize::new(0);
/// The thread that installed them (the main thread), the only one
/// unhook_input removes them from. 0 until install_hooks.
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// How many times the watchdog has had to put the hooks back. Nonzero here is
/// the single most useful number in a bug report.
static HOOK_REARMS: AtomicU32 = AtomicU32::new(0);

/// Input seen this recently counts as "the user is using the machine".
const WATCHDOG_INPUT_WINDOW_MS: u32 = 1_000;
/// No hook callback for this long, while input is happening, means unhooked.
/// With the 1 s base poll a dead hook is caught 2-3 s after it dies (it was
/// 5-10 s: 5 s poll and silence). The cost: a main thread stalled past 2 s
/// now logs "not pumping" sooner.
const WATCHDOG_SILENCE_MS: u64 = 2_000;
/// Watchdog poll while healthy; doubles per failed re-arm, up to a minute.
const WATCHDOG_POLL_MS: u64 = 1_000;
/// The main thread's "re-armed" line was logged at ERROR this episode; later
/// re-arms log at debug. Cleared by the watchdog when hooks are healthy again.
static REARM_LOGGED: AtomicBool = AtomicBool::new(false);

#[inline]
fn hook_alive_stamp() {
    // Cheap enough for the input path: GetTickCount64 reads the shared user
    // data page, and the store is relaxed.
    HOOK_TICK.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
}

/// Remove both low-level hooks, at most once (the handles are swapped out),
/// and only on the thread that installed them; anywhere else a no-op. Every
/// exit restore calls it first: on that thread the MGR_BUSY wait sleeps up
/// to 500 ms and the rescue-file removal waits on a lock and the disk, and
/// neither runs hook callbacks, so every input event on the desktop would
/// wait LowLevelHooksTimeout. (Its waits on apps are cross-thread sends,
/// which do run them: SendMessage remarks.) Off that thread (Ctrl+C handler,
/// Restart Astur, a worker's panic) the hook thread still pumps, and
/// UnhookWindowsHookEx documents no cross-thread use (UnhookWinEvent
/// forbids it), so nothing here relies on one.
unsafe fn unhook_input() {
    if GetCurrentThreadId() != HOOK_THREAD.load(Ordering::Relaxed) {
        return;
    }
    for slot in [&MOUSE_HOOK_H, &KBD_HOOK_H] {
        let h = slot.swap(0, Ordering::Relaxed);
        if h != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut c_void));
        }
    }
}

/// Install both low-level hooks, replacing any existing ones. Must run on the
/// thread that pumps messages for them (the main thread).
unsafe fn install_hooks(hinst: HINSTANCE) -> bool {
    HOOK_THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
    unhook_input();
    let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);
    let kbd = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinst, 0);
    match (mouse, kbd) {
        (Ok(m), Ok(k)) => {
            MOUSE_HOOK_H.store(m.0 as isize, Ordering::Relaxed);
            KBD_HOOK_H.store(k.0 as isize, Ordering::Relaxed);
            hook_alive_stamp();
            true
        }
        (m, k) => {
            // Partial success leaves a half-working WM; drop both.
            if let Ok(m) = m {
                let _ = UnhookWindowsHookEx(m);
            }
            if let Ok(k) = k {
                let _ = UnhookWindowsHookEx(k);
            }
            false
        }
    }
}

/// Whether hook silence means the hooks are gone. Input they could never see
/// is not evidence: UIPI keeps a non-elevated process's LL hooks from input
/// to an elevated foreground window, and hooks see only their own desktop
/// (never the secure one: UAC prompt, Ctrl+Alt+Del, lock screen). With the
/// shorter thresholds, typing into an elevated window would otherwise re-arm
/// every 2 s, two ERROR lines each, and rotate the 1 MiB log in hours.
fn hooks_look_dead(
    silence_ms: u64,
    idle_ms: u32,
    fg_elevated: bool,
    self_elevated: bool,
    other_desktop: bool,
) -> bool {
    idle_ms <= WATCHDOG_INPUT_WINDOW_MS
        && silence_ms >= WATCHDOG_SILENCE_MS
        && !other_desktop
        && !(fg_elevated && !self_elevated)
}

/// Is the foreground window's process elevated? A process we cannot open or
/// whose token we cannot read counts as elevated: that is what denies us, and
/// the cost of a wrong guess is one skipped check. Watchdog thread, called
/// only when the hooks already look silent, so it is never on a hot path.
unsafe fn foreground_elevated() -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    if pid == 0 || pid == GetCurrentProcessId() {
        return false;
    }
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return true;
    };
    let elevated = token_elevated(process).unwrap_or(true);
    let _ = CloseHandle(process);
    elevated
}

/// A desktop's name (UOI_NAME, e.g. "Default"), or None if it can't be read.
unsafe fn desktop_name(desk: windows::Win32::System::StationsAndDesktops::HDESK) -> Option<String> {
    use windows::Win32::System::StationsAndDesktops::{GetUserObjectInformationW, UOI_NAME};
    let mut name = [0u16; 64];
    GetUserObjectInformationW(
        HANDLE(desk.0),
        UOI_NAME,
        Some(name.as_mut_ptr() as *mut c_void),
        (name.len() * 2) as u32,
        None,
    )
    .ok()?;
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..len]))
}

/// Is input going to a desktop other than `own`, the one the hooks were
/// installed on? They see input to that desktop only: not the secure desktop
/// (UAC prompt, Ctrl+Alt+Del, lock screen; OpenInputDesktop is denied there),
/// a screen saver's, or another program's private desktop.
unsafe fn input_desktop_foreign(own: &str) -> bool {
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS,
    };
    let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else {
        return true;
    };
    let name = desktop_name(desk);
    let _ = CloseDesktop(desk);
    name.is_some_and(|n| !n.eq_ignore_ascii_case(own))
}

/// Watchdog loop. Cheap: one GetLastInputInfo a second, no locks.
fn hook_watchdog() {
    // Re-arms are attempted with a backoff. The first version logged and posted
    // every 5 s forever, and stamped HOOK_TICK itself so it "would not re-fire
    // too soon" — which reset the very measurement it was reporting, so every
    // line after the first read exactly 5000 ms and the real, growing outage was
    // invisible. Don't do that: never let a detector write to the thing it
    // detects on.
    let mut backoff_ms = WATCHDOG_POLL_MS;
    let mut attempts = 0u32;
    // An episode runs from the first silent check to a healthy check with no
    // re-arm in flight. Not the first healthy check: install_hooks stamps
    // HOOK_TICK, so the check right after any re-arm always reads healthy,
    // and an episode ending there would log both ERROR lines every cycle.
    let mut episode = false;
    let self_elevated = unsafe { process_elevated() };
    // This thread's desktop is the process's, the one the main thread
    // installed the hooks on. The thread's own handle: never closed.
    let own_desktop = unsafe {
        windows::Win32::System::StationsAndDesktops::GetThreadDesktop(GetCurrentThreadId())
            .ok()
            .and_then(|d| desktop_name(d))
    }
    .unwrap_or_else(|| "Default".to_string());
    let mut reported_wedged = false;
    // Re-arm count at the moment we last posted, so "did the main thread act on
    // it?" stays a correct question after the first successful re-arm.
    let mut posted_at: Option<u32> = None;
    // Time slept towards the next health check. At log_level = debug the thread
    // also wakes once a second to report the hook delivery delay; otherwise it
    // sleeps straight through to the check, exactly as before.
    let mut waited_ms = 0u64;
    let mut debug_ticks = 0u32;
    let mut last_counters = String::new();
    loop {
        let due_ms = backoff_ms.min(60_000);
        let debug = log_on(LOG_DEBUG);
        let step_ms = if debug {
            1_000.min(due_ms - waited_ms)
        } else {
            due_ms - waited_ms
        };
        std::thread::sleep(std::time::Duration::from_millis(step_ms));
        waited_ms += step_ms;
        if debug {
            // GetTickCount moves in ~15.6 ms steps (timeBeginPeriod does not
            // change that; measured 15/16 ms steps with it set), so a one-step
            // reading can be a sub-millisecond delay straddling a tick. Two steps
            // or more guarantees a real delay of at least one tick.
            let late = HOOK_DELAY_MAX.swap(0, Ordering::Relaxed);
            if late > 16 {
                log_debug!("hook delay: an input event reached the LL hooks {late} ms late");
            }
            // Intake counters every 10 s, only when something moved.
            debug_ticks += 1;
            if debug_ticks.is_multiple_of(10) {
                let line = counters_line();
                if line != last_counters {
                    log_debug!("counters {line}");
                    last_counters = line;
                }
            }
        }
        if waited_ms < due_ms {
            continue;
        }
        waited_ms = 0;
        unsafe {
            let mut lii = LASTINPUTINFO {
                cbSize: core::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if !GetLastInputInfo(&mut lii).as_bool() {
                continue;
            }
            let idle_ms = GetTickCount().wrapping_sub(lii.dwTime);
            let silence_ms = GetTickCount64().saturating_sub(HOOK_TICK.load(Ordering::Relaxed));
            // The last input is focus_window's own nudge, which no hook sees:
            // nothing to judge this round (a re-arm for every idle refusal).
            let own_nudge = lii.dwTime.wrapping_sub(NUDGE_TICK.load(Ordering::Relaxed)) < 100;
            // The two syscall checks run only once the hooks already look
            // silent, so a healthy poll stays one GetLastInputInfo.
            let dead = !own_nudge
                && hooks_look_dead(silence_ms, idle_ms, false, self_elevated, false)
                && hooks_look_dead(
                    silence_ms,
                    idle_ms,
                    foreground_elevated(),
                    self_elevated,
                    input_desktop_foreign(&own_desktop),
                );
            if !dead {
                // Healthy, or silent only because the input is out of the
                // hooks' reach: forget any previous trouble.
                if posted_at.is_none() && episode {
                    episode = false;
                    REARM_LOGGED.store(false, Ordering::Relaxed);
                }
                backoff_ms = WATCHDOG_POLL_MS;
                attempts = 0;
                posted_at = None;
                reported_wedged = false;
                continue;
            }
            let marker = MARKER_HWND.load(Ordering::Relaxed);
            if marker == 0 {
                continue;
            }
            // A re-arm can only happen on the thread that owns the hooks, so if
            // that thread is not pumping messages, posting is pointless. Tell
            // the two failures apart — they have completely different causes.
            if posted_at.is_some_and(|n| HOOK_REARMS.load(Ordering::Relaxed) == n) {
                if !reported_wedged {
                    reported_wedged = true;
                    log_error!(
                        "hooks silent {silence_ms} ms and {attempts} re-arm request(s) went                          unprocessed — the main thread is not pumping messages. Astur cannot                          recover from here; this is a deadlock or a re-entrant wndproc, not a                          dropped hook."
                    );
                }
                backoff_ms = (backoff_ms * 2).min(60_000);
                continue;
            }
            attempts += 1;
            posted_at = Some(HOOK_REARMS.load(Ordering::Relaxed));
            if !episode {
                episode = true;
                log_error!(
                    "hooks silent for {silence_ms} ms with input {idle_ms} ms ago — re-arming"
                );
            } else {
                log_debug!(
                    "hooks silent for {silence_ms} ms with input {idle_ms} ms ago — re-arming"
                );
            }
            let _ = PostMessageW(hwnd_from(marker), WM_REARM_HOOKS, WPARAM(0), LPARAM(0));
            backoff_ms = (backoff_ms * 2).min(60_000);
        }
    }
}

fn push_cmd(c: Cmd) {
    CMDQ.lock().unwrap().push_back(c);
    CMDCV.notify_one();
}

/// Where a window joining a workspace lands (Manager::insert_window). Index is
/// for the other layouts; the rest are scrolling drop zones (drop_zone).
#[derive(Clone, Copy, Debug, PartialEq)]
enum DropAt {
    Index(usize),  // before this `windows` index (a drop onto a window)
    Before(isize), // a new column left of this window's column
    After(isize),  // a new column right of this window's column
    Below(isize),  // into this window's column, right under it
    First,         // a new column at the strip's start
    Last,          // a new column at the strip's end
}

struct Workspace {
    windows: Vec<isize>,  // all managed windows in this workspace (tiled order)
    floating: Vec<isize>, // subset of `windows` excluded from tiling
    focused: isize,       // last-focused window handle (0 = none)
    // Per-split size ratios for the dwindle layout (index = split level, i.e.
    // tiled-window index). Each is the fraction the window at that level takes of
    // its split; missing/extra entries default to 0.5. Edited by resizing.
    splits: Vec<f32>,
    // Scrolling-layout columns, widths and scroll position. Only the
    // scrolling layout reads it; `windows` stays the membership and order.
    strip: Strip,
    // A runtime layout switch (Cmd::SetLayout, #28); None = what the config
    // gives (Manager::layout). A reload clears it, a display change keeps it.
    layout: Option<&'static str>,
}

impl Workspace {
    fn new() -> Self {
        Workspace {
            windows: Vec::new(),
            floating: Vec::new(),
            focused: 0,
            splits: Vec::new(),
            strip: Strip::default(),
            layout: None,
        }
    }

    /// The strip's columns over `tiled`, tidied first, so a column op never
    /// acts on a column that a reorder elsewhere split in two.
    fn tidy_columns(&mut self, tiled: &[isize]) -> Vec<Vec<isize>> {
        self.strip.tidy(&self.windows, tiled);
        self.strip.columns(tiled)
    }

    /// Write a new column order back into `windows` (see write_tiled_order).
    fn set_columns(&mut self, cols: &[Vec<isize>]) {
        write_tiled_order(&mut self.windows, &cols.concat());
    }

    /// Put `h` into `windows` as a new column of its own right after the
    /// column holding `after`, or at the end when `after` is not in the strip
    /// (`tiled`, which does not hold `h` yet). It goes after that column's
    /// LAST window, so it can never split a column. No id: a column of its
    /// own at `scroll_default_width`, and a stale id from an earlier stay here
    /// cannot glue it to a neighbour.
    fn insert_column(&mut self, tiled: &[isize], after: isize, h: isize) {
        let cols = self.tidy_columns(tiled);
        self.windows.retain(|&w| w != h);
        self.strip.forget(h);
        let pos = locate_tile(&cols, after)
            .and_then(|(ci, _)| cols[ci].last())
            .and_then(|last| self.windows.iter().position(|w| w == last))
            .map_or(self.windows.len(), |p| p + 1);
        self.windows.insert(pos, h);
    }

    /// Put `h` (in no column; `tiled` does not hold it) into the strip where
    /// `at` says: a drop zone (drop_zone), or by default (None, or an index,
    /// which only other layouts read) a new column right of the focused one.
    /// A new column has no id; Below joins the target's column right under
    /// it, and that column's heights go back to equal shares, as a consume.
    fn insert_in_strip(&mut self, tiled: &[isize], h: isize, at: Option<DropAt>) {
        let cols = self.tidy_columns(tiled);
        self.windows.retain(|&w| w != h);
        self.strip.forget(h);
        let first_of = |t: isize| locate_tile(&cols, t).map(|(ci, _)| cols[ci][0]);
        let before = match at {
            Some(DropAt::Before(t)) => first_of(t),
            Some(DropAt::First) => cols.first().map(|c| c[0]),
            Some(DropAt::Last) => None,
            Some(DropAt::After(t)) => return self.insert_column(tiled, t, h),
            Some(DropAt::Below(t)) => {
                let Some((ci, _)) = locate_tile(&cols, t) else {
                    return self.insert_column(tiled, 0, h);
                };
                let id = self.strip.col_id(t);
                for w in &cols[ci] {
                    self.strip.weights.remove(w);
                }
                let pos = self
                    .windows
                    .iter()
                    .position(|&w| w == t)
                    .map_or(0, |p| p + 1);
                self.windows.insert(pos, h);
                self.strip.col_of.insert(h, id);
                return;
            }
            None | Some(DropAt::Index(_)) => {
                let after = self.focused;
                return self.insert_column(tiled, after, h);
            }
        };
        match before.and_then(|b| self.windows.iter().position(|&w| w == b)) {
            Some(p) => self.windows.insert(p, h),
            None => self.windows.push(h),
        }
    }

    /// Where focus goes when `h` leaves the strip: the next tile of its column
    /// (the previous one when it was the bottom tile), else the column to the
    /// left, else the one to the right, each at its last-focused tile.
    /// `tiled` must still hold `h`.
    fn focus_after_removal(&self, tiled: &[isize], h: isize) -> Option<isize> {
        let cols = self.strip.columns(tiled);
        let (ci, ti) = locate_tile(&cols, h)?;
        let col = &cols[ci];
        if col.len() > 1 {
            return col
                .get(ti + 1)
                .or_else(|| ti.checked_sub(1).and_then(|i| col.get(i)))
                .copied();
        }
        ci.checked_sub(1)
            .and_then(|i| cols.get(i))
            .or_else(|| cols.get(ci + 1))
            .map(|c| column_entry(&self.strip, c))
    }
}

// Column ops for the scrolling keys. Each takes `tiled` (tiled_windows) and
// the window the key acts on, edits `windows` order and column ids together,
// and returns whether anything changed; the caller then runs ensure_visible
// and a retile.
impl Workspace {
    /// Alt+[ / Alt+]: `h` alone in its column joins the neighbour column on
    /// the `dir` side (<0 left, >0 right) at the edge nearest it (bottom of
    /// the left one, top of the right one), so no window jumps over another.
    /// `h` sharing a column leaves it for a new column of its own on that
    /// side. Heights in the columns it touches go back to equal shares.
    fn consume_or_expel(&mut self, tiled: &[isize], h: isize, dir: i32) -> bool {
        let mut cols = self.tidy_columns(tiled);
        let Some((ci, _)) = locate_tile(&cols, h) else {
            return false;
        };
        if dir == 0 {
            return false;
        }
        if cols[ci].len() > 1 {
            for w in &cols[ci] {
                self.strip.weights.remove(w);
            }
            self.strip.forget(h);
            cols[ci].retain(|&w| w != h);
            cols.insert(if dir < 0 { ci } else { ci + 1 }, vec![h]);
            self.set_columns(&cols);
            return true;
        }
        let Some(ni) = step(ci, dir, cols.len()) else {
            return false;
        };
        // Move `h` right next to the target column in `windows` too, so an
        // untiled (minimised, floating) window between them cannot split the
        // stack when it comes back; then share the neighbour's id.
        self.windows.retain(|&w| w != h);
        let edge = if dir < 0 {
            *cols[ni].last().unwrap()
        } else {
            cols[ni][0]
        };
        let p = self.windows.iter().position(|&w| w == edge).unwrap_or(0);
        self.windows.insert(if dir < 0 { p + 1 } else { p }, h);
        let id = self.strip.col_id(cols[ni][0]);
        self.strip.col_of.insert(h, id);
        for w in cols[ni].iter().chain([&h]) {
            self.strip.weights.remove(w);
        }
        true
    }

    /// One "move column" step (Alt+Shift+arrow along the strip, J/K, the
    /// wheel, IPC): `h`'s column swaps with its neighbour, or with
    /// `scroll_move = stack` (`stack`) `h` alone walks, consume_or_expel: into
    /// the next column, then into its own column past it. False at the strip
    /// end with nothing to join, as move_column.
    fn move_step(&mut self, tiled: &[isize], h: isize, dir: i32, stack: bool) -> bool {
        if stack {
            self.consume_or_expel(tiled, h, dir)
        } else {
            self.move_column(tiled, h, dir)
        }
    }

    /// Swap `h`'s column with its neighbour on the `dir` side.
    fn move_column(&mut self, tiled: &[isize], h: isize, dir: i32) -> bool {
        let mut cols = self.tidy_columns(tiled);
        let Some((ci, _)) = locate_tile(&cols, h) else {
            return false;
        };
        let Some(ni) = step(ci, dir, cols.len()) else {
            return false;
        };
        cols.swap(ci, ni);
        self.set_columns(&cols);
        true
    }

    /// Move `h`'s column to the first or the last place of the strip.
    fn move_column_to_edge(&mut self, tiled: &[isize], h: isize, last: bool) -> bool {
        let mut cols = self.tidy_columns(tiled);
        let Some((ci, _)) = locate_tile(&cols, h) else {
            return false;
        };
        let to = if last { cols.len() - 1 } else { 0 };
        if ci == to {
            return false;
        }
        let col = cols.remove(ci);
        cols.insert(to, col);
        self.set_columns(&cols);
        true
    }

    /// Swap `h` with the tile above (`dir` < 0) or below it in its column;
    /// in a tabbed column that reorders the tabs. Heights stay with their
    /// windows.
    fn move_tile(&mut self, tiled: &[isize], h: isize, dir: i32) -> bool {
        let mut cols = self.tidy_columns(tiled);
        let Some((ci, ti)) = locate_tile(&cols, h) else {
            return false;
        };
        let Some(nt) = step(ti, dir, cols[ci].len()) else {
            return false;
        };
        cols[ci].swap(ti, nt);
        self.set_columns(&cols);
        true
    }
}

/// Scrolling-layout state of one workspace (plan/scrolling.md "WM contract").
/// A column is a maximal run of consecutive TILED windows (`tiled_windows`)
/// sharing a column id; a window with no id is a column of its own at
/// `scroll_default_width`. Keyed by window and column id, never by position,
/// so the other layouts and every feature that reads `windows` are untouched
/// and switching layouts loses nothing. Stale entries are harmless: the
/// column ops prune them (`tidy`), and a window leaving the workspace takes
/// its own with it (`forget`, from detach_window).
#[derive(Default)]
struct Strip {
    offset: i32, // view start in strip px (y if vertical); clamped at layout time
    col_of: HashMap<isize, u32>, // window -> column id (missing = own column)
    cols: HashMap<u32, ColMeta>, // column id -> metadata (missing = defaults)
    weights: HashMap<isize, f32>, // window -> height weight in its column (missing = 1.0)
    next_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ColMeta {
    width: f32, // fraction of the view (layout::col_px)
    tabbed: bool,
    // Last-focused tile: the tab a tabbed column shows while focus is
    // elsewhere, and where focus lands when it comes back to the column.
    active: isize,
    restore_width: Option<f32>, // width before Alt+M made it full width
}

impl Strip {
    /// The columns of `tiled`, left to right, each top to bottom.
    fn columns(&self, tiled: &[isize]) -> Vec<Vec<isize>> {
        let mut cols: Vec<Vec<isize>> = Vec::new();
        let mut prev = None;
        for &h in tiled {
            let id = self.col_of.get(&h).copied();
            match cols.last_mut() {
                Some(col) if id.is_some() && id == prev => col.push(h),
                _ => cols.push(vec![h]),
            }
            prev = id;
        }
        cols
    }

    fn col_meta(&self, col: &[isize]) -> Option<&ColMeta> {
        col.first()
            .and_then(|h| self.col_of.get(h))
            .and_then(|id| self.cols.get(id))
    }

    /// Index of the tile a tabbed column shows: the focused window when it is
    /// in the column (a focused window is never parked), else the column's
    /// last-focused tile, else the top one.
    fn active_tab(&self, col: &[isize], focused: isize) -> usize {
        col.iter()
            .position(|&w| w == focused)
            .or_else(|| {
                self.col_meta(col)
                    .and_then(|m| col.iter().position(|&w| w == m.active))
            })
            .unwrap_or(0)
    }

    /// The geometry's view of `cols` (layout::strip_layout).
    fn strip_cols(&self, cols: &[Vec<isize>], focused: isize, default: f32) -> Vec<StripCol> {
        cols.iter()
            .map(|col| {
                let meta = self.col_meta(col);
                StripCol {
                    width: meta.map_or(default, |m| m.width),
                    weights: col
                        .iter()
                        .map(|w| self.weights.get(w).copied().unwrap_or(1.0))
                        .collect(),
                    tabbed: meta.is_some_and(|m| m.tabbed),
                    active: self.active_tab(col, focused),
                }
            })
            .collect()
    }

    /// The inactive tabs of every tabbed column. They get the active tab's
    /// rect from the layout and are parked by the placement whatever that
    /// rect is (PlaceMap): stacked behind it they would show through a
    /// semi-transparent unfocused window.
    fn hidden_tabs(&self, tiled: &[isize], focused: isize) -> Vec<isize> {
        let cols = self.columns(tiled);
        let mut out = Vec::new();
        for (col, sc) in cols.iter().zip(self.strip_cols(&cols, focused, 1.0)) {
            if sc.tabbed {
                out.extend(
                    col.iter()
                        .enumerate()
                        .filter(|&(i, _)| i != sc.active)
                        .map(|(_, &w)| w),
                );
            }
        }
        out
    }

    /// Drop `h`'s column id and height: it left this workspace.
    fn forget(&mut self, h: isize) {
        self.col_of.remove(&h);
        self.weights.remove(&h);
    }

    /// Prune entries of windows no longer in `windows`, give a column id
    /// back its uniqueness, and drop columns nobody uses. A reorder outside
    /// the strip ops (SwapDir, a drag swap) can split one column into two
    /// runs sharing an id; the later run gets a fresh id with a copy of the
    /// metadata, so it stays the column it looks like.
    fn tidy(&mut self, windows: &[isize], tiled: &[isize]) {
        self.col_of.retain(|h, _| windows.contains(h));
        self.weights.retain(|h, _| windows.contains(h));
        let mut seen: Vec<u32> = Vec::new();
        for col in self.columns(tiled) {
            let Some(&id) = self.col_of.get(&col[0]) else {
                continue;
            };
            if !seen.contains(&id) {
                seen.push(id);
                continue;
            }
            let fresh = self.new_id();
            if let Some(m) = self.cols.get(&id).copied() {
                self.cols.insert(fresh, m);
            }
            for h in col {
                self.col_of.insert(h, fresh);
            }
        }
        let used: Vec<u32> = self.col_of.values().copied().collect();
        self.cols.retain(|id, _| used.contains(id));
    }

    fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// The id of `h`'s column, giving an id-less window (a column of its
    /// own) a fresh one.
    fn col_id(&mut self, h: isize) -> u32 {
        if let Some(&id) = self.col_of.get(&h) {
            return id;
        }
        let id = self.new_id();
        self.col_of.insert(h, id);
        id
    }
}

// Width, height and tab edits for the scrolling keys: metadata only, no
// reorder. The caller retiles (and runs ensure_visible after a width change).
impl Strip {
    /// `h`'s column metadata, created at `default` width if it has none.
    fn col_mut(&mut self, h: isize, default: f32) -> &mut ColMeta {
        let id = self.col_id(h);
        self.cols.entry(id).or_insert(ColMeta {
            width: default,
            tabbed: false,
            active: h,
            restore_width: None,
        })
    }

    /// Any explicit width ends a full-width toggle: Alt+M after it must not
    /// "restore" a width from before it.
    fn set_width(&mut self, h: isize, width: f32, default: f32) {
        let m = self.col_mut(h, default);
        m.width = width.clamp(0.1, 1.0);
        m.restore_width = None;
    }

    /// Alt+H / Alt+L.
    fn adjust_width(&mut self, h: isize, delta: f32, default: f32) {
        let cur = self.col_mut(h, default).width;
        self.set_width(h, cur + delta, default);
    }

    /// Alt+R: the next `scroll_width_presets` entry.
    fn cycle_width(&mut self, h: isize, presets: &[f32], default: f32) {
        let cur = self.col_mut(h, default).width;
        self.set_width(h, next_preset(presets, cur), default);
    }

    /// Alt+M: full width, and back to the width it had.
    fn toggle_maximize(&mut self, h: isize, default: f32) {
        let m = self.col_mut(h, default);
        match m.restore_width.take() {
            Some(w) => m.width = w,
            None => {
                m.restore_width = Some(m.width);
                m.width = 1.0;
            }
        }
    }

    /// Alt+Shift+T. The tile it was pressed on becomes the shown tab.
    fn toggle_tabbed(&mut self, h: isize, default: f32) {
        let m = self.col_mut(h, defau…162152 tokens truncated…grown by 32 and clamped.
        assert_eq!(
            glide_damage(&items, &[], 32, 1920, 1040),
            Some(rc(932, 0, 1920, 1040))
        );
        // No margin: the exact union.
        assert_eq!(
            glide_damage(&items, &[], 0, 1920, 1040),
            Some(rc(964, 8, 1912, 1032))
        );
        // Nothing moves beyond the jitter band: no glide at all.
        assert_eq!(glide_damage(&items[..1], &[], 32, 1920, 1040), None);
        assert_eq!(glide_damage(&[], &[], 32, 1920, 1040), None);
    }

    #[test]
    fn glide_damage_near_the_whole_area_takes_the_full_path() {
        let full = Some(rc(0, 0, 1920, 1040));
        // A layout change moving everything: the whole work area.
        let items = [
            (rc(8, 8, 956, 1032), rc(8, 8, 1280, 1032)),
            (rc(964, 8, 1912, 1032), rc(1288, 8, 1912, 1032)),
        ];
        assert_eq!(glide_damage(&items, &[], 32, 1920, 1040), full);
        // Just under the threshold stays a sub-rect, at it goes full: 90% of
        // 1000x1000 is 900000 = 900x1000.
        let near = |right: i32| [(rc(0, 0, 10, 1000), rc(0, 0, right, 1000))];
        assert_eq!(
            glide_damage(&near(899), &[], 0, 1000, 1000),
            Some(rc(0, 0, 899, 1000))
        );
        assert_eq!(
            glide_damage(&near(900), &[], 0, 1000, 1000),
            Some(rc(0, 0, 1000, 1000))
        );
        // A move entirely off the work area (another monitor) shows nothing.
        let off = [(rc(-900, 0, -500, 400), rc(-800, 0, -400, 400))];
        assert_eq!(glide_damage(&off, &[], 32, 1000, 1000), None);
    }

    #[test]
    fn glide_damage_takes_whole_every_dim_change_it_touches() {
        // 1000x1000, no margin. One tile widens from 100 to 200 px.
        let moves = [(rc(0, 0, 100, 100), rc(0, 0, 200, 100))];
        // B is touched only once A is taken; C never is.
        let a = rc(150, 0, 300, 100);
        let b = rc(250, 0, 400, 100);
        let c = rc(600, 600, 700, 700);
        assert_eq!(
            glide_damage(&moves, &[b, a, c], 0, 1000, 1000),
            Some(rc(0, 0, 400, 100))
        );
        assert_eq!(
            glide_damage(&moves, &[c], 0, 1000, 1000),
            Some(rc(0, 0, 200, 100))
        );
        // A dim change alone raises nothing.
        assert_eq!(glide_damage(&[], &[a], 0, 1000, 1000), None);
    }

    #[test]
    fn motion_area_is_the_work_area_only_on_scrolling() {
        // A work area at a screen offset (a second monitor). One tile swaps
        // with its neighbour's slot; the one beside it, which the box's
        // shadow margin cuts, stands, with or without a dim change.
        let wa = rc(1920, 0, 3840, 1040);
        let moving = item(
            rc(1928, 8, 2876, 516),
            rc(1928, 524, 2876, 1032),
            MotionKind::Move,
        );
        let still = item(
            rc(2884, 8, 3832, 1032),
            rc(2884, 8, 3832, 1032),
            MotionKind::Static,
        );
        let dimmed = MotionItem { d1: 204, ..still };
        assert_eq!(motion_area(true, &[moving, still], wa, 32, true), Some(wa));
        // Off scrolling: the moving tile's damage box, in screen coordinates.
        let boxed = Some(rc(1920, 0, 2908, 1040));
        assert_eq!(motion_area(false, &[moving, still], wa, 32, true), boxed);
        // The cut window changes its dim: taken whole (here: the full path).
        assert_eq!(
            motion_area(false, &[moving, dimmed], wa, 32, true),
            Some(wa)
        );
        // Not for a re-aim, which only has to fit the running box.
        assert_eq!(motion_area(false, &[moving, dimmed], wa, 32, false), boxed);
        // Only a dim change: nothing to cover (no overlay off scrolling).
        assert_eq!(motion_area(false, &[still, dimmed], wa, 32, true), None);
    }

    fn item(from: RECT, to: RECT, kind: MotionKind) -> MotionItem {
        MotionItem {
            hwnd: 0xA,
            from,
            to,
            kind,
            a0: 255,
            a1: 255,
            d0: 255,
            d1: 255,
            role: MotionRole::Tile,
            slot_same: false,
        }
    }

    #[test]
    fn motion_end_keeps_a_refused_size_only_where_the_slot_kept_its_size() {
        // A 900 px slot whose app insists on 1000 px.
        let frame = rc(5000, 50, 6000, 530);
        let old = rc(100, 50, 1000, 530);
        let scrolled = rc(-700, 50, 200, 530);
        // Scrolled (same slot size): ends at the new top-left, real size.
        assert_eq!(
            motion_end(scrolled, Some(old), frame),
            rc(-700, 50, 300, 530)
        );
        // Within the jitter band counts as the same size.
        assert_eq!(
            motion_end(scrolled, Some(rc(100, 50, 1002, 530)), frame),
            rc(-700, 50, 300, 530)
        );
        // A resized slot, or none known (new window, forgotten): the slot.
        let wider = rc(-700, 50, 500, 530);
        assert_eq!(motion_end(wider, Some(old), frame), wider);
        assert_eq!(motion_end(scrolled, None, frame), scrolled);
        // Where the app accepts its size, that is the slot exactly.
        assert_eq!(motion_end(scrolled, Some(old), old), scrolled);
    }

    #[test]
    fn a_static_item_is_drawn_at_its_live_size_where_it_stands() {
        // motion_step draws a Static thumbnail at rect_at_size(from, live).
        let from = rc(100, 50, 1100, 530);
        assert_eq!(rect_at_size(from, 900, 480), rc(100, 50, 1000, 530));
        assert_eq!(rect_at_size(from, 1000, 480), from);
        assert_eq!(rect_at_size(from, 1200, 600), rc(100, 50, 1300, 650));
    }

    #[test]
    fn motion_order_stacks_by_z_order_and_lifts_the_focus_over_tiles_only() {
        let at = |hwnd: isize, r: RECT, role: MotionRole| MotionItem {
            hwnd,
            role,
            ..item(r, r, MotionKind::Static)
        };
        let left = rc(0, 0, 900, 1000);
        let right = rc(1000, 0, 1900, 1000);
        let focus = at(1, left, MotionRole::Focus);
        let tile = at(2, right, MotionRole::Tile);
        let float = at(3, rc(500, 200, 1500, 800), MotionRole::Float);
        let bar = at(4, rc(1000, 0, 1900, 30), MotionRole::Bar);
        let order = |items: &[MotionItem]| items.iter().map(|it| it.hwnd).collect::<Vec<_>>();
        // Real z-order, top first: float, bar, tile, focus. Bottom-first,
        // then the focus lifted to just above the tile, under the float and
        // the bar that really are above every tile.
        let mut items = vec![tile, bar, float, focus];
        motion_order(&mut items, &[2, 1, 0, 3]);
        assert_eq!(order(&items), vec![2, 1, 4, 3]);
        // A window not found in the z-order goes to the bottom.
        let mut items = vec![tile, focus];
        motion_order(&mut items, &[usize::MAX, 0]);
        assert_eq!(order(&items), vec![2, 1]);
        // Dropped onto the tile it is under: frame 0 keeps it under.
        let under = at(1, rc(1200, 100, 1800, 700), MotionRole::Focus);
        let mut items = vec![under, tile];
        motion_order(&mut items, &[1, 0]);
        assert_eq!(order(&items), vec![1, 2]);
        // No focused tile among the items: z-order alone.
        let mut items = vec![float, tile];
        motion_order(&mut items, &[0, 1]);
        assert_eq!(order(&items), vec![2, 3]);
    }

    #[test]
    fn motion_kind_is_static_only_where_it_stands_or_its_slot_kept() {
        let a = rc(100, 50, 740, 530);
        // Already there (within the jitter band): Static.
        assert_eq!(motion_kind(a, a, false), MotionKind::Static);
        assert_eq!(
            motion_kind(a, rc(102, 48, 741, 530), false),
            MotionKind::Static
        );
        // Resized in place: a morph, unless the slot is the one it had (an
        // app refusing its slot's size raises no overlay).
        let wider = rc(100, 50, 900, 700);
        assert_eq!(motion_kind(a, wider, false), MotionKind::Move);
        assert_eq!(motion_kind(a, wider, true), MotionKind::Static);
        // Moved, at the same size or not: Move, whatever the slot says.
        assert_eq!(
            motion_kind(a, rc(900, 50, 1540, 530), false),
            MotionKind::Move
        );
        assert_eq!(
            motion_kind(a, rc(900, 50, 1700, 530), false),
            MotionKind::Move
        );
        assert_eq!(
            motion_kind(a, rc(900, 50, 1540, 530), true),
            MotionKind::Move
        );
        // Only a moving or fading item raises an overlay; a dim change alone
        // (a focus change) does not.
        assert!(!motion_changes(&item(a, a, MotionKind::Static)));
        assert!(motion_changes(&item(a, a, MotionKind::Move)));
        let fade = MotionItem {
            a1: 0,
            ..item(a, a, MotionKind::Static)
        };
        assert!(motion_changes(&fade));
        let dim = MotionItem {
            d1: 204,
            ..item(a, a, MotionKind::Static)
        };
        assert!(!motion_changes(&dim));
    }

    #[test]
    fn motion_rect_morphs_position_and_size_exactly_end_to_end() {
        let (from, to) = (rc(0, 0, 640, 480), rc(1000, 200, 1900, 680));
        let mv = item(from, to, MotionKind::Move);
        assert_eq!(motion_rect(&mv, 0.0), from);
        assert_eq!(motion_rect(&mv, 0.5), rc(500, 100, 1270, 580));
        assert_eq!(motion_rect(&mv, 1.0), to);
        // A width change keeps the edge that does not move exactly in place.
        let grow = item(
            rc(100, 0, 700, 480),
            rc(100, 0, 1000, 480),
            MotionKind::Move,
        );
        for i in 0..=10 {
            let r = motion_rect(&grow, i as f64 / 10.0);
            assert_eq!((r.left, r.top, r.bottom), (100, 0, 480));
        }
        let shrink_left = item(rc(100, 0, 700, 480), rc(400, 0, 700, 480), MotionKind::Move);
        assert_eq!(motion_rect(&shrink_left, 0.37).right, 700);
        // A pure slide keeps its size on every frame.
        let slide = item(from, rc(333, 77, 973, 557), MotionKind::Move);
        for i in 0..=10 {
            let r = motion_rect(&slide, i as f64 / 10.0);
            assert_eq!((r.right - r.left, r.bottom - r.top), (640, 480));
        }
        // Static stays where it is, 1:1 (its slot may differ: a refused size).
        let st = item(from, rc(0, 0, 900, 480), MotionKind::Static);
        assert_eq!(motion_rect(&st, 0.0), from);
        assert_eq!(motion_rect(&st, 0.7), from);
    }

    #[test]
    fn motion_alpha_and_ease_hit_their_ends_and_never_step_back() {
        for v0 in [None, Some(0.0), Some(1.2), Some(3.0)] {
            assert_eq!(motion_ease(0.0, v0), 0.0);
            assert_eq!(motion_ease(1.0, v0), 1.0);
            // Past either end it holds the end (a late frame, a clock skew).
            assert_eq!(motion_ease(-0.5, v0), 0.0);
            assert_eq!(motion_ease(1.5, v0), 1.0);
            let mut last = 0.0;
            for i in 0..=100 {
                let e = motion_ease(i as f64 / 100.0, v0);
                assert!(e >= last && e <= 1.0, "no overshoot");
                last = e;
                // The slope is the curve's derivative, 0 at the end.
                let t = i as f64 / 100.0;
                let h = 1e-6;
                let num = (motion_ease(t + h, v0) - motion_ease(t - h, v0)) / (2.0 * h);
                if (0.01..0.99).contains(&t) {
                    assert!((motion_slope(t, v0) - num).abs() < 1e-4, "{v0:?} {t}");
                }
            }
            assert_eq!(motion_slope(1.0, v0), 0.0);
        }
        // A re-aimed segment starts at the speed it was handed; at 3 it is
        // the old ease-out cubic.
        assert!((motion_slope(0.0, Some(1.2)) - 1.2).abs() < 1e-12);
        assert!((motion_ease(0.3, Some(3.0)) - (1.0 - 0.7f64.powi(3))).abs() < 1e-12);
        assert_eq!(motion_alpha(0, 255, 0.0), 0);
        assert_eq!(motion_alpha(0, 255, 1.0), 255);
        assert_eq!(motion_alpha(255, 0, 0.5), 128);
        assert_eq!(motion_alpha(255, 255, 0.3), 255);
    }

    #[test]
    fn retarget_continues_from_where_the_item_is_drawn() {
        // Halfway through a morph (moving and widening), a new layout sends
        // it elsewhere at another size.
        let first = item(rc(0, 0, 640, 480), rc(1000, 0, 1900, 480), MotionKind::Move);
        let at = motion_rect(&first, motion_ease(0.5, None));
        assert_eq!(at, rc(500, 0, 1270, 480));
        let next = item(
            rc(1000, 0, 1900, 480),
            rc(-700, 0, -60, 480),
            MotionKind::Move,
        );
        let seg = retarget_item(at, 255, 255, &next);
        // Frame 0 of the new segment draws exactly where it was, size
        // included: no jump. It ends exactly at its new slot.
        assert_eq!(motion_rect(&seg, motion_ease(0.0, Some(2.0))), at);
        assert_eq!(motion_rect(&seg, motion_ease(1.0, Some(2.0))), next.to);
        assert_eq!(seg.kind, MotionKind::Move);
        // A fade and a dim continue from where they are too.
        let fading = MotionItem {
            a1: 0,
            d1: 204,
            ..next
        };
        let seg = retarget_item(at, 140, 230, &fading);
        assert_eq!(motion_alpha(seg.a0, seg.a1, 0.0), 140);
        assert_eq!(motion_alpha(seg.a0, seg.a1, 1.0), 0);
        assert_eq!(motion_alpha(seg.d0, seg.d1, 0.0), 230);
        assert_eq!(motion_alpha(seg.d0, seg.d1, 1.0), 204);
        // Mid-morph with its slot unchanged (the re-aim reads the window
        // placed at its end: Static there): it keeps morphing to the slot.
        let slot = rc(1000, 0, 1900, 480);
        let kept = item(slot, slot, MotionKind::Static);
        let seg = retarget_item(at, 255, 255, &kept);
        assert_eq!(seg.kind, MotionKind::Move);
        assert_eq!(motion_rect(&seg, 0.0), at);
        assert_eq!(motion_rect(&seg, 1.0), slot);
        // Already at its end, or Static standing where it is (a refused
        // size): it stands, 1:1.
        let there = retarget_item(rc(-701, 1, -61, 481), 255, 255, &next);
        assert_eq!(there.kind, MotionKind::Static);
        let refused = item(rc(0, 0, 700, 480), rc(0, 0, 640, 480), MotionKind::Static);
        let seg = retarget_item(refused.from, 255, 255, &refused);
        assert_eq!(seg.kind, MotionKind::Static);
        assert_eq!(motion_rect(&seg, 0.6), refused.from);
    }

    #[test]
    fn a_reaim_carries_the_speed_it_had() {
        // Mid-scroll (first segment halfway, eased slope 3), a key press
        // sends the strip a column further: the new segment starts at the
        // tiles' speed as a share of what is left (3 x 1000 / 1500 = 2).
        let s = motion_slope(0.5, None);
        assert!((s - 3.0).abs() < 1e-12);
        let old = item(
            rc(0, 0, 900, 480),
            rc(-1000, 0, -100, 480),
            MotionKind::Move,
        );
        let at = motion_rect(&old, motion_ease(0.5, None));
        let seg = |to: RECT| retarget_item(at, 255, 255, &item(old.to, to, MotionKind::Move));
        let on = seg(rc(-2000, 0, -1100, 480));
        assert_eq!(reaim_slope(s, &[(old, on)]), 2.0);
        // A reversal starts from rest; a hop shorter than the speed carries
        // is capped at ease-out cubic's 3 (never an overshoot).
        assert_eq!(reaim_slope(s, &[(old, seg(rc(0, 0, 900, 480)))]), 0.0);
        assert_eq!(reaim_slope(s, &[(old, seg(rc(-510, 0, 390, 480)))]), 3.0);
        // A tile that stood carries no speed; nothing moving = rest.
        let stood = MotionItem {
            kind: MotionKind::Static,
            ..old
        };
        assert_eq!(reaim_slope(s, &[(stood, on)]), 0.0);
        assert_eq!(reaim_slope(s, &[]), 0.0);
    }

    #[test]
    fn reaim_restarts_only_for_a_different_layout() {
        let a = item(rc(0, 0, 10, 10), rc(100, 0, 110, 10), MotionKind::Move);
        let b = MotionItem { hwnd: 0xB, ..a };
        let cur = [a, b];
        // The same ends again (from differs: the manager reads the windows
        // where they were placed): keep the course.
        let same = [
            MotionItem {
                from: a.to,
                kind: MotionKind::Static,
                ..a
            },
            b,
        ];
        assert!(!reaim_changes(&cur, &same));
        // An end moved, an opacity or dim changed, one left, one joined.
        let moved = [
            MotionItem {
                to: rc(200, 0, 210, 10),
                ..a
            },
            b,
        ];
        assert!(reaim_changes(&cur, &moved));
        assert!(reaim_changes(&cur, &[MotionItem { a1: 0, ..a }, b]));
        assert!(reaim_changes(&cur, &[MotionItem { d1: 204, ..a }, b]));
        assert!(reaim_changes(&cur, &[a]));
        let c = MotionItem { hwnd: 0xC, ..a };
        assert!(reaim_changes(&cur, &[a, b, c]));
    }

    #[test]
    fn a_reaim_keeps_the_end_of_a_tile_whose_slot_did_not_change() {
        // B grows from a quarter to the right half. Focus moves a few ms
        // later (no retile); the re-aim reads B before its posted move
        // lands: its slot is the same, its frame still the quarter.
        let (quarter, half) = (rc(964, 8, 1912, 516), rc(964, 8, 1912, 1032));
        let cur = [MotionItem {
            d1: 204,
            ..item(quarter, half, MotionKind::Move)
        }];
        let stale = MotionItem {
            to: quarter,
            kind: MotionKind::Static,
            d1: 255,
            slot_same: true,
            ..item(quarter, quarter, MotionKind::Static)
        };
        let n = reaim_keep(&cur, &stale);
        assert_eq!((n.to, n.kind, n.d1), (half, MotionKind::Move, 255));
        // Only the dim changed: the segment restarts, still morphing to half.
        assert!(reaim_changes(&cur, &[n]));
        let seg = retarget_item(quarter, 255, 204, &n);
        assert_eq!((seg.kind, motion_rect(&seg, 1.0)), (MotionKind::Move, half));
        // A changed slot, a standing item or a newcomer takes the re-read.
        let moved = MotionItem {
            slot_same: false,
            ..stale
        };
        assert_eq!(reaim_keep(&cur, &moved), moved);
        let standing = [item(quarter, quarter, MotionKind::Static)];
        assert_eq!(reaim_keep(&standing, &stale), stale);
        assert_eq!(reaim_keep(&[], &stale), stale);
    }

    #[test]
    fn dim_ends_where_style_window_leaves_the_window() {
        // style_window's alpha, bit for bit: 0.8 -> 204, focused 255, off None.
        assert_eq!(styled_alpha(false, 0.8), Some(204));
        assert_eq!(styled_alpha(true, 0.8), Some(255));
        assert_eq!(styled_alpha(false, 0.1), Some(25));
        assert_eq!(styled_alpha(false, 1.0), None);
        assert_eq!(styled_alpha(true, 0.999), None);
        // Drawn opacity = visibility x dim: exact at both ends of a motion.
        for d in [255u8, 204, 102, 25] {
            assert_eq!(drawn_alpha(255, d), d);
            assert_eq!(drawn_alpha(0, d), 0);
            assert_eq!(drawn_alpha(d, 255), d);
        }
        assert_eq!(drawn_alpha(128, 204), 102);
        // A window losing focus mid-motion: 255 at frame 0 (the screen), the
        // styled alpha on the last frame (what the reveal uncovers).
        let end = styled_alpha(false, 0.8).unwrap();
        assert_eq!(drawn_alpha(255, motion_alpha(255, end, 0.0)), 255);
        assert_eq!(drawn_alpha(255, motion_alpha(255, end, 1.0)), end);
    }

    #[test]
    fn motion_alphas_fade_only_ends_hidden_inside_the_work_area() {
        let wa = rc(0, 0, 1920, 1040);
        let on = rc(100, 0, 900, 1040);
        let off = rc(2000, 0, 2800, 1040);
        let bleed = rc(1500, 0, 2300, 1040);
        // Plain move on screen.
        assert_eq!(
            motion_alphas(false, on, false, false, on, wa),
            Some((255, 255))
        );
        // Scrolling off or in from a park spot: opaque, clipped by the edge.
        assert_eq!(
            motion_alphas(false, on, true, false, off, wa),
            Some((255, 255))
        );
        assert_eq!(
            motion_alphas(true, off, false, false, on, wa),
            Some((255, 255))
        );
        // Parked for bleeding onto another monitor: fades out, or in.
        assert_eq!(
            motion_alphas(false, on, true, false, bleed, wa),
            Some((255, 0))
        );
        assert_eq!(
            motion_alphas(true, bleed, false, false, on, wa),
            Some((0, 255))
        );
        // A tab switch: the old shown tab fades out in place, the new one in.
        assert_eq!(motion_alphas(false, on, true, true, on, wa), Some((255, 0)));
        assert_eq!(
            motion_alphas(true, on, false, false, on, wa),
            Some((0, 255))
        );
        // An inactive tab before and after is never drawn, even crossing.
        assert_eq!(motion_alphas(true, off, true, true, on, wa), None);
    }

    #[test]
    fn shadow_nine_slice_fades_out_and_frames_the_item() {
        let r = 4;
        assert_eq!(shadow_alpha(0.0, r), SHADOW_ALPHA as u8);
        assert_eq!(shadow_alpha(4.0, r), 0);
        assert_eq!(shadow_alpha(9.0, r), 0);
        assert_eq!(shadow_alpha(1.0, 0), 0);
        assert!(shadow_alpha(1.0, r) > shadow_alpha(2.0, r));
        let px = shadow_pixels(r);
        let n = (2 * r + 1) as usize;
        assert_eq!(px.len(), n * n);
        // Premultiplied black: only alpha. Peak at the centre, none in the
        // far corners (distance r*sqrt(2) > r).
        assert!(px.iter().all(|p| p & 0x00FF_FFFF == 0));
        assert_eq!(px[n * (r as usize) + r as usize] >> 24, SHADOW_ALPHA as u32);
        assert_eq!(px[0], 0);
        assert_eq!(px[n * n - 1], 0);
        // The pieces hug the item: corners outside its corners, edges along
        // its sides; every source inside the (2r+1)-square bitmap.
        let item_rc = rc(10, 20, 110, 70);
        let s = shadow_slices(item_rc, r);
        assert_eq!(s[0].0, rc(6, 16, 10, 20));
        assert_eq!(s[3].0, rc(110, 70, 114, 74));
        assert_eq!(s[4].0, rc(10, 16, 110, 20));
        assert_eq!(s[7].0, rc(110, 20, 114, 70));
        let side = 2 * r + 1;
        for (_, src) in s {
            assert!(src.left >= 0 && src.top >= 0 && src.right <= side && src.bottom <= side);
            assert!(src.right > src.left && src.bottom > src.top);
        }
    }

    /// A 10 x 10 cold snapshot owning test handle `raw`.
    fn cold_bmp(raw: isize) -> ColdBmp {
        ColdBmp {
            bmp: Bmp::new(raw).unwrap(),
            w: 10,
            h: 10,
        }
    }

    fn raws(v: &[ColdBmp]) -> Vec<isize> {
        v.iter().map(|c| c.bmp.raw()).collect()
    }

    #[test]
    fn cold_cache_queues_once_hands_over_once_and_frees_what_leaves() {
        // A local cache, never the COLD static: snapshots freed on another
        // test's thread would land in that thread's BMP_FREED.
        let _ = freed();
        let mut c = ColdCache::default();
        assert!(c.request(0xA));
        assert!(!c.request(0xA), "queued once");
        assert!(c.request(0xB));
        assert!(c.store(0xA, 0, Some(cold_bmp(0x1A))).is_empty());
        assert!(!c.request(0xA), "stored: not asked again");
        assert_eq!(c.want, vec![0xB]);
        // Handed over whole, once; then a re-ask queues it again.
        let got = c.take(0xA).expect("stored");
        assert_eq!((got.bmp.raw(), got.w, got.h), (0x1A, 10, 10));
        assert!(c.take(0xA).is_none());
        assert!(freed().is_empty(), "the taker owns it now");
        drop(got);
        assert_eq!(freed(), vec![0x1A]);
        assert!(c.request(0xA));
        // A failed shot stays (no retry), and is never handed over.
        assert!(c.store(0xB, 0, None).is_empty());
        assert!(c.take(0xB).is_none());
        assert!(!c.request(0xB));
        // An eviction cancels a request: the shot coming back is not stored
        // but handed back to be freed.
        assert!(c.request(0xC));
        assert!(c.forget(0xC).is_empty());
        let back = c.store(0xC, 0, Some(cold_bmp(0x1C)));
        assert_eq!(raws(&back), vec![0x1C]);
        assert!(c.snaps.iter().all(|s| s.0 != 0xC));
        drop(back);
        assert_eq!(freed(), vec![0x1C]);
        // A clear with a shot in flight: the stale shot comes back freed and
        // the request made after the clear stays queued, to be shot again.
        let mut k = ColdCache::default();
        assert!(k.request(0xE));
        let e = k.epoch;
        drop(k.clear());
        assert!(k.request(0xE));
        let back = k.store(0xE, e, Some(cold_bmp(0x1E)));
        assert_eq!(raws(&back), vec![0x1E]);
        assert_eq!((k.want.as_slice(), k.snaps.len()), (&[0xE][..], 0));
        drop(back);
        assert_eq!(freed(), vec![0x1E]);
        // Untracked windows leave with their snapshot and their request.
        assert!(c.request(0xD));
        assert!(c.store(0xD, 0, Some(cold_bmp(0x1D))).is_empty());
        let gone = c.retain(|h| h != 0xD && h != 0xA);
        assert_eq!(raws(&gone), vec![0x1D]);
        assert!(!c.want.contains(&0xA));
        drop(gone);
        assert_eq!(freed(), vec![0x1D]);
        // Bounded: the oldest snapshots go first.
        let mut c = ColdCache::default();
        for i in 0..COLD_MAX as isize + 2 {
            assert!(c.request(0x100 + i));
            drop(c.store(0x100 + i, 0, Some(cold_bmp(0x200 + i))));
        }
        assert_eq!(c.snaps.len(), COLD_MAX);
        assert_eq!(freed(), vec![0x200, 0x201]);
        drop(c);
        assert_eq!(freed().len(), COLD_MAX);
    }

    #[test]
    fn a_native_drag_end_forgets_the_rect_astur_last_sent() {
        let mut m = test_manager(1, 1);
        m.tiling = false;
        let h = 0x7E57_0734;
        LAST_SENT
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(h, rc(-900, 0, 100, 500));
        unsafe { process(&mut m, Cmd::DragResized(h, None)) };
        assert!(LAST_SENT
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|s| !s.contains_key(&h)));
    }

    /// A hidden, never-shown window of our own, for tests that need a real
    /// HWND.
    fn test_window(w: i32, h: i32) -> HWND {
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        }
    }

    /// Review 3: an Aero-snap maximise ends the native drag maximised; its
    /// LAST_SENT entry stays, so app_keeps keeps the maximise (#32).
    #[test]
    fn a_snap_maximised_drag_end_keeps_the_rect_astur_last_sent() {
        unsafe {
            let w = test_window(100, 100);
            let style = GetWindowLongW(w, GWL_STYLE) as u32;
            SetWindowLongW(
                w,
                GWL_STYLE,
                (style | windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZE.0) as i32,
            );
            assert!(IsZoomed(w).as_bool(), "precondition: maximised");
            let h = w.0 as isize;
            let mut m = test_manager(1, 1);
            m.tiling = false;
            LAST_SENT
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .insert(h, rc(-900, 0, 100, 500));
            process(&mut m, Cmd::DragResized(h, None));
            assert!(LAST_SENT
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|s| s.contains_key(&h)));
            last_sent_forget(h);
            let _ = DestroyWindow(w);
        }
    }

    /// Review: an Aero-snap maximise ends the drag maximised; it is not a
    /// resize, so the master ratio (or a split, a column width) is untouched.
    #[test]
    fn a_snap_maximise_leaves_the_layout_alone() {
        unsafe {
            let w = test_window(100, 100);
            let style = GetWindowLongW(w, GWL_STYLE) as u32;
            SetWindowLongW(
                w,
                GWL_STYLE,
                (style | windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZE.0) as i32,
            );
            let h = w.0 as isize;
            let mut m = test_manager(1, 1);
            m.monitors[0].workspaces[0].layout = Some("master");
            m.monitors[0].workspaces[0].windows = vec![h];
            m.monitors[0].workspaces[0].focused = h;
            let ratio = m.cfg.master_ratio;
            process(&mut m, Cmd::DragResized(h, None));
            assert_eq!(m.cfg.master_ratio, ratio);
            assert_model_sound(&m, &[h]);
            last_sent_forget(h);
            let _ = DestroyWindow(w);
        }
    }

    /// Review 3: a strip sliver Astur sent comes back on screen once nothing
    /// places the window any more (a floating workspace, tiling off, a
    /// float); one Astur did not send (the user's) stays put.
    #[test]
    fn unpark_tracked_brings_in_an_astur_sent_sliver() {
        unsafe {
            let mi = nearest_monitor_info(&rc(0, 0, 1, 1)).expect("a primary monitor");
            let (mon, wa) = (mi.rcMonitor, mi.rcWork);
            // Review 4: an edge with no monitor beyond it, or the window sits
            // mostly on that monitor and rightly stays put.
            let exposed = |t: i32| {
                nearest_monitor_info(&rc(mon.left + 8, t, mon.left + 108, t + 963))
                    .is_some_and(|m| m.rcMonitor == mon)
            };
            let Some(top) = [mon.top - 873, mon.bottom - 90]
                .into_iter()
                .find(|&t| exposed(t))
            else {
                eprintln!("skipped: monitors both above and below the primary");
                return;
            };
            let (a, b) = (test_window(100, 963), test_window(100, 963));
            for w in [a, b] {
                SetWindowPos(
                    w,
                    None,
                    mon.left + 8,
                    top,
                    100,
                    963,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
                .unwrap();
            }
            let (ha, hb) = (a.0 as isize, b.0 as isize);
            let sliver = window_rect_of(ha);
            assert!(
                mostly_outside(&sliver, &mon),
                "precondition: a sliver {sliver:?}"
            );
            LAST_SENT
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .insert(ha, sliver);
            assert!(unpark_tracked(ha));
            let r = window_rect_of(ha);
            assert!(
                r.left >= wa.left
                    && r.top >= wa.top
                    && r.right <= wa.right
                    && r.bottom <= wa.bottom,
                "{r:?} in {wa:?}"
            );
            assert!(LAST_SENT
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(|s| !s.contains_key(&ha)));
            assert!(!unpark_tracked(hb), "not sent by Astur: stays put");
            assert_eq!(window_rect_of(hb), sliver);
            let _ = DestroyWindow(a);
            let _ = DestroyWindow(b);
        }
    }

    /// Review 3: a native title-bar drag of an explicit float onto another
    /// monitor re-homes it (B-06), on a floating workspace (else its retile
    /// centres it back) and on a tiled one (else the old monitor's next
    /// switch hides it).
    #[test]
    fn native_drag_rehomes_an_explicit_float_off_a_floating_workspace() {
        for layout in [Some("floating"), None] {
            unsafe {
                let w = test_window(100, 100);
                let h = w.0 as isize;
                let mut m = test_manager(2, 1);
                m.monitors[1].hmon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST).0 as isize;
                m.monitors[0].workspaces[0].layout = layout;
                add(&mut m, 0, 0, h, true);
                process(&mut m, Cmd::DragResized(h, None));
                assert_eq!(m.locate(h), Some((1, 0)), "{layout:?}");
                assert!(m.monitors[1].workspaces[0].floating.contains(&h));
                assert_model_sound(&m, &[h]);
                let _ = DestroyWindow(w);
            }
        }
    }

    #[test]
    fn cold_cache_wants_only_the_nearest_candidates_and_never_churns() {
        let _ = freed();
        let mut c = ColdCache::default();
        // More candidates than fit: only the first (nearest) COLD_MAX queue.
        let cands: Vec<isize> = (0..COLD_MAX as isize + 4).map(|i| 0x100 + i).collect();
        let (queued, dead) = c.want_only(&cands);
        assert!(queued && dead.is_empty());
        assert_eq!(c.want.as_slice(), &cands[..COLD_MAX]);
        for &h in &cands[..COLD_MAX] {
            assert!(
                c.store(h, 0, Some(cold_bmp(h + 0x100))).is_empty(),
                "never overflows"
            );
        }
        // The next command asks again: nothing re-queued, nothing shot twice.
        let (queued, dead) = c.want_only(&cands);
        assert!(!queued && dead.is_empty());
        assert!(freed().is_empty());
        // A tile no longer a candidate (scrolled away, out of range) leaves.
        let (_, dead) = c.want_only(&cands[1..]);
        assert_eq!(raws(&dead), vec![0x200]);
        drop(dead);
        assert_eq!(freed(), vec![0x200]);
        drop(c);
    }

    #[test]
    fn cold_snapshots_are_wanted_only_for_parked_tiles_near_the_view() {
        let wa = rc(0, 0, 1920, 1040);
        let fulls = [rc(0, 0, 1920, 1080), rc(1920, 0, 3840, 1080)];
        let parked = rc(-5000, 3000, -4000, 4040); // on no monitor
                                                   // The next column right of the view, and an inactive tab in view.
        assert!(cold_wanted(parked, rc(1930, 0, 2890, 1040), wa, &fulls));
        assert!(cold_wanted(parked, rc(100, 0, 900, 1040), wa, &fulls));
        // More than a view width off either side: not worth a print.
        assert!(!cold_wanted(parked, rc(3900, 0, 4800, 1040), wa, &fulls));
        assert!(!cold_wanted(parked, rc(-2900, 0, -1930, 1040), wa, &fulls));
        // A vertical strip's next row, just below the view (R8); not two
        // views down.
        assert!(cold_wanted(parked, rc(8, 1050, 1912, 1560), wa, &fulls));
        assert!(!cold_wanted(parked, rc(8, 2100, 1912, 2600), wa, &fulls));
        // Last sent on a monitor (either one): it paints there, no snapshot.
        let on = rc(100, 0, 900, 1040);
        assert!(!cold_wanted(on, on, wa, &fulls));
        let next_door = rc(2000, 0, 2900, 1040);
        assert!(!cold_wanted(next_door, rc(1930, 0, 2890, 1040), wa, &fulls));
    }

    #[test]
    fn a_replaced_reaim_hands_its_snapshots_to_the_next() {
        let _ = freed();
        let old = vec![
            (0xA, Some(cold_bmp(0x4A))), // fills the next one's empty slot
            (0xB, Some(cold_bmp(0x4B))), // the next one has its own: spare
            (0xC, Some(cold_bmp(0x4C))), // not listed any more: joins anyway
            (0xD, None),
        ];
        let mut into = vec![(0xA, None), (0xB, Some(cold_bmp(0x5B))), (0xE, None)];
        let spare = carry_cold(old, &mut into);
        assert_eq!(raws(&spare), vec![0x4B]);
        let got: Vec<(isize, Option<isize>)> = into
            .iter()
            .map(|(h, s)| (*h, s.as_ref().map(|c| c.bmp.raw())))
            .collect();
        assert_eq!(
            got,
            vec![
                (0xA, Some(0x4A)),
                (0xB, Some(0x5B)),
                (0xE, None),
                (0xC, Some(0x4C))
            ]
        );
        assert!(freed().is_empty(), "nothing freed while handed on");
        drop(spare);
        drop(into);
        let mut f = freed();
        f.sort_unstable();
        assert_eq!(f, vec![0x4A, 0x4B, 0x4C, 0x5B]);
    }

    #[test]
    fn a_reaim_admits_a_cold_newcomer_only_with_its_snapshot() {
        let area = rc(0, 0, 1920, 1040);
        let entering = item(
            rc(2000, 0, 2800, 1040),
            rc(1000, 0, 1800, 1040),
            MotionKind::Move,
        );
        let far = item(
            rc(4000, 0, 4800, 1040),
            rc(3000, 0, 3800, 1040),
            MotionKind::Move,
        );
        let none: &[(isize, Option<ColdBmp>)] = &[];
        // Warm: joins when its path enters the overlay.
        assert!(reaim_admits(&entering, false, area, none));
        assert!(!reaim_admits(&far, false, area, none));
        // Cold (blank surface): only with a snapshot to draw.
        let _ = freed();
        let blank = [(entering.hwnd, None)];
        assert!(!reaim_admits(&entering, false, area, &blank));
        let shot = [(entering.hwnd, Some(cold_bmp(0x3A)))];
        assert!(reaim_admits(&entering, false, area, &shot));
        // One the motion already draws keeps going whatever it is now.
        assert!(reaim_admits(&entering, true, area, &blank));
        assert!(reaim_admits(&far, true, area, none));
        drop(shot);
        assert_eq!(freed(), vec![0x3A]);
    }

    #[test]
    fn rect_helpers_union_contain_and_offset() {
        let a = rc(0, 0, 10, 10);
        let b = rc(5, -5, 20, 8);
        assert_eq!(rect_union(a, b), rc(0, -5, 20, 10));
        assert!(rect_contains(&rect_union(a, b), &a));
        assert!(!rect_contains(&a, &b));
        assert!(rect_contains(&a, &a));
        assert_eq!(rect_offset(a, -3, 4), rc(-3, 4, 7, 14));
        let it = item(a, rc(100, 0, 110, 10), MotionKind::Move);
        assert_eq!(motion_swept(&it), rc(0, 0, 110, 10));
    }

    #[test]
    fn fade_alpha_runs_from_the_outgoing_to_the_incoming_frame() {
        // Endpoints match what frame 0 and the reveal show, even past them.
        assert_eq!(fade_alpha(-0.5), 0);
        assert_eq!(fade_alpha(0.0), 0);
        assert_eq!(fade_alpha(1.0), 255);
        assert_eq!(fade_alpha(7.0), 255);
        // The first composed frame of a 100 ms fade (its clock ~17 ms in)
        // is a soft start, not ease-out's 43% pop; the midpoint is half.
        assert!(fade_alpha(0.17) < 13, "{}", fade_alpha(0.17));
        assert_eq!(fade_alpha(0.5), 128);
        // Never steps back in between.
        let mut last = 0u8;
        for i in 0..=1000 {
            let a = fade_alpha(i as f64 / 1000.0);
            assert!(a >= last, "alpha fell at t={}", i as f64 / 1000.0);
            last = a;
        }
    }

    #[test]
    fn rects_overlap_needs_a_shared_pixel() {
        let a = rc(0, 0, 10, 10);
        assert!(rects_overlap(&a, &rc(9, 9, 20, 20)));
        assert!(
            !rects_overlap(&a, &rc(10, 0, 20, 10)),
            "touching edges share none"
        );
        assert!(!rects_overlap(&a, &rc(0, 10, 10, 20)));
        assert!(rects_overlap(&a, &rc(-5, -5, 50, 50)));
    }

    // ---- workspace snapshots ------------------------------------------------

    fn snap(bmp: isize, w: i32, h: i32) -> Snap {
        Snap {
            bmp: Bmp::new(bmp).unwrap(),
            rects: vec![RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 10,
            }],
            w,
            h,
        }
    }

    /// Handles the test deleter has freed on this thread so far, cleared.
    fn freed() -> Vec<isize> {
        BMP_FREED.with(|f| std::mem::take(&mut *f.borrow_mut()))
    }

    #[test]
    fn a_snapshot_is_taken_once_and_handed_over_whole() {
        let mut map = SnapMap::new();
        map.insert((0x10, 2), snap(0xB1, 1920, 1040));
        map.insert((0x10, 3), snap(0xB2, 1920, 1040));
        let mut rejected = Vec::new();
        let got = snap_take_from(&mut map, (0x10, 2), 1920, 1040, |b| rejected.push(b.raw()));
        let got = got.expect("first take hands the snapshot over");
        assert_eq!((got.bmp.raw(), got.rects.len()), (0xB1, 1));
        // Gone from the cache: a second take finds nothing, and nothing else
        // was touched.
        assert!(
            snap_take_from(&mut map, (0x10, 2), 1920, 1040, |b| rejected.push(b.raw())).is_none()
        );
        assert!(map.contains_key(&(0x10, 3)));
        assert!(rejected.is_empty());
    }

    #[test]
    fn a_wrong_size_snapshot_is_removed_and_freed_not_handed_over() {
        let mut map = SnapMap::new();
        map.insert((0x10, 2), snap(0xB1, 1920, 1040));
        let mut rejected = Vec::new();
        // The work area shrank (bar height, resolution) since it was stored.
        let got = snap_take_from(&mut map, (0x10, 2), 1920, 1000, |b| rejected.push(b.raw()));
        assert!(got.is_none());
        assert_eq!(rejected, vec![0xB1]);
        assert!(map.is_empty());
        // A missing key rejects nothing.
        assert!(
            snap_take_from(&mut map, (0x11, 0), 1920, 1000, |b| rejected.push(b.raw())).is_none()
        );
        assert_eq!(rejected, vec![0xB1]);
    }

    #[test]
    fn a_removed_snapshot_is_freed_exactly_once() {
        let _ = freed();
        let mut map = SnapMap::new();
        map.insert((0x10, 2), snap(0xB1, 1920, 1040));
        map.insert((0x10, 3), snap(0xB2, 1920, 1040));
        let mut dead = Vec::new();
        assert!(snap_remove_from(&mut map, (0x10, 2), |b| dead.push(b)));
        assert!(
            freed().is_empty(),
            "not freed while the caller still holds it"
        );
        drop(dead);
        assert_eq!(freed(), vec![0xB1]);
        assert!(!map.contains_key(&(0x10, 2)));
        assert!(map.contains_key(&(0x10, 3)), "only that entry");
        // Nothing left to remove: nothing freed twice.
        assert!(!snap_remove_from(&mut map, (0x10, 2), drop)); // was |b| drop(b) ));
        assert!(freed().is_empty());
    }

    #[test]
    fn an_owned_bitmap_is_freed_exactly_once_and_cannot_be_cloned() {
        let _ = freed();
        // A failed capture is no bitmap at all: nothing to own, nothing freed.
        assert!(Bmp::new(0).is_none());
        let b = Bmp::new(0xC1).unwrap();
        // Moved through a hand-off (a request, the return queue): still one owner.
        let moved = Some(b);
        assert!(freed().is_empty());
        drop(moved);
        assert_eq!(freed(), vec![0xC1]);
        // Compile-time: Bmp must not be Clone (and so not Copy). If it were,
        // both impls below would apply and the `_` would be ambiguous.
        trait AmbiguousIfClone<A> {
            fn check() {}
        }
        impl<T: ?Sized> AmbiguousIfClone<()> for T {}
        impl<T: Clone> AmbiguousIfClone<u8> for T {}
        <Bmp as AmbiguousIfClone<_>>::check();
    }

    fn ret(key: (isize, usize), gen: u64, bmp: isize) -> SnapReturn {
        SnapReturn {
            key,
            gen,
            snap: snap(bmp, 1920, 1040),
        }
    }

    #[test]
    fn the_first_capture_after_a_clear_comes_back_as_the_snapshot() {
        // The only test touching the SNAP / SNAP_RETURNS statics. No real
        // GDI object is involved (the test deleter records; GdiFlush is a
        // no-op without a batch).
        unsafe {
            snap_clear(); // no cache at all: the state after startup or a reload
            let _ = freed();
            snap_keep(0x20, 1, 5);
            snap_return(ret((0x20, 1), 5, 0xD1));
            // A stale capture of another key, handed back meanwhile, is freed.
            snap_return(ret((0x20, 2), 4, 0xD2));
            snap_drain();
            assert_eq!(freed(), vec![0xD2]);
            let (bmp, rects) = snap_take(0x20, 1, 1920, 1040).expect("kept on its return");
            assert_eq!((bmp.raw(), rects.len()), (0xD1, 1));
            drop(bmp);
            // Left again without a keepable capture: the next one is disowned.
            snap_keep(0x20, 1, 6);
            assert!(!snap_remove(0x20, 1));
            snap_return(ret((0x20, 1), 6, 0xD3));
            snap_drain();
            assert!(snap_take(0x20, 1, 1920, 1040).is_none());
            let mut f = freed();
            f.sort_unstable();
            assert_eq!(f, vec![0xD1, 0xD3]);
            snap_clear();
        }
    }

    #[test]
    fn a_returned_capture_is_kept_only_if_it_is_the_newest_wanted() {
        let _ = freed();
        let mut cache = SnapCache::default();
        // (m, 1): left with capture 7, whose capture is wanted; an entry
        // already sits there (stored by some earlier drain).
        cache.map.insert((0x10, 1), snap(0xA0, 1920, 1040));
        cache.newest.insert((0x10, 1), 7);
        // (m, 2): left again since (newest 9), so capture 8 is stale.
        cache.newest.insert((0x10, 2), 9);
        // (m, 3): left with an overlay in the capture, or a reload since:
        // no newest entry at all.
        let rets = vec![
            ret((0x10, 1), 7, 0xB7),
            ret((0x10, 2), 8, 0xB8),
            ret((0x10, 3), 5, 0xB5),
        ];
        let mut dead = Vec::new();
        snap_apply_returns(&mut cache, rets, &mut dead);
        // Kept: 7, replacing (and freeing, once) the older entry.
        assert_eq!(cache.map.get(&(0x10, 1)).map(|s| s.bmp.raw()), Some(0xB7));
        assert!(
            !cache.newest.contains_key(&(0x10, 1)),
            "a gen is stored at most once"
        );
        // Stale and unwanted ones never land, and 9 is still awaited.
        assert!(!cache.map.contains_key(&(0x10, 2)));
        assert!(!cache.map.contains_key(&(0x10, 3)));
        assert_eq!(cache.newest.get(&(0x10, 2)), Some(&9));
        // Nothing freed under the (would-be) lock; the caller drops `dead`.
        assert!(freed().is_empty());
        drop(dead);
        let mut f = freed();
        f.sort_unstable();
        assert_eq!(f, vec![0xA0, 0xB5, 0xB8]);
        // The same capture returned twice (a bug) is not stored twice.
        let mut dead = Vec::new();
        snap_apply_returns(&mut cache, vec![ret((0x10, 1), 7, 0xB9)], &mut dead);
        assert_eq!(cache.map.get(&(0x10, 1)).map(|s| s.bmp.raw()), Some(0xB7));
        drop(dead);
        assert_eq!(freed(), vec![0xB9]);
    }

    #[test]
    fn only_a_cross_monitor_move_reflows_the_source_at_once() {
        assert!(!move_needs_source_retile(0, 0));
        assert!(!move_needs_source_retile(2, 2));
        assert!(move_needs_source_retile(1, 0));
        assert!(move_needs_source_retile(0, 1));
    }

    #[test]
    fn a_pure_move_keeps_its_width_every_frame() {
        // The compose lerp: the Blit fast path only fires if moving both edges
        // by the same delta never changes the rounded width.
        let lerp = |a: i32, b: i32, e: f64| (a as f64 + (b - a) as f64 * e).round() as i32;
        for step in 0..=100 {
            let e = step as f64 / 100.0;
            let l = lerp(10, 973, e);
            let r = lerp(960, 1923, e);
            assert_eq!(r - l, 950, "e = {e}");
        }
    }

    // ---- workspace model --------------------------------------------------
    // `Manager` owns window membership. These tests exercise it directly (no
    // Win32, no real windows), which is the whole point of routing every
    // membership change through `move_window`/`detach_window`: the bug class
    // they replaced — a window dropped from `floating`, or left owned by the
    // monitor it is no longer on — is now checkable in CI.

    fn test_manager(monitors: usize, workspaces: usize) -> Manager {
        let mons = (0..monitors)
            .map(|i| {
                Monitor::new(
                    0x1000 + i as isize,
                    RECT {
                        left: i as i32 * 1920,
                        top: 0,
                        right: (i as i32 + 1) * 1920,
                        bottom: 1080,
                    },
                    workspaces,
                )
            })
            .collect();
        // INDEX is a global mirror of membership; tests must not inherit a
        // previous test's snapshot, and `locate` falls back to a linear scan.
        *INDEX.lock().unwrap() = None;
        Manager {
            monitors: mons,
            focused_mon: 0,
            primary: 0,
            tiling: true,
            cfg: Config::defaults(),
            pending_launch_mon: 0,
            natural: HashMap::new(),
        }
    }

    /// Every tracked window appears exactly once across every workspace, and
    /// `floating` is always a subset of `windows`.
    fn assert_model_sound(mgr: &Manager, expect: &[isize]) {
        let mut seen: Vec<isize> = Vec::new();
        for m in &mgr.monitors {
            for ws in &m.workspaces {
                for &h in &ws.windows {
                    assert!(!seen.contains(&h), "window {h:#x} is in two workspaces");
                    seen.push(h);
                }
                for &f in &ws.floating {
                    assert!(
                        ws.windows.contains(&f),
                        "floating {f:#x} is not in its workspace's windows"
                    );
                }
                assert!(
                    ws.focused == 0 || ws.windows.contains(&ws.focused),
                    "workspace focus {:#x} is not one of its own windows",
                    ws.focused
                );
            }
        }
        seen.sort_unstable();
        let mut want = expect.to_vec();
        want.sort_unstable();
        assert_eq!(seen, want, "windows were lost or duplicated");
    }

    fn add(mgr: &mut Manager, mi: usize, wi: usize, h: isize, floating: bool) {
        let ws = &mut mgr.monitors[mi].workspaces[wi];
        ws.windows.push(h);
        if floating {
            ws.floating.push(h);
        }
        ws.focused = h;
    }

    #[test]
    fn focus_became_empty_only_when_focus_turns_to_nothing() {
        // #25: a terminal on monitor 0, a window on monitor 1.
        let mut mgr = test_manager(2, 2);
        add(&mut mgr, 1, 0, 0xB, false);
        add(&mut mgr, 0, 0, 0xA, false);
        let before = mgr.focused();
        assert_eq!(mgr.detach_window(0xA), Some((0, 0, false)));
        assert!(
            focus_became_empty(before, mgr.focused()),
            "last window closed"
        );
        assert!(
            !focus_became_empty(mgr.focused(), mgr.focused()),
            "still empty: no re-claim"
        );
        let before = mgr.focused();
        mgr.focused_mon = 1;
        assert!(
            !focus_became_empty(before, mgr.focused()),
            "focus on a window"
        );
        let before = mgr.focused();
        mgr.focused_mon = 0;
        assert!(
            focus_became_empty(before, mgr.focused()),
            "focus moved to the empty monitor"
        );
        let before = mgr.focused();
        mgr.monitors[0].active = 1;
        assert!(
            focus_became_empty(before, mgr.focused()),
            "empty to empty workspace"
        );
    }

    #[test]
    fn move_window_carries_the_floating_flag() {
        // B-07: Alt+Shift+<n> on a floated window silently re-tiled it.
        let mut mgr = test_manager(1, 3);
        add(&mut mgr, 0, 0, 0xA, true);
        assert!(mgr.move_window(0xA, 0, 2, None));
        assert!(mgr.monitors[0].workspaces[2].floating.contains(&0xA));
        assert!(mgr.monitors[0].workspaces[0].floating.is_empty());
        assert_model_sound(&mgr, &[0xA]);
    }

    #[test]
    fn move_window_across_monitors_changes_owner() {
        // B-06: the window stayed owned by the monitor it had left, so
        // switching workspaces there hid a window visible on the other screen.
        let mut mgr = test_manager(2, 2);
        add(&mut mgr, 0, 0, 0xA, true);
        add(&mut mgr, 0, 0, 0xB, false);
        assert!(mgr.move_window(0xA, 1, 0, None));
        assert_eq!(mgr.locate(0xA), Some((1, 0)));
        assert!(mgr.monitors[1].workspaces[0].floating.contains(&0xA));
        // The source workspace repaired its own focus rather than pointing at a
        // window it no longer owns.
        assert_eq!(mgr.monitors[0].workspaces[0].focused, 0xB);
        assert_model_sound(&mgr, &[0xA, 0xB]);
    }

    #[test]
    fn move_window_to_a_missing_destination_changes_nothing() {
        let mut mgr = test_manager(1, 2);
        add(&mut mgr, 0, 0, 0xA, false);
        assert!(!mgr.move_window(0xA, 5, 0, None), "bogus monitor");
        assert!(!mgr.move_window(0xA, 0, 9, None), "bogus workspace");
        assert_eq!(mgr.locate(0xA), Some((0, 0)));
        assert_model_sound(&mgr, &[0xA]);
    }

    #[test]
    fn move_window_honours_the_drop_position() {
        let mut mgr = test_manager(2, 1);
        add(&mut mgr, 1, 0, 0xB, false);
        add(&mut mgr, 1, 0, 0xC, false);
        add(&mut mgr, 0, 0, 0xA, false);
        assert!(mgr.move_window(0xA, 1, 0, Some(DropAt::Index(1))));
        assert_eq!(mgr.monitors[1].workspaces[0].windows, vec![0xB, 0xA, 0xC]);
        assert_model_sound(&mgr, &[0xA, 0xB, 0xC]);
    }

    #[test]
    fn a_window_is_never_lost_by_any_sequence_of_moves() {
        let mut mgr = test_manager(3, 4);
        let all: Vec<isize> = (1..=9).collect();
        for (i, &h) in all.iter().enumerate() {
            add(&mut mgr, i % 3, i % 4, h, i % 2 == 0);
        }
        assert_model_sound(&mgr, &all);
        // Deterministic shuffle: every window visits every monitor/workspace.
        for round in 0..7usize {
            for (i, &h) in all.iter().enumerate() {
                let to_mi = (i + round) % 3;
                let to_wi = (i * 2 + round) % 4;
                assert!(mgr.move_window(h, to_mi, to_wi, None));
                assert_model_sound(&mgr, &all);
            }
        }
    }

    #[test]
    fn detach_repairs_focus_and_reports_floating() {
        let mut mgr = test_manager(1, 1);
        add(&mut mgr, 0, 0, 0xA, false);
        add(&mut mgr, 0, 0, 0xB, true);
        assert_eq!(mgr.detach_window(0xB), Some((0, 0, true)));
        assert_eq!(mgr.monitors[0].workspaces[0].focused, 0xA);
        assert_eq!(mgr.detach_window(0xB), None, "already gone");
        assert_model_sound(&mgr, &[0xA]);
    }

    #[test]
    fn focused_never_indexes_out_of_range() {
        let mut mgr = test_manager(1, 1);
        add(&mut mgr, 0, 0, 0xA, false);
        // A stale focused_mon (monitor unplugged mid-command) must not panic —
        // `panic = "abort"` would take the WM down and strand hidden windows.
        mgr.focused_mon = 7;
        let (mi, _, _) = mgr.focused();
        assert_eq!(mi, 0);
        mgr.monitors.clear();
        assert_eq!(mgr.focused(), (0, 0, 0));
    }

    #[test]
    fn shrinking_the_workspace_count_keeps_windows_and_focus() {
        // B-14: the folded workspace's `focused` was dropped on the floor.
        let mut mgr = test_manager(1, 3);
        add(&mut mgr, 0, 2, 0xA, false);
        add(&mut mgr, 0, 2, 0xB, true);
        mgr.monitors[0].workspaces[2].focused = 0xB;
        distribute_workspaces(&mut mgr.monitors, 0, 1, true);
        assert_eq!(mgr.monitors[0].workspaces.len(), 1);
        assert_eq!(mgr.locate(0xA), Some((0, 0)));
        assert!(
            mgr.monitors[0].workspaces[0].floating.contains(&0xB),
            "folding a workspace must not re-tile its floating windows"
        );
        assert_eq!(mgr.monitors[0].workspaces[0].focused, 0xB);
        assert_model_sound(&mgr, &[0xA, 0xB]);
    }

    // ---- switch bursts ------------------------------------------------------

    fn queue(cmds: Vec<Cmd>) -> VecDeque<Cmd> {
        cmds.into()
    }

    fn five_workspaces() -> Manager {
        let mut mgr = test_manager(1, 5);
        mgr.cfg.workspaces = 5;
        mgr
    }

    #[test]
    fn a_later_switch_overrides_earlier_wheel_steps() {
        let mgr = five_workspaces();
        let hm = mgr.monitors[0].hmon;
        let mut rest = queue(vec![Cmd::Switch(3)]);
        let got = mgr.fold_switches(&Cmd::BarCycle(hm, 1), &mut rest);
        assert_eq!(got, (Some((0, 3)), 1));
        assert!(rest.is_empty());
    }

    #[test]
    fn a_wheel_step_applies_to_where_the_burst_has_got_to() {
        let mgr = five_workspaces();
        let hm = mgr.monitors[0].hmon;
        // [Switch(5th), BarCycle(+1)] wraps to the 1st, not active + 1.
        let mut rest = queue(vec![Cmd::BarCycle(hm, 1)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(4), &mut rest),
            (Some((0, 0)), 1)
        );
        let mut rest = queue(vec![Cmd::BarCycle(hm, 1), Cmd::BarCycle(hm, 1)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::BarCycle(hm, 1), &mut rest),
            (Some((0, 3)), 2)
        );
    }

    #[test]
    fn a_no_op_switch_never_becomes_the_target() {
        let mgr = five_workspaces();
        // Alt+2 then Alt+7 with 5 workspaces: today that ends on ws2.
        let mut rest = queue(vec![Cmd::Switch(6)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(1), &mut rest),
            (Some((0, 1)), 1)
        );
        // Every command a no-op (bad index, unknown bar): nothing to do.
        let mut rest = queue(vec![Cmd::Switch(99), Cmd::BarCycle(0xDEAD, 1)]);
        assert_eq!(mgr.fold_switches(&Cmd::Switch(9), &mut rest), (None, 2));
        // One workspace: the wheel cannot cycle.
        let one = test_manager(1, 1);
        let hm = one.monitors[0].hmon;
        assert_eq!(
            one.fold_switches(&Cmd::BarCycle(hm, 1), &mut VecDeque::new()),
            (None, 0)
        );
    }

    #[test]
    fn a_burst_stops_at_any_other_command() {
        let mgr = five_workspaces();
        let mut rest = queue(vec![Cmd::Switch(2), Cmd::Focused(0xA), Cmd::Switch(3)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(1), &mut rest),
            (Some((0, 2)), 1)
        );
        assert!(matches!(rest.front(), Some(Cmd::Focused(0xA))));
        assert_eq!(rest.len(), 2);
        // Extra may switch internally: never looked inside, never crossed.
        let mut rest = queue(vec![Cmd::Extra(0), Cmd::Switch(3)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(1), &mut rest),
            (Some((0, 1)), 0)
        );
        assert_eq!(rest.len(), 2);
    }

    #[test]
    fn a_burst_stops_at_a_switch_for_another_monitor() {
        // Shared mode, primary 0: even globals on monitor 0, odd on monitor 1.
        let mgr = test_manager(2, 3);
        let mut rest = queue(vec![Cmd::Switch(2), Cmd::Switch(1), Cmd::Switch(4)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(0), &mut rest),
            (Some((0, 1)), 1)
        );
        assert_eq!(rest.len(), 2);
        let hm1 = mgr.monitors[1].hmon;
        let mut rest = queue(vec![Cmd::BarCycle(hm1, 1)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::Switch(2), &mut rest),
            (Some((0, 1)), 0)
        );
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn per_monitor_switches_go_where_a_wheel_step_moved_focus() {
        let mut mgr = test_manager(2, 3);
        mgr.cfg.per_monitor = true;
        mgr.cfg.workspaces = 3;
        let hm1 = mgr.monitors[1].hmon;
        // The wheel over monitor 1's bar focuses monitor 1, so the Switch
        // behind it lands there too, as it does unfolded.
        let mut rest = queue(vec![Cmd::Switch(2)]);
        assert_eq!(
            mgr.fold_switches(&Cmd::BarCycle(hm1, 1), &mut rest),
            (Some((1, 2)), 1)
        );
    }

    #[test]
    fn a_burst_that_ends_where_it_started_targets_the_active_workspace() {
        let mut mgr = five_workspaces();
        mgr.monitors[0].active = 2;
        let hm = mgr.monitors[0].hmon;
        let mut rest = queue(vec![Cmd::BarCycle(hm, -1)]);
        // == active: show_workspace then takes the already-showing branch.
        assert_eq!(
            mgr.fold_switches(&Cmd::BarCycle(hm, 1), &mut rest),
            (Some((0, 2)), 1)
        );
    }

    #[test]
    fn the_wheel_steps_once_per_full_notch() {
        let mut acc = 0;
        assert_eq!([40, 40, 40].map(|d| wheel_steps(&mut acc, d)), [0, 0, 1]);
        assert_eq!(acc, 0);
        // A flip drops the partial notch rather than cancelling against it.
        let mut acc = 0;
        assert_eq!(wheel_steps(&mut acc, 80), 0);
        assert_eq!(wheel_steps(&mut acc, -80), 0);
        assert_eq!(acc, -80);
        // Several notches in one event (a fast spin), both ways.
        let mut acc = 0;
        assert_eq!(wheel_steps(&mut acc, 240), 2);
        assert_eq!(wheel_steps(&mut acc, -360), -3);
    }

    #[test]
    fn slide_generations_and_holds_never_cross() {
        // An abort for k-1 cannot stop k; k's own abort, or a newer request, does.
        assert!(slide_gen_live(5, 5, 4));
        assert!(!slide_gen_live(5, 5, 5));
        assert!(!slide_gen_live(5, 6, 0));
        // Only an overlay on the glass can be held; every hold is a new value.
        assert_eq!(glass_hold(0), None);
        let on = 5u64 << 16;
        assert_eq!(glass_hold(on), Some(on + 1));
        assert_eq!(glass_hold(on + 1), Some(on + 2));
        assert_eq!(glass_hold(on | GLASS_HOLDS), None);
        // A release matches only that exact hold: not an older one, not another
        // gen's, and never an overlay nobody holds.
        assert!(glass_released(on + 2, on + 2));
        assert!(!glass_released(on + 2, on + 1));
        assert!(!glass_released(on + 1, (4u64 << 16) + 1));
        assert!(!glass_released(on, on));
    }

    #[test]
    fn monitor_cover_requires_all_four_edges() {
        let monitor = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let exact = monitor;
        let dwm_tolerance = RECT {
            left: -1918,
            top: 2,
            right: -2,
            bottom: 1078,
        };
        let navbar_reserved = RECT {
            left: -1920,
            top: 32,
            right: 0,
            bottom: 1080,
        };
        let taskbar_reserved = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };

        assert!(rect_covers_monitor(exact, monitor));
        assert!(rect_covers_monitor(dwm_tolerance, monitor));
        assert!(!rect_covers_monitor(navbar_reserved, monitor));
        assert!(!rect_covers_monitor(taskbar_reserved, monitor));
    }

    #[test]
    fn placement_leaves_only_an_app_fullscreen_tile_alone() {
        // #32: F11 browser on its slot's monitor, Astur last sent it the tile.
        let mon = Some(rc(0, 0, 1920, 1080));
        let full = rc(0, 0, 1920, 1080);
        let tile = Some(rc(8, 40, 960, 1072));
        let popup = 0x8000_0000; // WS_POPUP, no caption
        let caption = WS_CAPTION.0 | 0x0004_0000; // + WS_THICKFRAME
        assert!(is_app_fullscreen(false, popup, full, mon, tile));
        // No LAST_SENT entry: placed, or a declined tile never gets one.
        assert!(!is_app_fullscreen(false, popup, full, mon, None));
        // Maximised after Astur placed it: left maximised.
        let max = rc(-8, -8, 1928, 1048);
        assert!(is_app_fullscreen(true, caption, max, mon, tile));
        // ... but not once moved to another monitor's workspace: placed there.
        assert!(!is_app_fullscreen(
            true,
            caption,
            max,
            Some(rc(1920, 0, 3840, 1080)),
            tile
        ));
        // Maximised and never placed (adopted, after a restart): tiled.
        assert!(!is_app_fullscreen(
            true,
            caption,
            rc(0, 0, 1920, 1040),
            mon,
            None
        ));
        // Captioned, or not covering its slot's monitor: placed.
        assert!(!is_app_fullscreen(false, caption, full, mon, tile));
        assert!(!is_app_fullscreen(
            false,
            popup,
            rc(8, 40, 960, 1072),
            mon,
            tile
        ));
        assert!(!is_app_fullscreen(
            false,
            popup,
            full,
            Some(rc(1920, 0, 3840, 1080)),
            tile
        ));
        assert!(!is_app_fullscreen(false, popup, full, None, tile));
        // Astur itself sized it to the monitor (no gaps, no bar): still a tile.
        assert!(!is_app_fullscreen(false, popup, full, mon, Some(full)));
        // ... and the app trimmed a pixel off it.
        assert!(!is_app_fullscreen(
            false,
            popup,
            rc(0, 0, 1919, 1080),
            mon,
            Some(full)
        ));
    }

    // ---- launcher file search (batch 9, LAUNCH-10 / LAUNCH-11) ------------------

    #[test]
    fn provisional_rows_are_the_names_every_term_still_prefixes() {
        let names = ["Annual Report 2024.pdf", "report-draft.docx", "Budget.xlsx"];
        let keep = |q: &str| provisional_hits(names.iter().copied(), q);
        assert_eq!(keep("rep"), vec![0, 1]);
        // Case-insensitive, and every term must match (the AND of the query).
        assert_eq!(keep("ANN rep"), vec![0]);
        // A term prefixes a word; it does not match mid-word.
        assert_eq!(keep("eport"), Vec::<usize>::new());
        // Refinement only narrows: the result is a subset of the wider query's.
        let wide = keep("re");
        assert!(keep("repo").iter().all(|i| wide.contains(i)));
        // No 2+ char term: the index query returns nothing, and so does this.
        assert!(build_contains("r").is_none());
        assert_eq!(keep("r"), Vec::<usize>::new());
        assert_eq!(keep("   "), Vec::<usize>::new());
        // Quotes are stripped exactly as build_contains strips them.
        assert_eq!(keep("\"bud"), vec![2]);
    }

    #[test]
    fn a_search_result_is_stored_only_for_the_newest_generation_and_forward() {
        assert!(should_store_search(5, 5, 4));
        // Superseded while it ran.
        assert!(!should_store_search(5, 6, 4));
        // A newer generation already landed (the two-worker race).
        assert!(!should_store_search(5, 5, 5));
        assert!(!should_store_search(5, 5, 6));
    }

    #[test]
    fn the_file_result_cache_keeps_the_most_recent_queries() {
        let mut cache: VecDeque<(String, u32)> = VecDeque::new();
        for i in 0..3 {
            file_cache_put(&mut cache, format!("q{i}"), i, 2);
        }
        // Capacity 2: the oldest went first.
        assert!(file_cache_get(&mut cache, "q0").is_none());
        assert_eq!(file_cache_get(&mut cache, "q1"), Some(&1));
        // q1 is now the most recent, so a new entry pushes out q2.
        file_cache_put(&mut cache, "q3".into(), 3, 2);
        assert!(file_cache_get(&mut cache, "q2").is_none());
        assert_eq!(file_cache_get(&mut cache, "q1"), Some(&1));
        // Re-putting a key replaces it rather than duplicating it.
        file_cache_put(&mut cache, "q1".into(), 9, 2);
        assert_eq!(cache.len(), 2);
        assert_eq!(file_cache_get(&mut cache, "q1"), Some(&9));
    }

    // ---- config watcher (batch 12, LAUNCH-18) ------------------------------------

    #[test]
    fn two_writes_40ms_apart_read_once_120ms_after_the_last() {
        use std::time::Duration;
        let t0 = Instant::now();
        let idle = Duration::from_secs(10);
        let mut d = Debounce {
            quiet: Duration::from_millis(120),
            due: None,
        };
        assert_eq!(d.wait(t0, idle), idle, "nothing pending: the backstop");
        d.event(t0);
        d.event(t0 + Duration::from_millis(40));
        // The first write's deadline (t0 + 120) no longer fires.
        assert_eq!(
            d.wait(t0 + Duration::from_millis(120), idle),
            Duration::from_millis(40)
        );
        assert_eq!(
            d.wait(t0 + Duration::from_millis(160), idle),
            Duration::ZERO
        );
    }

    #[test]
    fn notify_records_yield_every_file_name_and_stop_at_a_short_buffer() {
        fn record(name: &str, last: bool) -> Vec<u8> {
            let wide: Vec<u8> = name.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            // Records are DWORD-aligned; the offset includes that padding.
            let len = 12 + wide.len();
            let padded = (len + 3) & !3;
            let mut r = Vec::new();
            r.extend_from_slice(&(if last { 0 } else { padded as u32 }).to_le_bytes());
            r.extend_from_slice(&3u32.to_le_bytes()); // FILE_ACTION_MODIFIED
            r.extend_from_slice(&(wide.len() as u32).to_le_bytes());
            r.extend_from_slice(&wide);
            r.resize(padded, 0);
            r
        }
        let mut buf = record("astur.log", false);
        buf.extend(record("navbar.conf", true));
        assert_eq!(notify_file_names(&buf), vec!["astur.log", "navbar.conf"]);
        // A name running past the end is dropped, not read out of bounds.
        let cut = &buf[..buf.len() - 8];
        assert_eq!(notify_file_names(cut), vec!["astur.log"]);
        assert!(notify_file_names(&[]).is_empty());
    }

    // ---- blocking work off the hook thread (batch 13, BAR-15 / INPUT-12) ------

    #[test]
    fn queued_volume_steps_sum_and_mute_clicks_cancel_in_pairs() {
        assert_eq!(volume_drain(0, 0), (0.0, false));
        assert_eq!(volume_drain(6, 0), (0.06, false));
        assert_eq!(volume_drain(-2, 1), (-0.02, true));
        // Two clicks before the worker ran: muted and unmuted again.
        assert_eq!(volume_drain(0, 2), (0.0, false));
        assert_eq!(volume_drain(0, 3), (0.0, true));
    }

    #[test]
    fn the_watchdog_re_arms_only_for_input_the_hooks_could_have_seen() {
        let (silent, typing) = (WATCHDOG_SILENCE_MS, 0u32);
        // Plain dead hooks: input, no callbacks.
        assert!(hooks_look_dead(silent, typing, false, false, false));
        // Not silent long enough, or nobody is using the machine.
        assert!(!hooks_look_dead(silent - 1, typing, false, false, false));
        assert!(!hooks_look_dead(
            silent,
            WATCHDOG_INPUT_WINDOW_MS + 1,
            false,
            false,
            false
        ));
        // UIPI: an elevated foreground is invisible to a non-elevated Astur...
        assert!(!hooks_look_dead(silent, typing, true, false, false));
        // ...but not to an elevated one.
        assert!(hooks_look_dead(silent, typing, true, true, false));
        // The secure desktop is invisible to everyone.
        assert!(!hooks_look_dead(silent, typing, false, false, true));
        assert!(!hooks_look_dead(silent, typing, false, true, true));
    }

    // ---- icon cache (batch 14, LAUNCH-13) ----------------------------------------

    #[test]
    fn an_icon_is_keyed_by_source_size_and_stamp() {
        let mut c: IconCache<i64> = IconCache::new(None);
        assert_eq!(c.insert("app.lnk", 32, 7, 100, 0), None);
        assert_eq!(c.get("app.lnk", 32, 7), Some(100));
        // px is part of the key: a 150% monitor does not get the 100% bitmap.
        assert_eq!(c.get("app.lnk", 48, 7), None);
        // A changed source (new mtime) is a miss, not a stale hit.
        assert_eq!(c.get("app.lnk", 32, 8), None);
        // ...but the paint may draw the nearest size of the same version.
        c.insert("app.lnk", 40, 7, 101, 0);
        assert_eq!(c.nearest("app.lnk", 48, 7, |h| h > 1), Some(101));
        assert_eq!(c.nearest("app.lnk", 48, 8, |h| h > 1), None);
    }

    #[test]
    fn a_placeholder_is_replaced_and_a_raced_duplicate_comes_back_to_free() {
        let mut c: IconCache<i64> = IconCache::new(None);
        c.insert("x.exe", 20, 0, 0, 0); // queued placeholder
        assert_eq!(c.insert("x.exe", 20, 0, 55, 0), None);
        assert_eq!(c.get("x.exe", 20, 0), Some(55));
        // A second worker resolved the same key: the stored one wins.
        assert_eq!(c.insert("x.exe", 20, 0, 56, 0), Some(56));
        assert_eq!(c.get("x.exe", 20, 0), Some(55));
    }

    #[test]
    fn the_lifetime_cache_never_deletes() {
        let mut c: IconCache<i64> = IconCache::new(None);
        for i in 0..100 {
            c.insert(&format!("app{i}"), 32, 0, i + 2, 0);
        }
        let mut deleted = Vec::new();
        c.evict(|_| false, |h| deleted.push(h));
        assert!(
            deleted.is_empty(),
            "app and bar icons are never LRU-evicted (only retain_live drops them)"
        );
        assert!(!c.over_cap());
    }

    #[test]
    fn retain_live_frees_dead_sizes_and_stamps_once_and_keeps_the_rest() {
        let mut c: IconCache<i64> = IconCache::new(None);
        c.insert("a.lnk", 32, 7, 10, 0);
        c.insert("a.lnk", 48, 7, 11, 0); // a size no monitor uses now
        c.insert("a.lnk", 32, 6, 12, 0); // superseded stamp
        c.insert("b.exe", 32, 0, 13, 0);
        let mut dead = Vec::new();
        c.retain_live(
            |src, px, stamp| px == 32 && (stamp == 0 || (src, stamp) == ("a.lnk", 7)),
            |h| dead.push(h),
        );
        dead.sort();
        assert_eq!(dead, vec![11, 12]);
        assert_eq!(c.get("a.lnk", 32, 7), Some(10));
        assert_eq!(c.get("b.exe", 32, 0), Some(13));
        assert_eq!(c.get("a.lnk", 48, 7), None);
        // The count follows, so a capped cache's over_cap stays true to it.
        let mut again = Vec::new();
        c.retain_live(|_, _, _| false, |h| again.push(h));
        again.sort();
        assert_eq!(again, vec![10, 13]);
        assert_eq!(c.len, 0);
        assert!(c.map.is_empty());
    }

    #[test]
    fn the_file_lru_frees_each_evicted_icon_once_and_never_a_listed_one() {
        let mut c: IconCache<i64> = IconCache::new(Some(3));
        for i in 0..6 {
            c.insert(&format!("f{i}"), 32, 0, 10 + i, 0);
        }
        // f0 is oldest but on screen; f4 was just drawn.
        c.get("f4", 32, 0);
        let mut deleted = Vec::new();
        c.evict(|src| src == "f0", |h| deleted.push(h));
        deleted.sort();
        // Three go (6 -> cap 3): the oldest unlisted ones, f1 f2 f3.
        assert_eq!(deleted, vec![11, 12, 13]);
        assert_eq!(c.get("f0", 32, 0), Some(10));
        assert_eq!(c.get("f4", 32, 0), Some(14));
        assert_eq!(c.get("f1", 32, 0), None);
        // Under cap now: a second pass frees nothing more.
        let mut again = Vec::new();
        c.evict(|_| false, |h| again.push(h));
        assert!(again.is_empty());
        // Every row listed: over cap, but nothing may go.
        for i in 6..9 {
            c.insert(&format!("f{i}"), 32, 0, 10 + i, 0);
        }
        let mut none = Vec::new();
        c.evict(|_| true, |h| none.push(h));
        assert!(none.is_empty());
        assert!(c.over_cap());
    }

    // ---- startup bar seed (batch 15, BAR-23) --------------------------------------

    #[test]
    fn the_startup_bar_seed_is_themed_and_carries_no_monitors() {
        let mut cfg = Config::defaults();
        cfg.start_tiled = false;
        let seed = bar_data_from(&cfg, true, cfg.start_tiled, Vec::new());
        assert!(!seed.tiling, "tiling follows start_tiled");
        assert!(
            seed.mons.is_empty(),
            "no pills until the first manager update"
        );
        assert_eq!(
            (seed.bg, seed.fg, seed.accent, seed.inactive),
            (
                config::BAR_LIGHT[0],
                config::BAR_LIGHT[1],
                config::BAR_LIGHT[2],
                config::BAR_LIGHT[3]
            )
        );
        assert!(seed.left == zone_widgets(&cfg.bar_left, &cfg));
        // An explicit colour still wins over the theme preset.
        cfg.bar_bg = Some(0x0012_3456);
        assert_eq!(bar_data_from(&cfg, true, true, Vec::new()).bg, 0x0012_3456);
    }

    // ---- bar palettes, styles and the AA shape helper (bar.md phases 0-1) ----

    #[test]
    fn a_default_or_legacy_config_paints_the_bar_it_always_did() {
        // Fresh templates, a file without the new keys, and a pre-theme file
        // spelling the old defaults (read as auto): the old colours, the
        // active label in the bar bg, a square box, a strip, no outline.
        let legacy = "bar_bg = #1A1B26\nbar_fg = #C0CAF5\nbar_accent = #66AAFF\n";
        for cfg in [
            config::default_config(),
            Config::defaults(),
            config::parse_pair(legacy, ""),
        ] {
            for (light, old) in [(false, config::BAR_DARK), (true, config::BAR_LIGHT)] {
                let d = bar_data_from(&cfg, light, true, Vec::new());
                assert_eq!([d.bg, d.fg, d.accent, d.inactive], old);
                assert_eq!(d.style.accent_fg, d.bg);
                assert_eq!((d.style.ws, d.style.shape), (WsStyle::Box, BarShape::Strip));
                assert_eq!(d.style.border_w, 0);
                assert_eq!(bar_colors(&cfg, light), (old[0], old[1], old[2], old[3]));
            }
        }
        // `floating = true` alone still floats the bar.
        let cfg = config::parse_pair("", "floating = true");
        let d = bar_data_from(&cfg, false, true, Vec::new());
        assert_eq!(d.style.shape, BarShape::Floating);
        // A pinned bg is still the text on the accent, whatever the palette.
        let cfg = config::parse_pair("", "palette = nord\nbg = #102030");
        let d = bar_data_from(&cfg, false, true, Vec::new());
        assert_eq!(d.style.accent_fg, d.bg);
    }

    #[test]
    fn the_system_palette_takes_the_windows_accent_unless_pinned() {
        let cfg = config::parse_pair("", "palette = system");
        let base = cfg.bar_roles(false);
        let yellow = 0x0000_B9FF; // #FFB900 as a COLORREF
        let r = system_roles(&cfg, base, yellow);
        assert_eq!(r.accent, yellow);
        assert_eq!(r.accent_fg, 0, "black on a light accent");
        let navy = 0x0080_0000; // #000080
        assert_eq!(system_roles(&cfg, base, navy).accent_fg, 0x00FF_FFFF);
        // Unknown accent, another palette, or pinned keys: left alone.
        assert_eq!(system_roles(&cfg, base, NO_ACCENT), base);
        let classic = Config::defaults();
        let cb = classic.bar_roles(false);
        assert_eq!(system_roles(&classic, cb, yellow), cb);
        let pinned = config::parse_pair(
            "",
            "palette = system\naccent = #123456\naccent_fg = #010101",
        );
        let pb = pinned.bar_roles(false);
        assert_eq!(system_roles(&pinned, pb, yellow), pb);
    }

    #[test]
    fn the_settings_window_floats_by_default() {
        assert!(floats_by_default(
            r"C:\Program Files\Astur\astur-settings.exe"
        ));
        assert!(floats_by_default("ASTUR-SETTINGS.EXE"));
        assert!(!floats_by_default(r"C:\Astur\astur.exe"));
        assert!(!floats_by_default(r"C:\x\not-astur-settings.exe"));
    }

    #[test]
    fn pills_pad_widgets_but_not_the_space_between_them() {
        assert_eq!(pill_pad(BarShape::Pills, BarWidget::Clock, 7), 7);
        assert_eq!(pill_pad(BarShape::Pills, BarWidget::Separator, 7), 0);
        assert_eq!(pill_pad(BarShape::Pills, BarWidget::Spacer, 7), 0);
        assert_eq!(pill_pad(BarShape::Islands, BarWidget::Clock, 7), 0);
        assert_eq!(pill_pad(BarShape::Strip, BarWidget::Workspaces, 7), 0);
    }

    #[test]
    fn bar_widgets_follow_the_config_list_order() {
        // `wgt as usize` indexes config::BAR_WIDGETS (click actions, fills).
        let mut cfg = Config::defaults();
        cfg.bar_show_apps = true;
        cfg.bar_show_net = true;
        cfg.bar_show_date = true;
        cfg.bar_show_media = true;
        let names: Vec<String> = config::BAR_WIDGETS.iter().map(|s| s.to_string()).collect();
        let all = zone_widgets(&names, &cfg);
        assert_eq!((all.len(), names.len()), (WIDGETS_N, WIDGETS_N));
        for (i, w) in all.iter().enumerate() {
            assert_eq!(*w as usize, i, "{w:?} is {}", config::BAR_WIDGETS[i]);
        }
    }

    #[test]
    fn click_ranges_meet_between_widgets_and_hover_skips_the_active_mark() {
        let data = bar_data_from(&Config::defaults(), false, true, Vec::new());
        let item = |wgt, x, w| BarItem {
            wgt,
            x,
            w,
            text: None,
            glyph: None,
            fill: None,
            marks: Vec::new(),
            zone: 2,
        };
        let ws = BarItem {
            marks: vec![30, 30],
            ..item(BarWidget::Workspaces, 5, 60)
        };
        let right = [
            item(BarWidget::Separator, 80, 1),
            item(BarWidget::Cpu, 100, 40),
            item(BarWidget::Clock, 156, 50),
            item(BarWidget::Title, 230, 50),
        ];
        let lay = bar_hits([&[ws], &[], &right], &data, None, 16, 0, 6);
        assert_eq!(lay.pills, [(5, 35), (35, 65)]);
        // No click: no range (the separator; the title by default).
        assert_eq!(lay.hits.len(), 2);
        let (cpu, clock) = (lay.hits[0], lay.hits[1]);
        assert_eq!((cpu.x0, cpu.x1, cpu.vis), (92, 148, (94, 146)));
        assert_eq!(clock.x0, cpu.x1, "neighbours meet halfway across the gap");
        assert_eq!(cpu.acts[0], action_index("task_manager"));
        assert_eq!(
            clock.acts[..2],
            [action_index("calendar"), action_index("datetime_settings")]
        );
        assert!(!lay.hover, "hover is off by default");
        assert_eq!(hover_target(&lay, 0, 10), None, "the active mark");
        assert_eq!(hover_target(&lay, 0, 40), Some((35, (38, 62), data.bg)));
        assert_eq!(hover_target(&lay, 0, 147).map(|t| t.0), Some(92));
        assert_eq!(hover_target(&lay, 0, 300), None);
    }

    #[test]
    fn marks_slide_between_spans_of_any_width() {
        let uniform = mark_spans(10, &[34; 5]);
        assert_eq!(uniform[2], (78, 112));
        // Uniform marks: exactly the old x + f * cell.
        for f in [0.0, 0.25, 1.5, 3.999, 4.0] {
            let (a, b) = pill_span(&uniform, f);
            assert!((a - (10.0 + f * 34.0)).abs() < 1e-9, "{f}");
            assert!((b - a - 34.0).abs() < 1e-9, "{f}");
        }
        // Different widths: each edge morphs between its neighbours.
        let spans = mark_spans(0, &[20, 60]);
        assert_eq!(pill_span(&spans, 0.5), (10.0, 50.0));
        assert_eq!(pill_span(&spans, 9.0), (20.0, 80.0), "clamped to the last");
        assert_eq!(pill_span(&[], 1.0), (0.0, 0.0));
    }

    #[test]
    fn convex_polygons_are_anti_aliased_and_clipped() {
        // A right-pointing arrow: its base on x = 2.5, its tip at (12, 5).
        let arrow = [(2.5, 0.0), (12.0, 5.0), (2.5, 10.0)];
        let mut px = vec![0u32; 20 * 10];
        aa_convex(&mut px, 20, &arrow, 0xFF_FFFF);
        let c = |x: usize, y: usize| (px[y * 20 + x] & 0xFF) as f32 / 255.0;
        assert_eq!(c(4, 5), 1.0, "inside");
        assert_eq!(c(15, 5), 0.0, "past the tip");
        assert_eq!(c(1, 5), 0.0, "before the base");
        assert!((c(2, 5) - 0.5).abs() < 0.01, "on the base: {}", c(2, 5));
        // Either winding draws the same pixels.
        let mut rev = vec![0u32; 20 * 10];
        let mut back = arrow;
        back.reverse();
        aa_convex(&mut rev, 20, &back, 0xFF_FFFF);
        assert_eq!(px, rev);
        // Off the buffer, degenerate or no buffer: no panic.
        let mut small = vec![0u32; 4];
        aa_convex(&mut small, 2, &[(-5.0, -5.0), (50.0, 1.0), (-5.0, 9.0)], 1);
        aa_convex(&mut small, 2, &[(0.0, 0.0), (1.0, 1.0)], 1);
        aa_convex(&mut small, 2, &[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)], 1);
        aa_convex(&mut [], 0, &arrow, 1);
    }

    #[test]
    fn the_logo_mask_scales_and_blends() {
        // 4x4 to 2x2: each output pixel the mean of its 2x2 block.
        let src = [255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 100, 0, 0, 100, 100];
        assert_eq!(scale_mask(&src, 4, 4, 2, 2), [255, 0, 0, 75]);
        assert_eq!(scale_mask(&src, 4, 4, 2, 1), [128, 38]);
        assert_eq!(scale_mask(&[9], 1, 1, 2, 2), [9; 4], "enlarged: nearest");
        assert_eq!(
            scale_mask(&[1, 2], 4, 4, 2, 2),
            [0; 4],
            "short source: blank"
        );
        let mut px = vec![0u32; 3 * 2];
        blend_mask(&mut px, 3, (2, 0), &[255, 128, 0, 255], (2, 2), 0x00FF_FFFF);
        assert_eq!(px, [0, 0, 0x00FF_FFFF, 0, 0, 0], "clipped at the edge");
        blend_mask(&mut px, 3, (0, 1), &[128], (1, 1), 0x00FF_FFFF);
        assert_eq!(px[3], 0x0080_8080);
        // The bird itself, trimmed to its wings: wider than tall, solid.
        let (alpha, w, h) = logo_alpha().expect("the tray PNG decodes");
        assert!(*w > *h && *h > 0 && alpha.len() == w * h);
        assert!(alpha.iter().any(|&a| a > 200));
        // Fitted to the bar, never enlarged.
        let (lw, lh) = logo_dims(36);
        assert!(lw <= *w as i32 && lh <= 18 && lw > lh, "{lw}x{lh}");
    }

    #[test]
    fn new_widget_values_format_for_the_bar() {
        assert_eq!(fmt_uptime(0), "0m");
        assert_eq!(fmt_uptime(42 * 60_000 + 59_999), "42m");
        assert_eq!(fmt_uptime((5 * 60 + 12) * 60_000), "5h 12m");
        assert_eq!(fmt_uptime(((3 * 24 + 4) * 60 + 30) * 60_000), "3d 4h");
        assert_eq!(first_line(b"  hello world \r\nsecond\n"), "hello world");
        assert_eq!(first_line(b""), "");
        assert_eq!(first_line(&[b'x'; 200]).len(), 80);
        // UTF-8 stays UTF-8; anything else is the console (OEM) code page.
        assert_eq!(
            decode_output("f\u{e9}vrier".as_bytes(), 850),
            "f\u{e9}vrier"
        );
        assert_eq!(
            decode_output(b"f\x82vrier 21\xF8C", 850),
            "f\u{e9}vrier 21\u{b0}C"
        );
        assert_eq!(
            chord_order(&[0x5B, 0x4E]),
            [(0x5B, false), (0x4E, false), (0x4E, true), (0x5B, true)]
        );
        assert_eq!(chord_order(&[0xB3]), [(0xB3, false), (0xB3, true)]);
    }

    #[test]
    fn hidden_bar_runs_no_widget_work() {
        let on = config::parse_pair("", "center = custom\ncustom_command = echo hi");
        assert!(bar_shows(&on, "custom"));
        assert!(!bar_shows(&on, "disk"), "not listed");
        let off = config::parse_pair("", "enabled = false\ncenter = custom");
        assert!(
            !bar_shows(&off, "custom"),
            "bar off: no hidden command runs"
        );
    }

    /// A bar release runs its action only after a press on the same bar with
    /// the same button: the release of a click whose press the hook ate (a
    /// popup dismissal) runs nothing.
    #[test]
    fn bar_release_needs_its_press() {
        assert!(!bar_release_pairs(7, 0), "eaten press: nothing to pair");
        BAR_PRESS.set(Some((7, 0)));
        assert!(bar_release_pairs(7, 0));
        assert!(!bar_release_pairs(7, 0), "one press, one action");
        BAR_PRESS.set(Some((7, 0)));
        assert!(!bar_release_pairs(7, 1), "other button");
        BAR_PRESS.set(Some((8, 0)));
        assert!(!bar_release_pairs(7, 0), "other bar");
    }

    /// A hotkey whose key-up the hook never saw (an elevated foreground took
    /// it) counts as held, so the elevated-foreground reset runs for it even
    /// with no reserved main key down; the reset re-arms it.
    #[test]
    fn a_hotkey_up_lost_to_an_elevated_window_is_reset() {
        assert!(!hotkey_held());
        PRESSED[0x33].store(true, Ordering::Relaxed);
        assert!(hotkey_held());
        unsafe { main_reset("test") };
        assert!(!hotkey_held());
    }

    /// next_layout on another screen's bar changes that screen's layout and
    /// leaves focused_mon (the screen hotkeys act on) where the focus is.
    #[test]
    fn bar_layout_click_keeps_the_focused_monitor() {
        let mut mgr = test_manager(2, 1);
        mgr.cfg
            .bar_clicks
            .push(("layout".into(), 0, "next_layout".into()));
        let wgt = config::BAR_WIDGETS
            .iter()
            .position(|w| *w == "layout")
            .unwrap() as u8;
        let next = config::layout_step(&[], &mgr.cfg.layout, "next").unwrap();
        let hmon = mgr.monitors[1].hmon;
        unsafe { run_bar_action(&mut mgr, hmon, wgt, 0, 0) };
        assert_eq!(mgr.active_layout(1), next);
        assert_eq!(mgr.active_layout(0), mgr.cfg.layout);
        assert_eq!(mgr.focused_mon, 0, "the focus never moved");
        unsafe { set_workspace_layout(&mut mgr, 1, "bogus") };
        unsafe { set_workspace_layout(&mut mgr, 9, "grid") };
        assert_eq!(mgr.active_layout(1), next);
    }

    /// #28: a layout switch changes the active workspace only; a hidden one
    /// keeps its workspace_layouts entry, a blank one its monitor's layout.
    /// A reload's clear (the WM drops every switch) restores the file.
    #[test]
    fn layout_switches_are_per_workspace() {
        let mut mgr = test_manager(1, 3);
        mgr.cfg.layout = "master".into();
        mgr.cfg.workspace_layouts = vec![String::new(), "scrolling".into()];
        assert_eq!(mgr.layout(0, 0), "master");
        assert_eq!(mgr.layout(0, 1), "scrolling");
        assert_eq!(mgr.layout(0, 2), "master");
        assert_eq!(mgr.layout(0, 9), "", "no such workspace");
        unsafe { set_workspace_layout(&mut mgr, 0, "grid") };
        unsafe { set_workspace_layout(&mut mgr, 0, "previous") };
        assert_eq!(
            mgr.layout(0, 0),
            config::layout_step(&[], "grid", "previous").unwrap()
        );
        assert_eq!(mgr.layout(0, 1), "scrolling", "hidden: untouched");
        mgr.monitors[0].active = 1;
        unsafe { set_workspace_layout(&mut mgr, 0, "next") };
        assert_eq!(
            mgr.active_layout(0),
            config::layout_step(&[], "scrolling", "next").unwrap()
        );
        for ws in &mut mgr.monitors[0].workspaces {
            ws.layout = None;
        }
        assert_eq!(mgr.layout(0, 1), "scrolling");
        // The two appended layouts (#27, #28), then the wrap both ways.
        unsafe { set_workspace_layout(&mut mgr, 0, "scrolling_vertical") };
        for want in ["mosaic", "floating", "dwindle"] {
            unsafe { process(&mut mgr, Cmd::CycleLayout(1)) };
            assert_eq!(mgr.active_layout(0), want);
        }
        unsafe { process(&mut mgr, Cmd::CycleLayout(-1)) };
        assert_eq!(mgr.active_layout(0), "floating");
        // layout_cycle: the keys follow the list, from outside it too.
        mgr.cfg.layout_cycle = vec!["mosaic".into(), "grid".into()];
        for want in ["mosaic", "grid", "mosaic"] {
            unsafe { process(&mut mgr, Cmd::CycleLayout(1)) };
            assert_eq!(mgr.active_layout(0), want);
        }
        unsafe { process(&mut mgr, Cmd::CycleLayout(-1)) };
        assert_eq!(mgr.active_layout(0), "grid");
    }

    /// #27: a mosaic drop takes the slot nearest the dropped window's centre
    /// (not only a window under the cursor: wallpaper used to send it home),
    /// home stays home, and Alt+M aims at the middle. Model only; hidden,
    /// never-shown windows of our own.
    #[test]
    fn a_mosaic_drop_takes_the_nearest_slot() {
        let real = || unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap()
            .0 as isize
        };
        let (a, b, c) = (real(), real(), real());
        let mut mgr = test_manager(1, 1);
        mgr.monitors[0].workspaces[0].windows = vec![a, b, c];
        mgr.monitors[0].workspaces[0].layout = Some("mosaic");
        mgr.natural.insert(a, (1200, 800));
        mgr.natural.insert(b, (500, 400));
        mgr.natural.insert(c, (500, 400));
        let slot = |mgr: &Manager, h: isize| {
            let v = unsafe { workspace_layout(mgr, 0, 0) };
            let r = v.iter().find(|(w, _)| *w == h).unwrap().1;
            (r.left + r.right, r.top + r.bottom)
        };
        let home = slot(&mgr, a);
        assert_eq!(unsafe { mosaic_target(&mgr, 0, a, home) }, None);
        // Dropped far right, on wallpaper: it swaps there, no slide back.
        let (area, outer) = mgr.monitors[0].tile_area();
        let right = (2 * (area.right - outer), home.1);
        let t = unsafe { mosaic_target(&mgr, 0, a, right) }.expect("a slot on the right");
        swap_windows(&mut mgr.monitors[0].workspaces[0].windows, a, t);
        assert!(slot(&mgr, a).0 > home.0);
        assert_model_sound(&mgr, &[a, b, c]);
        // Alt+M's aim: the middle never ends further from the centre.
        let mid = (area.left + area.right, area.top + area.bottom);
        let dist = |p: (i32, i32)| ((p.0 - mid.0) as i64).pow(2) + ((p.1 - mid.1) as i64).pow(2);
        let before = dist(slot(&mgr, a));
        if let Some(t) = unsafe { mosaic_target(&mgr, 0, a, mid) } {
            swap_windows(&mut mgr.monitors[0].workspaces[0].windows, a, t);
        }
        assert!(dist(slot(&mgr, a)) <= before);
        assert_model_sound(&mgr, &[a, b, c]);
    }

    /// Review 4: a native title-bar move on mosaic keeps the natural size of
    /// a window that does not show at its slot size (an app that refuses its
    /// slot): it goes by its own start size. With none noted, by the slot.
    #[test]
    fn a_native_mosaic_move_goes_by_its_start_size() {
        let (slot, app) = ((600, 450), (800, 600));
        assert!(!mosaic_drop_resized(Some(app), (801, 600), slot, app));
        assert!(mosaic_drop_resized(Some(app), (900, 600), slot, app));
        assert!(mosaic_drop_resized(None, app, slot, app));
        unsafe {
            let w = test_window(100, 100);
            let h = w.0 as isize;
            let mut m = test_manager(1, 1);
            m.monitors[0].hmon = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST).0 as isize;
            m.monitors[0].workspaces[0].layout = Some("mosaic");
            add(&mut m, 0, 0, h, false);
            // No start noted: 100x100 in a far larger slot reads as a resize.
            m.natural.insert(h, (1200, 800));
            process(&mut m, Cmd::DragResized(h, None));
            assert_ne!(m.natural[&h], (1200, 800));
            // Its start size noted: the same size at release is a move.
            m.natural.insert(h, (1200, 800));
            native_drag_start(h);
            process(&mut m, Cmd::DragResized(h, None));
            assert_eq!(m.natural[&h], (1200, 800));
            assert_ne!(NATIVE_DRAG_FROM.load(Ordering::Relaxed), h, "taken");
            // A drag that starts maximised notes nothing (Windows restores
            // it mid-drag): the slot comparison decides, as before.
            let style = GetWindowLongW(w, GWL_STYLE) as u32;
            SetWindowLongW(
                w,
                GWL_STYLE,
                (style | windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZE.0) as i32,
            );
            native_drag_start(h);
            assert_ne!(NATIVE_DRAG_FROM.load(Ordering::Relaxed), h, "maximised");
            last_sent_forget(h);
            let _ = DestroyWindow(w);
        }
    }

    /// #27: mosaic tiles each window at its natural size (half the inner
    /// box without one); #28: floating places nothing. Hidden, never-shown
    /// windows of our own: workspace_layout only, nothing is placed.
    #[test]
    fn mosaic_uses_natural_sizes_and_floating_places_nothing() {
        let real = || unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap()
            .0 as isize
        };
        let (a, b) = (real(), real());
        let mut mgr = test_manager(1, 1);
        mgr.monitors[0].workspaces[0].windows = vec![a, b];
        mgr.natural.insert(a, (800, 600));
        mgr.monitors[0].workspaces[0].layout = Some("mosaic");
        let (area, outer) = mgr.monitors[0].tile_area();
        let inner = mgr.cfg.inner_gap;
        let half = (
            (area.right - area.left - 2 * outer) / 2,
            (area.bottom - area.top - 2 * outer) / 2,
        );
        let want = mosaic_layout(area, &[(800, 600), half], outer, inner);
        assert_eq!(
            unsafe { workspace_layout(&mgr, 0, 0) },
            vec![(a, want[0]), (b, want[1])]
        );
        mgr.monitors[0].workspaces[0].layout = Some("floating");
        assert!(unsafe { workspace_layout(&mgr, 0, 0) }.is_empty());
        mgr.monitors[0].workspaces[0].layout = Some("dwindle");
        assert_eq!(unsafe { workspace_layout(&mgr, 0, 0) }.len(), 2);
        // A hide (close-to-tray) keeps the size; a destroy forgets it, so
        // a recycled HWND starts afresh. Tiling off: the retile places
        // nothing (no motion in a test).
        mgr.tiling = false;
        unsafe { untrack_window(&mut mgr, a) };
        assert!(mgr.natural.contains_key(&a));
        unsafe { process(&mut mgr, Cmd::Remove(a)) };
        assert!(!mgr.natural.contains_key(&a));
        // A stored size is capped like the layout's (0.8 of the inner box):
        // Alt+L held cannot bank invisible size (or overflow).
        unsafe { natural_store(&mut mgr, 0, b, (1_000_000, 500_000)) };
        let (bw, bh) = mgr.natural[&b];
        assert!(
            bw * 5 <= (area.right - area.left - 2 * outer) * 4 + 5
                && bh * 5 <= (area.bottom - area.top - 2 * outer) * 4 + 5
        );
        // Each axis on its own: dragging one edge past the cap does not
        // shrink the other, and it reads back unchanged (natural_px).
        unsafe { natural_store(&mut mgr, 0, b, (300, 500_000)) };
        let (pw, ph) = unsafe { natural_px(&mgr, 0, b) };
        assert!((pw - 300).abs() <= 1, "{pw}");
        assert!(
            (ph * 5 - (area.bottom - area.top - 2 * outer) * 4).abs() <= 10,
            "{ph}"
        );
        // Floating: a window showing on another monitor (the real one; the
        // test monitor's hmon is fake) is centred on its owner, size kept.
        mgr.monitors[0].workspaces[0].layout = Some("floating");
        unsafe { unpark_floating(&mgr, 0, 0) };
        let wa = mgr.monitors[0].work_area;
        let (x, y) = ((wa.left + wa.right) / 2 - 50, (wa.top + wa.bottom) / 2 - 50);
        assert_eq!(
            unsafe { window_rect_of(b) },
            RECT {
                left: x,
                top: y,
                right: x + 100,
                bottom: y + 100
            }
        );
        unsafe {
            let _ = DestroyWindow(hwnd_from(a));
            let _ = DestroyWindow(hwnd_from(b));
        }
    }

    /// The custom widget's timeout stops the program cmd started, not just
    /// cmd: the pipe closes (so the output is read, not abandoned) and no
    /// ping.exe is left behind. Also: a quoted program followed by a quoted
    /// argument survives cmd's quote handling (/S).
    #[test]
    fn custom_command_timeout_kills_the_whole_tree() {
        use std::time::Duration;
        let pings = || {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", "IMAGENAME eq PING.EXE", "/NH", "/FO", "CSV"])
                .output()
                .expect("tasklist runs");
            String::from_utf8_lossy(&out.stdout)
                .to_ascii_uppercase()
                .matches("\"PING.EXE\"")
                .count()
        };
        let before = pings();
        let t = Instant::now();
        let out = run_custom("ping -n 30 127.0.0.1", Duration::from_millis(500));
        assert!(
            out.is_some(),
            "the pipe closed: nothing in the tree holds it"
        );
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        let gone = (0..20).any(|_| {
            let n = pings();
            n <= before || {
                std::thread::sleep(Duration::from_millis(100));
                false
            }
        });
        assert!(gone, "ping.exe outlived the timeout");
        assert_eq!(
            run_custom(r#""cmd" /C "echo hi""#, Duration::from_secs(5)).as_deref(),
            Some("hi")
        );
    }

    /// A `w` x `h` black buffer with `aa_round_rect` drawn into it.
    fn aa(
        w: i32,
        h: i32,
        r: [f32; 4],
        rad: f32,
        fill: Option<u32>,
        border: Option<(u32, f32)>,
    ) -> Vec<u32> {
        let mut px = vec![0u32; (w * h) as usize];
        aa_round_rect(&mut px, w, r, rad, fill, border);
        px
    }

    /// Coverage of a white fill over black at one pixel (0..=1, blue byte).
    fn cov(px: &[u32], w: i32, x: i32, y: i32) -> f32 {
        (px[(y * w + x) as usize] & 0xFF) as f32 / 255.0
    }

    #[test]
    fn a_square_whole_pixel_rect_is_an_exact_fill() {
        // What `box` relies on to stay pixel-identical to the old FillRect.
        let px = aa(12, 12, [2.0, 3.0, 9.0, 8.0], 0.0, Some(0x00AB_CDEF), None);
        for y in 0..12 {
            for x in 0..12 {
                let inside = (2..9).contains(&x) && (3..8).contains(&y);
                let want = if inside { 0x00AB_CDEF } else { 0 };
                assert_eq!(px[(y * 12 + x) as usize], want, "({x}, {y})");
            }
        }
    }

    #[test]
    fn rounded_corners_fade_and_edges_stay_solid() {
        let px = aa(20, 10, [0.0, 0.0, 20.0, 10.0], 5.0, Some(0xFF_FFFF), None);
        assert_eq!(cov(&px, 20, 0, 0), 0.0, "the corner pixel is cut off");
        assert_eq!(cov(&px, 20, 10, 0), 1.0, "a straight top edge is solid");
        assert_eq!(cov(&px, 20, 10, 5), 1.0, "the inside is solid");
        let c = cov(&px, 20, 1, 1);
        assert!(c > 0.0 && c < 1.0, "the corner ring is anti-aliased: {c}");
        // Mirror-symmetric, left/right and top/bottom.
        for y in 0..10 {
            for x in 0..20 {
                let p = px[(y * 20 + x) as usize];
                assert_eq!(p, px[(y * 20 + 19 - x) as usize]);
                assert_eq!(p, px[((9 - y) * 20 + x) as usize]);
            }
        }
    }

    #[test]
    fn a_radius_past_half_the_height_is_a_capsule() {
        let capsule = aa(20, 10, [0.0, 0.0, 20.0, 10.0], 5.0, Some(0xFF_FFFF), None);
        let huge = aa(20, 10, [0.0, 0.0, 20.0, 10.0], 50.0, Some(0xFF_FFFF), None);
        assert_eq!(huge, capsule);
        // A tiny radius only shaves the corner pixel, a little.
        let tiny = aa(10, 10, [0.0, 0.0, 10.0, 10.0], 1.0, Some(0xFF_FFFF), None);
        let c = cov(&tiny, 10, 0, 0);
        assert!(c > 0.7 && c < 1.0, "{c}");
        assert_eq!(cov(&tiny, 10, 1, 0), 1.0);
    }

    #[test]
    fn fractional_edges_blend_by_coverage() {
        let px = aa(10, 4, [2.5, 0.0, 7.25, 4.0], 0.0, Some(0xFF_FFFF), None);
        assert_eq!(cov(&px, 10, 1, 2), 0.0);
        assert!((cov(&px, 10, 2, 2) - 0.5).abs() < 0.01);
        assert_eq!(cov(&px, 10, 4, 2), 1.0);
        assert!((cov(&px, 10, 7, 2) - 0.25).abs() < 0.01);
    }

    #[test]
    fn outlines_draw_a_ring_with_or_without_a_fill() {
        let ring = aa(
            10,
            10,
            [0.0, 0.0, 10.0, 10.0],
            0.0,
            None,
            Some((0xFF_FFFF, 1.0)),
        );
        assert_eq!(cov(&ring, 10, 0, 5), 1.0);
        assert_eq!(cov(&ring, 10, 9, 9), 1.0);
        assert_eq!(
            cov(&ring, 10, 1, 5),
            0.0,
            "an outline alone leaves the inside"
        );
        let both = aa(
            10,
            10,
            [0.0, 0.0, 10.0, 10.0],
            3.0,
            Some(0x0000_00FF),
            Some((0x00FF_0000, 2.0)),
        );
        assert_eq!(both[5 * 10], 0x00FF_0000, "the edge is the border colour");
        assert_eq!(both[5 * 10 + 5], 0x0000_00FF, "the inside is the fill");
        // A border wider than the shape is all border.
        let fat = aa(
            4,
            4,
            [0.0, 0.0, 4.0, 4.0],
            0.0,
            Some(0xFF),
            Some((0x00FF_0000, 9.0)),
        );
        assert!(fat.iter().all(|&p| p == 0x00FF_0000));
    }

    #[test]
    fn shapes_clip_to_the_buffer() {
        let px = aa(4, 4, [-10.0, -10.0, 40.0, 2.0], 3.0, Some(0xFF_FFFF), None);
        assert_eq!(cov(&px, 4, 0, 0), 1.0);
        assert_eq!(cov(&px, 4, 0, 3), 0.0);
        // Empty or inverted rects, or no buffer, draw nothing.
        let inverted = aa(4, 4, [3.0, 0.0, 1.0, 4.0], 0.0, Some(1), None);
        assert!(inverted.iter().all(|&p| p == 0));
        let mut none: Vec<u32> = Vec::new();
        aa_round_rect(&mut none, 0, [0.0, 0.0, 1.0, 1.0], 0.0, Some(1), None);
    }

    /// A look check for a human, not a unit test: renders the bar offscreen
    /// (no window) in a row per style / palette / shape and writes a BMP to
    /// $ASTUR_BAR_RENDER. Run alone, it sets the bar statics:
    /// `cargo test -p astur render_bar_gallery -- --ignored`.
    #[test]
    #[ignore]
    fn render_bar_gallery() {
        let Ok(out) = std::env::var("ASTUR_BAR_RENDER") else {
            return;
        };
        // (navbar text, light theme, low battery off mains + muted, what
        // the pointer is over: 0 nothing, 1 the clock, 2 the first mark).
        let row = |conf: &str, light: bool, alert: bool| (conf.to_string(), light, alert, 0u8);
        let mut rows: Vec<(String, bool, bool, u8)> = vec![
            row("", false, false),
            row("workspace_style = underline", false, false),
            row(
                "palette = rosepine\nshape = islands\nborder_width = 1",
                false,
                false,
            ),
        ];
        let text = |p: &config::BarPreset| -> String {
            p.pairs
                .iter()
                .map(|(k, v)| format!("{k} = {v}\n"))
                .collect()
        };
        let preset = |name: &str| config::BAR_PRESETS.iter().find(|q| q.name == name).unwrap();
        for light in [false, true] {
            rows.extend(
                config::BAR_PRESETS
                    .iter()
                    .map(|p| (text(p), light, false, 0)),
            );
        }
        for p in ["pills", "islands", "classic"] {
            rows.push((text(preset(p)), false, true, 0));
        }
        // Pill text per fill: the palettes whose one accent_fg was unreadable.
        for (pal, light, alert) in [
            ("nord", true, true),
            ("mono", true, true),
            ("mono", false, false),
        ] {
            rows.push((
                format!("{}palette = {pal}\n", text(preset("pills"))),
                light,
                alert,
                0,
            ));
        }
        // The newer options, one look each.
        let retro = text(preset("retro"));
        let mac = text(preset("menubar"));
        rows.extend([
            (format!("{retro}separator_style = dot\n"), false, false, 0),
            (
                format!("{retro}separator_style = powerline\n"),
                false,
                false,
                0,
            ),
            (mac.clone(), false, false, 1),
            (mac.clone(), true, false, 2),
            (text(preset("powerline")), true, true, 0),
            (
                "workspace_apps = true\nworkspace_style = pill\nhover = true".into(),
                false,
                false,
                2,
            ),
            (
                "workspace_label = name\nleft = workspaces\nright = clock".into(),
                false,
                false,
                0,
            ),
            (
                "workspace_label = icon_name\nworkspace_apps = true".into(),
                true,
                false,
                0,
            ),
            (
                "icon_mode = glyph\nleft = workspaces media_controls\ncenter = custom\n\
                 right = keyboard disk uptime clock\ncustom_format = Hello {output}\n\
                 clock_format = HH:mm:ss\ndate_format = dddd d MMMM"
                    .into(),
                false,
                false,
                0,
            ),
            (
                format!(
                    "{}icon_mode = glyph_only\nright = net volume battery disk date clock\n",
                    mac
                ),
                false,
                true,
                0,
            ),
        ]);
        let (dpi, w) = (144u32, 1700i32);
        BAR_PAINT_DPI.store(dpi, Ordering::Relaxed);
        for (stat, v) in [
            (&STAT_CPU, 12),
            (&STAT_MEM, 48),
            (&STAT_VOL, 30),
            (&STAT_NET_D, 123_456),
            (&STAT_NET_U, 2_345),
        ] {
            stat.store(v, Ordering::Relaxed);
        }
        STAT_NET_WIFI.store(true, Ordering::Relaxed);
        STAT_DISK_FREE.store(212 << 30, Ordering::Relaxed);
        STAT_DISK_TOTAL.store(476 << 30, Ordering::Relaxed);
        *CUSTOM_TEXT.lock().unwrap() = "world".into();
        let mon = MonBar {
            hmon: 1,
            slots: (0..8).collect(),
            labels: (1..=8).map(|i| i.to_string()).collect(),
            active: 2,
            occupied: 0b1000_1011,
            title: "Astur - bar preview".into(),
            apps: (1..=3)
                .map(|i| BarApp {
                    hwnd: i,
                    icon: 0,
                    label: format!("App {i}"),
                })
                .collect(),
            layout: "dwindle".into(),
            ws_icons: Vec::new(),
        };
        let mut img: Vec<u32> = Vec::new();
        let mut row_h = 0;
        unsafe {
            let screen = GetDC(None);
            for (conf, light, alert, hover) in &rows {
                STAT_BAT.store(if *alert { 9 } else { 87 }, Ordering::Relaxed);
                STAT_BAT_AC.store(false, Ordering::Relaxed);
                STAT_MUTE.store(*alert, Ordering::Relaxed);
                let cfg = config::parse_pair("", conf);
                apply_bar_statics(&cfg);
                bar_fonts_clear();
                // What update_bar would make of this config: labels by
                // `workspace_label` once it is set (the old rows keep their
                // numbers), the app's name for `{app}`, placeholder icons.
                let mut m = mon.clone();
                if cfg.bar_workspace_label != "auto" {
                    m.labels = (0..8)
                        .map(|i| {
                            let at = |v: &[String]| v.get(i).cloned().unwrap_or_default();
                            let icons = ["W", "C", "", "F"].map(String::from);
                            config::workspace_label(
                                &cfg.bar_workspace_label,
                                i + 1,
                                &at(&cfg.workspace_names),
                                &at(&icons),
                            )
                        })
                        .collect();
                }
                if cfg.bar_workspace_apps {
                    m.ws_icons = (0..8)
                        .map(|i| vec![0; (m.occupied >> i & 1) as usize * (1 + i % 3)])
                        .collect();
                }
                if cfg.bar_title_format == "{app}" {
                    m.title = "Astur".into();
                }
                let data = bar_data_from(&cfg, *light, true, vec![m]);
                row_h = dpi_px(cfg.bar_height, dpi);
                let dib = new_bar_dib(screen, w, row_h).expect("DIB");
                let cv = BarCanvas {
                    hdc: HDC(dib.dc as *mut c_void),
                    bits: dib.bits as *mut u32,
                    w,
                    h: row_h,
                };
                // Where the pointer is: found in a first, plain render.
                let lay = render_bar(&cv, &data, 1, dpi, 0, None);
                let clock = BarWidget::Clock as u8;
                let pointer = match hover {
                    1 => lay.hits.iter().find(|t| t.wgt == clock).map(|t| t.x0 + 4),
                    2 => lay.pills.first().map(|p| p.0 + 4),
                    _ => None,
                };
                // Median of 21 renders: an offscreen cost (no BitBlt to a window).
                let mut us: Vec<u32> = (0..21)
                    .map(|_| {
                        let t = Instant::now();
                        render_bar(&cv, &data, 1, dpi, 0, pointer);
                        let _ = GdiFlush();
                        t.elapsed().as_micros() as u32
                    })
                    .collect();
                let name = conf.lines().take(2).collect::<Vec<_>>().join(" ");
                eprintln!(
                    "render_bar us p50/max={:?} {name} light={light}",
                    p50_max(&mut us)
                );
                let _ = GdiFlush();
                img.extend_from_slice(std::slice::from_raw_parts(cv.bits, (w * row_h) as usize));
                // 4 px of grey between rows.
                img.extend(std::iter::repeat_n(0x0080_8080, (w * 4) as usize));
                SelectObject(cv.hdc, HGDIOBJ(dib.old as *mut c_void));
                let _ = DeleteObject(HGDIOBJ(dib.bmp as *mut c_void));
                let _ = DeleteDC(cv.hdc);
            }
            let _ = ReleaseDC(None, screen);
            bar_fonts_clear();
        }
        assert!(row_h > 0);
        let h = (img.len() / w as usize) as i32;
        let mut bmp: Vec<u8> = Vec::new();
        let size = 54 + img.len() as u32 * 4;
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&size.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&w.to_le_bytes());
        bmp.extend_from_slice(&(-h).to_le_bytes()); // top-down
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 24]);
        for p in img {
            bmp.extend_from_slice(&(p | 0xFF00_0000).to_le_bytes());
        }
        std::fs::write(out, bmp).unwrap();
    }

    #[test]
    fn the_flat_filled_middle_matches_the_distance_everywhere() {
        // The span shortcut must change nothing: every pixel it fills flat
        // has coverage 1 by the distance too. Fractional rects, radii from 0
        // to a capsule, with and without an outline; the 3 px one leaves
        // several band rows with no inner coverage, which are flat-filled
        // with the border colour.
        let rects = [
            [0.0, 0.0, 30.0, 12.0],
            [1.3, 0.6, 27.8, 11.2],
            [-4.5, 2.25, 40.0, 9.75],
        ];
        for r in rects {
            for rad in [0.0, 0.7, 3.0, 5.5, 99.0] {
                for border in [
                    None,
                    Some((0x00FF_0000, 1.0)),
                    Some((0x00FF_0000, 2.5)),
                    Some((0x00FF_0000, 3.0)),
                ] {
                    for fill in [Some(0x0000_FF00), None] {
                        let got = aa(32, 12, r, rad, fill, border);
                        let mut want = vec![0u32; 32 * 12];
                        let rad = rad.clamp(0.0, (r[2] - r[0]).min(r[3] - r[1]) / 2.0);
                        let bw = border.map_or(0.0, |(_, bw)| bw);
                        let inner = [r[0] + bw, r[1] + bw, r[2] - bw, r[3] - bw];
                        let irad = (rad - bw)
                            .clamp(0.0, (inner[2] - inner[0]).min(inner[3] - inner[1]) / 2.0);
                        for y in 0..12 {
                            for x in 0..32 {
                                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                                let c =
                                    |r, rad| (0.5 - round_rect_sd(cx, cy, r, rad)).clamp(0.0, 1.0);
                                let (outer, inside) = (c(r, rad), c(inner, irad));
                                let p = &mut want[y * 32 + x];
                                match (fill, border) {
                                    (Some(f), Some((b, _))) => {
                                        *p = blend_px(blend_px(*p, b, outer), f, inside)
                                    }
                                    (None, Some((b, _))) => *p = blend_px(*p, b, outer - inside),
                                    (Some(f), None) => *p = blend_px(*p, f, outer),
                                    (None, None) => {}
                                }
                            }
                        }
                        assert_eq!(got, want, "{r:?} r={rad} {border:?} {fill:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn stat_glyphs_follow_level_and_state() {
        let g = |w, fluent, bat, ac, vol, mute, wifi| {
            stat_glyph(w, fluent, bat, ac, vol, mute, wifi).map(|c| c as u32)
        };
        let bat = |pct, ac| g(BarWidget::Battery, true, pct, ac, 0, false, false);
        // Battery0..9 by the nearest tenth, Battery10 out of sequence.
        for (pct, cp) in [(0, 0xE850), (4, 0xE850), (5, 0xE851), (87, 0xE859)] {
            assert_eq!(bat(pct, false), Some(cp), "{pct}%");
        }
        assert_eq!(bat(95, false), Some(0xE83F));
        assert_eq!(bat(100, false), Some(0xE83F));
        // On mains: BatteryCharging0..8, 9 and 10 out of sequence.
        assert_eq!(bat(50, true), Some(0xE85F));
        assert_eq!(bat(80, true), Some(0xE862));
        assert_eq!(bat(90, true), Some(0xE83E));
        assert_eq!(bat(100, true), Some(0xEA93));
        let vol = |v, mute| g(BarWidget::Volume, false, 0, false, v, mute, false);
        assert_eq!(vol(30, true), Some(0xE74F), "mute wins");
        for (v, cp) in [
            (0, 0xE992),
            (1, 0xE993),
            (33, 0xE993),
            (50, 0xE994),
            (100, 0xE995),
        ] {
            assert_eq!(vol(v, false), Some(cp), "{v}%");
        }
        assert_eq!(
            g(BarWidget::Net, false, 0, false, 0, false, true),
            Some(0xE701)
        );
        assert_eq!(
            g(BarWidget::Net, false, 0, false, 0, false, false),
            Some(0xE839)
        );
        // CPU and RAM exist in Segoe Fluent Icons only.
        assert_eq!(
            g(BarWidget::Cpu, true, 0, false, 0, false, false),
            Some(0xEEA1)
        );
        assert_eq!(
            g(BarWidget::Mem, true, 0, false, 0, false, false),
            Some(0xEEA0)
        );
        assert_eq!(g(BarWidget::Cpu, false, 0, false, 0, false, false), None);
        assert_eq!(g(BarWidget::Mem, false, 0, false, 0, false, false), None);
        assert_eq!(g(BarWidget::Clock, true, 0, false, 0, false, false), None);
    }

    /// Every codepoint stat_glyph can return, per font, and the music
    /// buttons'.
    fn all_stat_glyphs(fluent: bool) -> Vec<u16> {
        let mut v: Vec<u16> = MEDIA_GLYPHS.iter().map(|&c| c as u16).collect();
        for wgt in [
            BarWidget::Cpu,
            BarWidget::Mem,
            BarWidget::Net,
            BarWidget::Volume,
            BarWidget::Battery,
            BarWidget::Disk,
            BarWidget::Keyboard,
            BarWidget::Uptime,
        ] {
            for (level, ac, mute, wifi) in [(0, false, false, false), (100, true, true, true)] {
                for pct in (0..=100).step_by(5) {
                    let pct = if level == 0 { pct } else { 100 - pct };
                    if let Some(c) = stat_glyph(wgt, fluent, pct, ac, pct, mute, wifi) {
                        v.push(c as u16);
                    }
                }
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    #[test]
    fn the_installed_icon_fonts_have_every_glyph_used() {
        // The codepoints come from the Learn tables; this checks them against
        // the real fonts on this machine. MDL2 ships with Windows 10 and 11;
        // Segoe Fluent Icons is checked only where it is installed.
        use windows::Win32::Graphics::Gdi::GetGlyphIndicesW;
        const GGI_MARK_NONEXISTING_GLYPHS: u32 = 1;
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(screen);
            let mut faces = vec![("Segoe MDL2 Assets", false)];
            if icon_face_is_fluent() {
                faces.push(("Segoe Fluent Icons", true));
            }
            for (face, fluent) in faces {
                assert!(font_installed(face), "{face}");
                let mut name: Vec<u16> = face.encode_utf16().chain([0]).collect();
                let font = CreateFontW(
                    -16,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    0,
                    0,
                    0,
                    0,
                    PCWSTR(name.as_mut_ptr()),
                );
                let old = SelectObject(dc, HGDIOBJ(font.0));
                let cps = all_stat_glyphs(fluent);
                let mut idx = vec![0u16; cps.len()];
                let mut text = cps.clone();
                text.push(0);
                GetGlyphIndicesW(
                    dc,
                    PCWSTR(text.as_ptr()),
                    cps.len() as i32,
                    idx.as_mut_ptr(),
                    GGI_MARK_NONEXISTING_GLYPHS,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(font.0));
                for (cp, gi) in cps.iter().zip(&idx) {
                    assert_ne!(*gi, 0xFFFF, "{face} has no U+{cp:04X}");
                }
            }
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        }
        assert!(!unsafe { font_installed("Astur No Such Font Family") });
    }

    #[test]
    fn widget_colors_fill_only_pills_and_text_suits_the_fill() {
        let preset = |name: &str| -> Config {
            let p = config::BAR_PRESETS.iter().find(|p| p.name == name).unwrap();
            let text: String = p
                .pairs
                .iter()
                .map(|(k, v)| format!("{k} = {v}\n"))
                .collect();
            config::parse_pair("", &text)
        };
        let pills = preset("pills");
        let r = pills.bar_roles(false);
        let st = bar_style(&pills, &r);
        assert_eq!(
            st.fills[BarWidget::Cpu as usize],
            Some(r.swatches[1]),
            "orange"
        );
        assert_eq!(st.fills[BarWidget::Title as usize], None, "surface");
        assert_eq!(st.alert, r.swatches[0]);
        // Not a pills bar: no per-widget colours, whatever the key says.
        let mut islands = preset("islands");
        islands.bar_widget_colors = pills.bar_widget_colors.clone();
        assert!(bar_style(&islands, &r).fills.iter().all(Option::is_none));
        // A switched-off widget needs no colour.
        let mut off = pills.clone();
        off.bar_show_cpu = false;
        assert_eq!(bar_style(&off, &r).fills[BarWidget::Cpu as usize], None);

        let data = bar_data_from(&pills, false, true, Vec::new());
        let item = |fill, tone| BarItem {
            wgt: BarWidget::Cpu,
            x: 0,
            w: 1,
            text: Some((String::new(), tone)),
            glyph: None,
            fill,
            marks: Vec::new(),
            zone: 0,
        };
        assert_eq!(item(None, Tone::Normal).color(&data), data.fg);
        assert_eq!(item(None, Tone::Dim).color(&data), data.inactive);
        assert_eq!(item(None, Tone::Alert).color(&data), data.style.alert);
        // Text on a fill is black or white to suit that fill: Nord light's
        // accent_fg (#ECEFF4) on its yellow was 1.4:1. A pinned accent_fg wins.
        let mut nord = pills.clone();
        nord.bar_palette = "nord".into();
        let data = bar_data_from(&nord, true, true, Vec::new());
        let yellow = nord.bar_widget_fill("mem", &nord.bar_roles(true));
        assert_eq!(yellow, Some(0x008B_CBEB), "#EBCB8B");
        assert_eq!(item(yellow, Tone::Normal).color(&data), 0, "black");
        let navy = Some(0x0080_0000);
        assert_eq!(item(navy, Tone::Normal).color(&data), 0x00FF_FFFF);
        nord.bar_accent_fg = Some(0x0012_3456);
        let data = bar_data_from(&nord, true, true, Vec::new());
        assert_eq!(item(yellow, Tone::Alert).color(&data), 0x0012_3456);
    }

    #[test]
    fn colorrefs_become_dib_pixels() {
        assert_eq!(px_color(0x0012_3456), 0x0056_3412);
        assert_eq!(blend_px(0, 0x00FF_FFFF, 0.5), 0x0080_8080);
        assert_eq!(blend_px(0x0010_2030, 0x00FF_FFFF, 0.0), 0x0010_2030);
    }

    // ---- per-monitor layout + skip-unchanged placement (scrolling slice 3) ----

    #[test]
    fn layouts_resolve_per_monitor_and_survive_a_display_change() {
        let mut mgr = test_manager(3, 1);
        mgr.cfg.layout = "master".into();
        mgr.cfg.monitor_layouts = vec!["scrolling".into(), String::new()];
        let layouts = |m: &Manager| {
            (0..m.monitors.len())
                .map(|i| m.active_layout(i).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(layouts(&mgr), ["scrolling", "master", "master"]);
        // A display change: a new monitor appears leftmost. Config-derived
        // layouts follow position, so the old monitor 1 picks up monitor 2's
        // entry (#33); a runtime switch rides along with its workspace
        // (refresh_monitors carries it with the strip, #28).
        let mut fresh: Vec<Monitor> = [0x9000, 0x1000, 0x1001, 0x1002]
            .into_iter()
            .map(|h| Monitor::new(h, RECT::default(), 1))
            .collect();
        fresh[2].workspaces[0].layout = Some("grid");
        mgr.monitors = fresh;
        assert_eq!(layouts(&mgr), ["scrolling", "master", "grid", "master"]);
    }

    #[test]
    fn placement_skips_only_when_live_and_last_sent_both_match() {
        let t = RECT {
            left: 10,
            top: 20,
            right: 810,
            bottom: 620,
        };
        let other = RECT { left: 0, ..t };
        assert!(placement_unchanged(Some(t), Some(t), t));
        // Live matches, but Astur's last request differs: it may still be in
        // flight (posted placement), so the skip would strand it.
        assert!(!placement_unchanged(Some(t), Some(other), t));
        assert!(!placement_unchanged(Some(t), None, t));
        // Astur sent it there, but the app or the user moved it since.
        assert!(!placement_unchanged(Some(other), Some(t), t));
        // Unreadable window: always send.
        assert!(!placement_unchanged(None, Some(t), t));
    }

    // ---- scrolling strip model + placement + safety (scrolling slice 4) ----

    const A: isize = 0xA;
    const B: isize = 0xB;
    const C: isize = 0xC;
    const D: isize = 0xD;
    const F: isize = 0xF;

    fn meta(width: f32) -> ColMeta {
        ColMeta {
            width,
            tabbed: false,
            active: 0,
            restore_width: None,
        }
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// A workspace over `windows` (all tiled) with `ids` as column ids.
    fn strip_ws(windows: &[isize], ids: &[(isize, u32)]) -> Workspace {
        let mut ws = Workspace::new();
        ws.windows = windows.to_vec();
        ws.strip.col_of.extend(ids.iter().copied());
        ws.strip.next_id = 100;
        ws
    }

    fn cols_of(ws: &Workspace) -> Vec<Vec<isize>> {
        let tiled: Vec<isize> = ws
            .windows
            .iter()
            .copied()
            .filter(|w| !ws.floating.contains(w))
            .collect();
        ws.strip.columns(&tiled)
    }

    #[test]
    fn strip_columns_are_runs_of_a_shared_id() {
        let s = strip_ws(&[], &[(B, 1), (C, 1), (0xE, 2), (F, 1)]).strip;
        // No id = a column of its own; F shares B's id but is not next to it.
        assert_eq!(
            s.columns(&[A, B, C, D, 0xE, F]),
            vec![vec![A], vec![B, C], vec![D], vec![0xE], vec![F]]
        );
        assert!(s.columns(&[]).is_empty());
    }

    #[test]
    fn strip_tidy_prunes_and_splits_a_column_a_reorder_broke() {
        let mut ws = strip_ws(&[A, B, C, D], &[(A, 1), (B, 1), (D, 1), (0x99, 7)]);
        ws.strip.cols.insert(1, meta(0.7));
        ws.strip.cols.insert(7, meta(0.3));
        ws.strip.weights.insert(0x99, 0.5);
        let tiled = ws.windows.clone();
        let cols = ws.tidy_columns(&tiled);
        assert_eq!(cols, vec![vec![A, B], vec![C], vec![D]]);
        // 0x99 left the workspace: its id, height and column are gone.
        assert!(!ws.strip.col_of.contains_key(&0x99));
        assert!(ws.strip.weights.is_empty());
        assert!(!ws.strip.cols.contains_key(&7));
        // D's run shared id 1 with A..B: it keeps the look under a fresh id.
        let d = ws.strip.col_of[&D];
        assert_ne!(d, 1);
        assert_eq!(ws.strip.cols[&d].width, 0.7);
        assert_eq!(ws.strip.cols[&1].width, 0.7);
    }

    #[test]
    fn a_new_column_lands_right_of_the_focused_column() {
        let mut ws = strip_ws(&[A, F, B, C, D], &[(B, 1), (C, 1)]);
        ws.floating = vec![F];
        // After the focused column's LAST tile, so [B, C] stays one column.
        ws.insert_column(&[A, B, C, D], B, 0xE);
        assert_eq!(ws.windows, vec![A, F, B, C, 0xE, D]);
        assert!(!ws.strip.col_of.contains_key(&0xE));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B, C], vec![0xE], vec![D]]);
        // Focus outside the strip (floating, none): the end.
        ws.insert_column(&[A, B, C, 0xE, D], F, 0x10);
        assert_eq!(ws.windows.last(), Some(&0x10));
        // A stale id from an earlier stay does not glue it to a neighbour.
        let mut ws = strip_ws(&[A, B], &[(A, 1), (B, 1)]);
        ws.insert_column(&[A], A, B);
        assert_eq!(ws.windows, vec![A, B]);
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B]]);
    }

    #[test]
    fn consume_joins_the_near_edge_and_expel_leaves_on_that_side() {
        let mut ws = strip_ws(&[A, B, C], &[]);
        let t = [A, B, C];
        ws.strip.weights.insert(A, 0.3);
        // B alone, Alt+[: bottom of A's column, no reorder; heights equal.
        assert!(ws.consume_or_expel(&t, B, -1));
        assert_eq!(ws.windows, vec![A, B, C]);
        assert_eq!(cols_of(&ws), vec![vec![A, B], vec![C]]);
        assert!(ws.strip.weights.is_empty());
        // Nothing to the right of C; a zero direction does nothing.
        assert!(!ws.consume_or_expel(&t, C, 1));
        assert!(!ws.consume_or_expel(&t, C, 0));
        // B shares a column, Alt+]: out into its own column right of it.
        assert!(ws.consume_or_expel(&t, B, 1));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B], vec![C]]);
        // A alone, Alt+]: top of B's column.
        assert!(ws.consume_or_expel(&t, A, 1));
        assert_eq!(ws.windows, vec![A, B, C]);
        assert_eq!(cols_of(&ws), vec![vec![A, B], vec![C]]);
        // B shares, Alt+[: out to the LEFT of its column.
        assert!(ws.consume_or_expel(&t, B, -1));
        assert_eq!(ws.windows, vec![B, A, C]);
        assert_eq!(cols_of(&ws), vec![vec![B], vec![A], vec![C]]);
        // Not in the strip.
        assert!(!ws.consume_or_expel(&t, 0x99, 1));
        // An untiled window (F, standing in for minimised) between the two
        // columns: the join moves C next to B, so F coming back cannot split it.
        let mut ws = strip_ws(&[A, B, F, C], &[]);
        ws.floating = vec![F];
        assert!(ws.consume_or_expel(&[A, B, C], C, -1));
        assert_eq!(ws.windows, vec![A, B, C, F]);
        ws.floating.clear();
        let t = ws.windows.clone();
        assert_eq!(ws.tidy_columns(&t), vec![vec![A], vec![B, C], vec![F]]);
    }

    #[test]
    fn stack_move_walks_the_window_through_the_columns() {
        let mut ws = strip_ws(&[A, B, C], &[]);
        let t = [A, B, C];
        let walk = [
            vec![vec![A], vec![B, C]],
            vec![vec![A], vec![C], vec![B]],
            vec![vec![A, C], vec![B]],
            vec![vec![C], vec![A], vec![B]],
        ];
        for want in walk {
            let t: Vec<isize> = ws.windows.clone();
            assert!(ws.move_step(&t, C, -1, true));
            assert_eq!(cols_of(&ws), want);
        }
        // Strip end, alone: nothing to join, false (the caller then tries
        // the next monitor), nothing changed.
        assert!(!ws.move_step(&[C, A, B], C, -1, true));
        assert_eq!(cols_of(&ws), vec![vec![C], vec![A], vec![B]]);
        // Column mode still swaps whole columns.
        let mut ws = strip_ws(&[A, B, C], &[(B, 1), (C, 1)]);
        assert!(ws.move_step(&t, C, -1, false));
        assert_eq!(cols_of(&ws), vec![vec![B, C], vec![A]]);
        assert!(!ws.move_step(&[B, C, A], B, -1, false));
    }

    #[test]
    fn column_and_tile_moves_leave_untiled_windows_in_place() {
        let mut ws = strip_ws(&[A, F, B, C, D], &[(B, 1), (C, 1)]);
        ws.floating = vec![F];
        let t = |ws: &Workspace| -> Vec<isize> {
            ws.windows.iter().copied().filter(|&w| w != F).collect()
        };
        // [A] [B C] [D]: move [B C] left.
        assert!(ws.move_column(&t(&ws), C, -1));
        assert_eq!(ws.windows, vec![B, F, C, A, D]);
        assert_eq!(cols_of(&ws), vec![vec![B, C], vec![A], vec![D]]);
        assert!(!ws.move_column(&t(&ws), B, -1), "already first");
        assert!(!ws.move_column(&t(&ws), A, 0));
        assert!(ws.move_column_to_edge(&t(&ws), B, true));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![D], vec![B, C]]);
        assert!(!ws.move_column_to_edge(&t(&ws), C, true), "already last");
        assert!(ws.move_column_to_edge(&t(&ws), D, false));
        assert_eq!(cols_of(&ws), vec![vec![D], vec![A], vec![B, C]]);
        assert!(ws.move_tile(&t(&ws), B, 1));
        assert_eq!(cols_of(&ws), vec![vec![D], vec![A], vec![C, B]]);
        assert!(!ws.move_tile(&t(&ws), B, 1), "already the bottom tile");
        assert!(!ws.move_tile(&t(&ws), A, 1), "alone in its column");
        // F never moved.
        assert_eq!(ws.windows[1], F);
    }

    #[test]
    fn column_widths_clamp_cycle_and_toggle_full_width() {
        let mut s = Strip::default();
        let w = |s: &Strip| s.col_meta(&[A]).unwrap().width;
        s.adjust_width(A, 0.1, 0.5);
        assert!((w(&s) - 0.6).abs() < 1e-6);
        s.set_width(A, 3.0, 0.5);
        assert_eq!(w(&s), 1.0);
        s.set_width(A, -1.0, 0.5);
        assert_eq!(w(&s), 0.1);
        // Unsorted presets still cycle low to high.
        let presets = [1.0, 0.333, 0.5, 0.667];
        s.set_width(A, 0.5, 0.5);
        s.cycle_width(A, &presets, 0.5);
        assert_eq!(w(&s), 0.667);
        s.cycle_width(A, &presets, 0.5);
        assert_eq!(w(&s), 1.0);
        s.cycle_width(A, &presets, 0.5);
        assert_eq!(w(&s), 0.333);
        s.toggle_maximize(A, 0.5);
        assert_eq!(w(&s), 1.0);
        s.toggle_maximize(A, 0.5);
        assert_eq!(w(&s), 0.333);
        // An explicit width ends the toggle: Alt+M then restores nothing old.
        s.toggle_maximize(A, 0.5);
        s.adjust_width(A, -0.1, 0.5);
        s.toggle_maximize(A, 0.5);
        assert_eq!(w(&s), 1.0);
        s.toggle_maximize(A, 0.5);
        assert!((w(&s) - 0.9).abs() < 1e-6);
        // A new column is created at the default width.
        s.toggle_tabbed(B, 0.4);
        assert_eq!(s.col_meta(&[B]).unwrap().width, 0.4);
    }

    #[test]
    fn tile_heights_share_the_column() {
        let mut s = Strip::default();
        s.col_of.extend([(A, 1), (B, 1), (C, 1)]);
        let t = [A, B, C, D];
        let share = |s: &Strip, h| s.tile_share(&t, h).unwrap().1;
        assert!(s.set_tile_height(&t, A, 0.5));
        assert!((share(&s, A) - 0.5).abs() < 1e-6);
        assert!((share(&s, B) - 0.25).abs() < 1e-6);
        // +0.1: the others keep their proportions among themselves.
        assert!(s.adjust_tile_height(&t, A, 0.1));
        assert!((share(&s, A) - 0.6).abs() < 1e-5);
        assert!((share(&s, B) - 0.2).abs() < 1e-5);
        assert!((share(&s, C) - 0.2).abs() < 1e-5);
        assert!(s.cycle_tile_height(&t, A, &[0.333, 0.5, 0.667]));
        assert!((share(&s, A) - 0.667).abs() < 1e-5);
        assert!(s.adjust_tile_height(&t, A, 0.5));
        assert!((share(&s, A) - 0.9).abs() < 1e-5, "clamped");
        // Alone in its column, or not in the strip: nothing to share.
        assert!(!s.set_tile_height(&t, D, 0.5));
        assert!(!s.adjust_tile_height(&t, 0x99, 0.1));
    }

    #[test]
    fn a_tabbed_column_shows_the_focused_or_last_focused_tab() {
        let mut s = Strip::default();
        s.col_of.extend([(A, 1), (B, 1), (C, 1)]);
        let t = [A, B, C, D];
        s.toggle_tabbed(B, 0.5);
        // Focus elsewhere: the tab it was toggled on shows.
        assert_eq!(s.hidden_tabs(&t, D), vec![A, C]);
        // A focused tab always shows (it is never parked).
        assert_eq!(s.hidden_tabs(&t, C), vec![A, B]);
        s.note_focus(A);
        assert_eq!(s.hidden_tabs(&t, D), vec![B, C]);
        assert_eq!(s.strip_cols(&s.columns(&t), D, 0.5)[0].active, 0);
        s.toggle_tabbed(A, 0.5);
        assert!(s.hidden_tabs(&t, D).is_empty(), "stacked again");
    }

    #[test]
    fn focus_after_a_removal_follows_the_spec_order() {
        let mut ws = strip_ws(&[A, B, C, D], &[(B, 1), (C, 1)]);
        let t = [A, B, C, D];
        // Same column: the next tile, or the previous one from the bottom.
        assert_eq!(ws.focus_after_removal(&t, B), Some(C));
        assert_eq!(ws.focus_after_removal(&t, C), Some(B));
        // Else the column to the left, at its last-focused tile.
        assert_eq!(ws.focus_after_removal(&t, D), Some(B));
        ws.strip.cols.insert(
            1,
            ColMeta {
                active: C,
                ..meta(0.5)
            },
        );
        assert_eq!(ws.focus_after_removal(&t, D), Some(C));
        // Else the one to the right.
        assert_eq!(ws.focus_after_removal(&t, A), Some(C));
        assert_eq!(ws.focus_after_removal(&[A], A), None);
        assert_eq!(ws.focus_after_removal(&t, 0x99), None);
    }

    #[test]
    fn writing_a_tiled_order_keeps_every_other_window_at_its_index() {
        let mut w = vec![A, F, B, 0xE, C];
        write_tiled_order(&mut w, &[C, A, B]);
        assert_eq!(w, vec![C, F, A, 0xE, B]);
    }

    #[test]
    fn strip_rects_follow_tiled_order_at_a_clamped_offset() {
        let mut cfg = Config::defaults();
        cfg.outer_gap = 8;
        cfg.inner_gap = 8;
        cfg.scroll_default_width = 0.5;
        let area = rect(0, 0, 1920, 1080);
        let mut s = strip_ws(&[], &[(B, 1), (C, 1)]).strip;
        let t = [A, B, C, D];
        // col_px(1920, 0.5, 8, 8) = 948: spans 8..956, 964..1912, 1920..2868.
        let r = strip_rects(&s, &t, A, (area, 8, 0), &cfg, 26, false);
        assert_eq!(r.len(), 4);
        assert_eq!((r[0].left, r[0].right), (8, 956));
        assert_eq!((r[1].left, r[1].right), (r[2].left, r[2].right));
        assert!(r[1].bottom <= r[2].top, "B above C");
        assert_eq!(r[3].left, 1920, "D starts off-screen right");
        // Past the end clamps to the last full view; before 0 clamps to 0.
        s.offset = 100_000;
        let r = strip_rects(&s, &t, A, (area, 8, 0), &cfg, 26, false);
        assert_eq!((r[3].left, r[3].right), (964, 1912));
        assert_eq!(r[0].right, 956 - 956);
        s.offset = -50;
        assert_eq!(
            strip_rects(&s, &t, A, (area, 8, 0), &cfg, 26, false)[0].left,
            8
        );
        // Tabbed: every tab on one rect, below the tab bar.
        s.cols.insert(
            1,
            ColMeta {
                tabbed: true,
                ..meta(0.5)
            },
        );
        let r = strip_rects(&s, &t, A, (area, 8, 0), &cfg, 26, false);
        assert_eq!(r[1], r[2]);
        assert_eq!(r[1].top, 8 + 26);
        // Degenerate area: no rects, windows stay where they are.
        assert!(strip_rects(&s, &t, A, (rect(0, 0, 10, 10), 8, 0), &cfg, 26, false).is_empty());
        // Vertical (R8): full-width rows along y. A fitting strip sits at the
        // top (D2) where a horizontal one centres: col_px(1080, 0.5, 8, 8) = 528.
        let one = Strip::default();
        let v = strip_rects(&one, &[A], A, (area, 8, 0), &cfg, 26, true);
        assert_eq!(v, [rect(8, 8, 1912, 536)]);
        let h = strip_rects(&one, &[A], A, (area, 8, 0), &cfg, 26, false);
        assert_eq!(h[0].left, 8 + (1920 - 964) / 2, "centred");
    }

    /// 2026-11-23: the WM path (strip_tile's peek through strip_out and
    /// strip_show_offset) has no end band. Area 0..3840, gaps 8, peek 48.
    #[test]
    fn strip_with_peek_fits_edge_to_edge_and_slivers_only_beside_a_column() {
        let mut cfg = Config::defaults();
        cfg.outer_gap = 8;
        cfg.inner_gap = 8;
        cfg.scroll_default_width = 0.5;
        let tile = (rect(0, 0, 3840, 2000), 8, 48);
        let xs = |r: Vec<RECT>| r.iter().map(|r| (r.left, r.right)).collect::<Vec<_>>();
        let mut s = Strip::default();
        // Two halves fit: edge to edge, outer gap only.
        let two = strip_rects(&s, &[A, B], A, tile, &cfg, 26, false);
        assert_eq!(xs(two), [(8, 1916), (1924, 3832)]);
        // Three overflow: C shows 96 px at offset 0; B needs no scroll.
        let t = [A, B, C];
        let r = strip_rects(&s, &t, A, tile, &cfg, 26, false);
        assert_eq!(xs(r), [(8, 1868), (1876, 3736), (3744, 5604)]);
        let show =
            |s: &Strip, h| strip_show_offset(s, &t, h, tile, &cfg, Center::Never, false, false);
        assert_eq!(show(&s, B), Some(0));
        assert_eq!(show(&s, C), Some(1772));
        s.offset = 1772;
        let r = strip_rects(&s, &t, C, tile, &cfg, 26, false);
        assert_eq!(xs(r), [(-1764, 96), (104, 1964), (1972, 3832)]);
        // Vertical: the same along y from the area's top (bar 40 px above).
        let vt = (rect(0, 40, 2000, 3880), 8, 48);
        let v = strip_rects(&Strip::default(), &[A, B], A, vt, &cfg, 26, true);
        let ys: Vec<_> = v.iter().map(|r| (r.top, r.bottom)).collect();
        assert_eq!(ys, [(48, 1956), (1964, 3872)]);
    }

    // ---- tab bars (scrolling slice 6) ----

    #[test]
    fn tab_bars_show_only_for_on_screen_tabbed_columns() {
        let mut cfg = Config::defaults();
        cfg.outer_gap = 8;
        cfg.inner_gap = 8;
        let area = rect(0, 0, 1920, 1080);
        let right = rect(1920, 0, 3840, 1080);
        // A at 0.75 (8..1434), then B+C tabbed at 0.5 (1442..2390): peeking
        // past the right edge at offset 0.
        let mut s = strip_ws(&[], &[(A, 2), (B, 1), (C, 1)]).strip;
        s.cols.insert(2, meta(0.75));
        s.cols.insert(
            1,
            ColMeta {
                tabbed: true,
                active: B,
                ..meta(0.5)
            },
        );
        let t = [A, B, C];
        let cols = s.columns(&t);
        let map_for = |s: &Strip, others: Vec<RECT>, focused| PlaceMap {
            own: Some(area),
            all: [vec![area], others.clone()].concat(),
            others,
            hidden: s.hidden_tabs(&t, focused),
        };
        let slots = |s: &Strip, focused, others: Vec<RECT>, tab_h| {
            let out = strip_out(s, &t, focused, (area, 8, 0), &cfg, tab_h, false);
            tab_bar_slots(s, &cols, focused, &out, &map_for(s, others, focused))
        };
        let bar = rect(1442, 8, 2390, 34);
        // One monitor: the column peeks, so its bar shows, at the rect the
        // layout left above the tile, on the last-focused tab.
        assert_eq!(slots(&s, A, vec![], 26), vec![(1, bar, 0)]);
        // The focused tab is the shown one.
        assert_eq!(slots(&s, C, vec![], 26), vec![(1, bar, 1)]);
        // A monitor on the right: the column would bleed, so it parks, and
        // its bar goes with it.
        assert!(slots(&s, A, vec![right], 26).is_empty());
        // Scrolled so the column is fully on screen: back, moved with it.
        s.offset = 100_000;
        let shown = slots(&s, A, vec![right], 26);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].1.right, 1912, "clamped to the last full view");
        // No area, no bar; nor off scrolling; nor on a degenerate view.
        assert!(slots(&s, A, vec![], 0).is_empty());
        let out = strip_out(&s, &t, A, (area, 8, 0), &cfg, 26, false);
        assert!(tab_bar_slots(&s, &cols, A, &out, &PlaceMap::default()).is_empty());
        let out = strip_out(&s, &t, A, (rect(0, 0, 10, 10), 8, 0), &cfg, 26, false);
        assert!(tab_bar_slots(&s, &cols, A, &out, &map_for(&s, vec![], A)).is_empty());
        // Untabbed: no bar.
        s.cols.get_mut(&1).unwrap().tabbed = false;
        assert!(slots(&s, A, vec![], 26).is_empty());
    }

    #[test]
    fn tab_bar_diff_moves_on_scroll_and_repaints_on_content() {
        let tab = |hwnd, title: &str| TabInfo {
            hwnd,
            title: title.to_string(),
            exe: String::new(),
            icon: -1,
        };
        let bar = TabBarData {
            rect: rect(0, 0, 300, 26),
            tabs: vec![tab(A, "a"), tab(B, "b")],
            active: 0,
            dpi: 96,
            tab_h: 26,
            icon_px: 20,
            colors: (1, 2, 3, 4),
            accent_fg: 1,
        };
        let with = |f: &dyn Fn(&mut TabBarData)| {
            let mut b = bar.clone();
            f(&mut b);
            b
        };
        assert_eq!(tab_bar_diff(None, &bar), (true, true), "fresh window");
        assert_eq!(tab_bar_diff(Some(&bar), &bar), (false, false));
        let scrolled = with(&|b| b.rect = rect(-100, 0, 200, 26));
        assert_eq!(tab_bar_diff(Some(&bar), &scrolled), (true, false));
        let renamed = with(&|b| b.tabs[1].title = "b2".into());
        assert_eq!(tab_bar_diff(Some(&bar), &renamed), (false, true));
        let switched = with(&|b| b.active = 1);
        assert_eq!(tab_bar_diff(Some(&bar), &switched), (false, true));
        let icon = with(&|b| b.tabs[0].icon = 0x77);
        assert_eq!(tab_bar_diff(Some(&bar), &icon), (false, true));
        let themed = with(&|b| b.colors.2 = 9);
        assert_eq!(tab_bar_diff(Some(&bar), &themed), (false, true));
        let text = with(&|b| b.accent_fg = 0);
        assert_eq!(tab_bar_diff(Some(&bar), &text), (false, true));
        let resized = with(&|b| b.rect = rect(0, 0, 400, 26));
        assert_eq!(tab_bar_diff(Some(&bar), &resized), (true, true));
    }

    #[test]
    fn tab_bar_pick_keeps_each_window_on_its_column() {
        let bar = |tabs: &[isize]| TabBarData {
            rect: rect(0, 0, 300, 26),
            tabs: tabs
                .iter()
                .map(|&hwnd| TabInfo {
                    hwnd,
                    title: String::new(),
                    exe: String::new(),
                    icon: -1,
                })
                .collect(),
            active: 0,
            dpi: 96,
            tab_h: 26,
            icon_px: 0,
            colors: (1, 2, 3, 4),
            accent_fg: 1,
        };
        // Windows showing A (column [A, B]) and C (column [C, D]). The first
        // column goes (untabbed): the second keeps its window, not the first
        // one's by index; the first's is destroyed (no pick).
        assert_eq!(tab_bar_pick(&[A, C], &[bar(&[C, D])]), vec![Some(1)]);
        // A tab switch (the column now shows B) and a new column ahead.
        assert_eq!(
            tab_bar_pick(&[A, C], &[bar(&[F]), bar(&[C, D]), bar(&[B, A])]),
            vec![None, Some(1), Some(0)]
        );
        // The shown tab expelled: that window is not repurposed for the rest
        // of its column; a just-created window (0) matches nothing.
        assert_eq!(tab_bar_pick(&[A, 0], &[bar(&[B, D])]), vec![None]);
        // Two windows whose tabs met in one column: one keeps it.
        assert_eq!(tab_bar_pick(&[A, C], &[bar(&[C, A])]), vec![Some(0)]);
    }

    #[test]
    fn a_tab_click_hits_exactly_the_span_painted_for_it() {
        for (n, w) in [(1, 300), (2, 7), (3, 100), (7, 1000), (4, 3)] {
            let mut prev = 0;
            for i in 0..n {
                let (a, b) = tab_span(i, n, w);
                assert_eq!(a, prev, "contiguous");
                assert!(b >= a);
                for x in a..b {
                    assert_eq!(tab_at(x, n, w), Some(i), "x {x} of {n} tabs in {w}");
                }
                prev = b;
            }
            assert_eq!(prev, w, "the last tab ends at the edge");
            assert_eq!(tab_at(-1, n, w), None);
            assert_eq!(tab_at(w, n, w), None);
        }
        assert_eq!(tab_at(5, 0, 100), None);
    }

    #[test]
    fn ensure_visible_scrolls_per_scroll_center() {
        let mut cfg = Config::defaults();
        cfg.outer_gap = 8;
        cfg.inner_gap = 8;
        cfg.scroll_default_width = 0.5;
        let mut s = Strip::default();
        let t = [A, B, C];
        let show = |s: &Strip, cfg: &Config, h| {
            let view = (rect(0, 0, 1920, 1080), 8, 0);
            strip_show_offset(
                s,
                &t,
                h,
                view,
                cfg,
                center_mode(&cfg.scroll_center),
                false,
                false,
            )
        };
        // never: the least scroll that shows the column whole.
        assert_eq!(show(&s, &cfg, C), Some(2868 + 8 - 1920));
        assert_eq!(show(&s, &cfg, B), Some(0), "already fits");
        s.offset = 956;
        assert_eq!(show(&s, &cfg, A), Some(0));
        s.offset = 0;
        cfg.scroll_center = "always".into();
        assert_eq!(show(&s, &cfg, B), Some((964 + 1912) / 2 - 960));
        cfg.scroll_center = "on-overflow".into();
        assert_eq!(show(&s, &cfg, B), Some(0));
        assert_eq!(show(&s, &cfg, C), Some(956), "centred, then clamped");
        assert_eq!(show(&s, &cfg, 0x99), None);
    }

    #[test]
    fn placement_parks_only_off_monitor_bleeding_or_hidden_tabs() {
        let left = rect(0, 0, 1920, 1080);
        let right = rect(1920, 0, 3840, 1080);
        let map = PlaceMap {
            own: Some(left),
            others: vec![right],
            all: vec![left, right],
            hidden: vec![B],
        };
        let inside = rect(100, 8, 1000, 1072);
        assert!(!map.parks(A, inside));
        assert!(
            !map.parks(A, rect(-500, 8, 400, 1072)),
            "peek: nothing left of own"
        );
        assert!(
            map.parks(A, rect(1500, 8, 2400, 1072)),
            "bleeds onto the right monitor"
        );
        assert!(map.parks(A, rect(-2000, 8, -1000, 1072)), "fully off");
        assert!(map.parks(B, inside), "inactive tab");
        assert!(!PlaceMap::default().parks(B, rect(-2000, 8, -1000, 1072)));
        // The park spot keeps the size and touches no monitor.
        let p = park_rect(rect(1500, 8, 2400, 1072), left, &map.all);
        assert_eq!((p.right - p.left, p.bottom - p.top), (900, 1064));
        assert!(!map.all.iter().any(|m| rects_overlap(&p, m)));
    }

    #[test]
    fn rescue_lines_mark_parked_windows_and_old_lines_read_as_hidden() {
        assert_eq!(rescue_line(false, 4660, 42, "Notepad"), "4660 42 Notepad\n");
        let parked = rescue_line(true, 4660, 42, "My Class");
        assert_eq!(
            parse_rescue_line(parked.lines().next().unwrap()),
            Some((true, 4660, 42, "My Class"))
        );
        // A list from before parking existed.
        assert_eq!(
            parse_rescue_line("4660 42 Chrome_WidgetWin_1"),
            Some((false, 4660, 42, "Chrome_WidgetWin_1"))
        );
        assert_eq!(parse_rescue_line("1 2 "), Some((false, 1, 2, "")));
        assert_eq!(parse_rescue_line("P x 1 c"), None);
        assert_eq!(parse_rescue_line("garbage"), None);
        // A window changing list rewrites the file.
        assert_ne!(rescue_hash(&[A], &[]), rescue_hash(&[], &[A]));
        assert_ne!(rescue_hash(&[A], &[B]), rescue_hash(&[A], &[]));
        assert_eq!(rescue_hash(&[A], &[B]), rescue_hash(&[A], &[B]));
    }

    #[test]
    fn an_unparked_window_keeps_its_size_inside_the_work_area() {
        let work = rect(0, 0, 1920, 1040);
        // Parked below the screens: up onto the bottom edge, x kept.
        assert_eq!(
            clamp_into(rect(500, 1300, 1400, 2000), work),
            rect(500, 340, 1400, 1040)
        );
        // Bigger than the area: shrunk to it.
        assert_eq!(clamp_into(rect(-5000, 0, 0, 3000), work), work);
        let second = rect(1920, 0, 3840, 1040);
        assert_eq!(
            clamp_into(rect(4100, 10, 4600, 510), second),
            rect(3340, 10, 3840, 510)
        );
    }

    #[test]
    fn quit_brings_in_slivers_but_not_edge_tiles() {
        let m = rect(0, 0, 3840, 2160);
        // V10: a top sliver (90 px of 963 on screen) and a left one.
        assert!(mostly_outside(&rect(8, -873, 3832, 90), &m));
        assert!(mostly_outside(&rect(-1812, 50, 47, 2081), &m));
        // An edge tile whose invisible border pokes past the monitor stays.
        assert!(!mostly_outside(&rect(-3, 50, 1911, 2081), &m));
    }

    #[test]
    fn slide_rects_are_clipped_to_the_work_area() {
        let origin = rect(1920, 40, 3840, 1080);
        let clip = |r| clip_local(r, origin, 1920, 1040);
        assert_eq!(
            clip(rect(2000, 100, 2500, 600)),
            Some(rect(80, 60, 580, 560))
        );
        // Peeking past the right edge: only the part inside the capture.
        assert_eq!(
            clip(rect(3500, 100, 4500, 600)),
            Some(rect(1580, 60, 1920, 560))
        );
        // Parked below every monitor: nothing to blit.
        assert_eq!(clip(rect(2000, 1300, 2500, 1800)), None);
    }

    #[test]
    fn leaving_a_scrolling_workspace_takes_the_strip_entries_along() {
        let mut mgr = test_manager(1, 2);
        mgr.monitors[0].workspaces[0].layout = Some("scrolling");
        {
            let ws = &mut mgr.monitors[0].workspaces[0];
            ws.windows = vec![A, B, C];
            ws.focused = A;
            ws.strip.col_of.extend([(A, 1), (B, 1)]);
            ws.strip.weights.insert(A, 0.3);
        }
        assert_eq!(mgr.detach_window(A), Some((0, 0, false)));
        let ws = &mgr.monitors[0].workspaces[0];
        assert!(!ws.strip.col_of.contains_key(&A));
        assert!(!ws.strip.weights.contains_key(&A));
        assert_ne!(ws.focused, A);
        // Moved into another scrolling workspace: a column of its own there,
        // appended by the strip branch (Index(0) would put it first).
        {
            let ws1 = &mut mgr.monitors[0].workspaces[1];
            ws1.layout = Some("scrolling");
            ws1.windows = vec![D];
            ws1.focused = D;
        }
        assert!(mgr.move_window(B, 0, 1, Some(DropAt::Index(0))));
        let dst = &mgr.monitors[0].workspaces[1];
        assert_eq!((dst.windows.clone(), dst.focused), (vec![D, B], B));
        assert!(!dst.strip.col_of.contains_key(&B));
        assert!(!mgr.monitors[0].workspaces[0].strip.col_of.contains_key(&B));
    }

    // ---- scrolling keys, mouse, focus, drag (scrolling slice 5) ----

    // ---- hotkeys: the table against the lookup it replaced ----

    /// A hotkey command as comparable text.
    fn cmd_sig(c: &Cmd) -> String {
        match c {
            Cmd::FocusDir(n) | Cmd::SwapDir(n) | Cmd::ConsumeOrExpel(n) => {
                format!("{} {n}", c.name())
            }
            Cmd::ResizeMaster(d) | Cmd::ResizeTile(d) => format!("{} {d}", c.name()),
            Cmd::Switch(i) | Cmd::MoveToWs(i) | Cmd::Extra(i) => format!("{} {i}", c.name()),
            Cmd::FocusGeo(d) | Cmd::MoveGeo(d) => format!("{} {}", c.name(), *d as u8),
            Cmd::ColumnEdge { last, carry } => format!("{} {last} {carry}", c.name()),
            Cmd::CycleLayout(d) => format!("{} {d}", c.name()),
            c => c.name().to_string(),
        }
    }

    /// What `mods`+`vk` runs under `c`, read from the table as the hook does.
    fn bound(c: &Config, mods: u8, vk: u32) -> Option<String> {
        let keys = config::compile_keys(c);
        let mut table = vec![0u32; BINDS.len()];
        for b in &keys.binds {
            table[b.slot()] = b.entry();
        }
        let (action, arg) = config::decode_bind(table[(mods as usize) << 8 | vk as usize])?;
        Some(bind_cmd(action, arg).map_or_else(|| format!("{action:?}"), |c| cmd_sig(&c)))
    }

    /// The lookup the table replaced, kept as the parity oracle: the hook's
    /// Space checks, then resolve_hotkey (extra_hotkeys, map_hotkey, the
    /// workspace keys), with Left Alt held. Reads `c` where the old code
    /// read its three Mutexes. `c` comes from the new parser (and chords from
    /// the new key_to_vk), so 2.3.0's parse differences (key names it did not
    /// read, WIN-only chords it dropped) are not covered here: they are the
    /// documented edge cases in plan/known-issues.md.
    fn old_lookup(c: &Config, vk: u32, shift: bool, ctrl: bool) -> Option<String> {
        if vk == 0x20 && shift && c.system_menu_enabled {
            return Some("SystemMenu".into());
        }
        if vk == 0x20 && !shift && c.launcher_enabled {
            return Some("Launcher".into());
        }
        // compile_extra_hotkeys, then resolve_hotkey's find.
        for (index, def) in c.extra_hotkeys.iter().enumerate() {
            if def.action == "scratchpad" && !c.scratchpad_enabled {
                continue;
            }
            let parts: Vec<&str> = def.chord.split('+').collect();
            let has = |n: &str| parts.iter().any(|p| p.eq_ignore_ascii_case(n));
            let key = parts.iter().rev().find_map(|p| config::key_to_vk(p));
            if has("ALT") && key == Some(vk) && has("SHIFT") == shift && has("CTRL") == ctrl {
                return Some(cmd_sig(&Cmd::Extra(index)));
            }
        }
        // map_hotkey: Ctrl ignored, Shift picks the second action if any.
        let pick = |a: Cmd, b: Cmd| Some(cmd_sig(if shift { &b } else { &a }));
        let one = |a: Cmd| Some(cmd_sig(&a));
        let edge = |last| Cmd::ColumnEdge { last, carry: shift };
        if vk == c.key_focus_next {
            return pick(Cmd::FocusDir(1), Cmd::SwapDir(1));
        }
        if vk == c.key_focus_prev {
            return pick(Cmd::FocusDir(-1), Cmd::SwapDir(-1));
        }
        if vk == c.key_shrink_master {
            return pick(Cmd::ResizeMaster(-0.05), Cmd::ResizeTile(-0.1));
        }
        if vk == c.key_grow_master {
            return pick(Cmd::ResizeMaster(0.05), Cmd::ResizeTile(0.1));
        }
        if vk == c.key_promote_master {
            return one(Cmd::PromoteMaster);
        }
        if vk == c.key_toggle_tiling {
            return pick(Cmd::ToggleTiling, Cmd::ToggleTabbed);
        }
        if vk == c.key_toggle_float {
            return one(Cmd::ToggleFloat);
        }
        if vk == c.key_close_window {
            return one(Cmd::CloseFocused);
        }
        if vk == c.key_cycle_width {
            return pick(Cmd::CycleWidth, Cmd::CycleHeight);
        }
        if vk == c.key_center_column {
            return one(Cmd::CenterColumn);
        }
        if vk == c.key_consume_left {
            return one(Cmd::ConsumeOrExpel(-1));
        }
        if vk == c.key_consume_right {
            return one(Cmd::ConsumeOrExpel(1));
        }
        match vk {
            0x24 => return one(edge(false)),
            0x23 => return one(edge(true)),
            0x0D => return pick(Cmd::LaunchTerminal, Cmd::LaunchBrowser),
            0x25 => return pick(Cmd::FocusGeo(Dir::Left), Cmd::MoveGeo(Dir::Left)),
            0x26 => return pick(Cmd::FocusGeo(Dir::Up), Cmd::MoveGeo(Dir::Up)),
            0x27 => return pick(Cmd::FocusGeo(Dir::Right), Cmd::MoveGeo(Dir::Right)),
            0x28 => return pick(Cmd::FocusGeo(Dir::Down), Cmd::MoveGeo(Dir::Down)),
            _ => {}
        }
        if let Some(i) = c.workspace_keys.iter().position(|&k| k == vk) {
            return pick(Cmd::Switch(i), Cmd::MoveToWs(i));
        }
        // New in 2.5.0, compiled after the workspace keys.
        (vk == c.key_cycle_layout).then(|| pick(Cmd::CycleLayout(1), Cmd::CycleLayout(-1)))?
    }

    #[test]
    fn left_alt_table_matches_the_old_lookup_for_every_key() {
        let mut configs = vec![config::default_config()];
        let mut c = config::default_config();
        c.scratchpad_enabled = true;
        configs.push(c);
        // Rebinds that collide with each other, the fixed keys and the
        // workspace keys; extras that shadow built-ins, with Ctrl and Shift;
        // a launcher-off Space extra; a chord without ALT (always ignored).
        configs.push(config::parse_text(
            "key_focus_next = 1\nkey_toggle_float = J\nkey_promote_master = Home\n\
             key_close_window = F\nworkspace_keys = 1 2 3 Q J End Enter\n\
             launcher_enabled = false\nextra_hotkeys = ALT+SHIFT+F2|layout|grid ;; \
             ALT+CTRL+Q|launch|x ;; ALT+9|switch_workspace|3 ;; ALT+X|close_window| ;; \
             ALT+SHIFT+J|reload| ;; ALT+SPACE|reload| ;; CTRL+Q|launch|n ;; \
             ALT+CTRL+SHIFT+M|reload| ;; ALT+9|reload|",
        ));
        configs.push(config::parse_text(
            "system_menu_enabled = false\nextra_hotkeys = ALT+SHIFT+SPACE|reload|",
        ));
        for c in &configs {
            for vk in 0..256u32 {
                // Tab: the hook's Alt+Tab path, before any lookup.
                if vk == 0x09 {
                    for m in 0..32u8 {
                        assert_eq!(bound(c, m | config::MOD_ALT, vk), None);
                    }
                    continue;
                }
                for (shift, ctrl) in [(false, false), (true, false), (false, true), (true, true)] {
                    let mods = config::MOD_ALT
                        | if shift { config::MOD_SHIFT } else { 0 }
                        | if ctrl { config::MOD_CTRL } else { 0 };
                    assert_eq!(
                        bound(c, mods, vk),
                        old_lookup(c, vk, shift, ctrl),
                        "vk {vk:#04x} shift {shift} ctrl {ctrl}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_new_keys_map_to_strip_commands_and_shift_variants() {
        // Default binds: R, C, [, ], H/L, T, Home/End.
        let c = config::default_config();
        let alt = |vk| bound(&c, config::MOD_ALT, vk);
        let alt_shift = |vk| bound(&c, config::MOD_ALT | config::MOD_SHIFT, vk);
        let sig = |cmd: Cmd| Some(cmd_sig(&cmd));
        assert_eq!(alt(0x52), sig(Cmd::CycleWidth));
        assert_eq!(alt_shift(0x52), sig(Cmd::CycleHeight));
        assert_eq!(alt(0x43), sig(Cmd::CenterColumn));
        assert_eq!(alt(0xDB), sig(Cmd::ConsumeOrExpel(-1)));
        assert_eq!(alt(0xDD), sig(Cmd::ConsumeOrExpel(1)));
        // Shift+H/L is the tile height; plain H/L unchanged.
        assert_eq!(alt_shift(0x48), sig(Cmd::ResizeTile(-0.1)));
        assert_eq!(alt_shift(0x4C), sig(Cmd::ResizeTile(0.1)));
        assert_eq!(alt(0x48), sig(Cmd::ResizeMaster(-0.05)));
        // Alt+Shift+T no longer toggles tiling.
        assert_eq!(alt_shift(0x54), sig(Cmd::ToggleTabbed));
        assert_eq!(alt(0x54), sig(Cmd::ToggleTiling));
        let edge = |last, carry| sig(Cmd::ColumnEdge { last, carry });
        assert_eq!(alt(0x24), edge(false, false));
        assert_eq!(alt_shift(0x23), edge(true, true));
        // Alt+Y / Alt+Shift+Y: a Copy command, no String on the hook path.
        assert_eq!(alt(0x59), sig(Cmd::CycleLayout(1)));
        assert_eq!(alt_shift(0x59), sig(Cmd::CycleLayout(-1)));
    }

    #[test]
    fn every_main_key_binds_the_defaults_on_its_own_modifiers() {
        use config::{MainKey, MOD_CTRL, MOD_HYPER, MOD_SHIFT, MOD_WIN};
        let mut c = config::default_config();
        for main in MainKey::ALL {
            c.main_key = main;
            let m = main.bits();
            assert_eq!(
                bound(&c, m, 0x4A),
                Some(cmd_sig(&Cmd::FocusDir(1))),
                "{main:?}"
            );
            assert_eq!(
                bound(&c, m | MOD_SHIFT, 0x31),
                Some(cmd_sig(&Cmd::MoveToWs(0)))
            );
            assert_eq!(bound(&c, m, 0x20), Some("Launcher".into()));
        }
        c.main_key = MainKey::CapsLock;
        assert_eq!(
            bound(&c, MOD_HYPER, 0x57),
            Some(cmd_sig(&Cmd::CloseFocused))
        );
        c.main_key = MainKey::Win;
        // Win+Ctrl+Left stays Windows' desktop switch.
        assert_eq!(bound(&c, MOD_WIN | MOD_CTRL, 0x25), None);
    }

    #[test]
    fn mask_only_for_a_win_or_alt_that_apps_see() {
        use config::{MOD_ALT as A, MOD_CTRL as C, MOD_HYPER as H, MOD_SHIFT as S, MOD_WIN as W};
        // Reserved Left Alt never reaches apps.
        assert!(!needs_mask(true, A));
        assert!(!needs_mask(true, A | S | C));
        assert!(needs_mask(true, A | W)); // a WIN chord under Left Alt
                                          // Passed through: Alt, Win, Ctrl+Win.
        assert!(needs_mask(false, A));
        assert!(needs_mask(false, W | S));
        assert!(needs_mask(false, C | W));
        // Reserved Caps Lock: nothing to mask unless Alt / Win is in it.
        assert!(!needs_mask(false, H | S | C));
        assert!(needs_mask(false, H | A));
    }

    /// Hook cost of a key press with Left Alt held, the old lookup (two
    /// GetAsyncKeyState, three Mutexes and their scans) against the table
    /// (live_mods, one load). Measurement, not a pass/fail:
    /// cargo test -p astur --release -- --ignored --nocapture hotkey_lookup_cost
    #[test]
    #[ignore]
    fn hotkey_lookup_cost() {
        use std::hint::black_box;
        let c = config::default_config();
        publish_binds(c.main_key, &config::compile_keys(&c).binds);
        let extras: Mutex<Vec<(u32, bool, bool, usize)>> =
            Mutex::new(vec![(0xC0, false, false, 0)]);
        let keys = Mutex::new([
            c.key_focus_next,
            c.key_focus_prev,
            c.key_shrink_master,
            c.key_grow_master,
            c.key_promote_master,
            c.key_toggle_tiling,
            c.key_toggle_float,
            c.key_close_window,
            c.key_cycle_width,
            c.key_center_column,
            c.key_consume_left,
            c.key_consume_right,
        ]);
        let ws = Mutex::new(c.workspace_keys.clone());
        let probe = [0x4Au32, 0x31, 0x25, 0x44]; // J, 1, Left, D (unbound)
        let n = 2_000_000usize;
        let mut hits = 0u32;
        let t = Instant::now();
        for i in 0..n {
            let vk = black_box(probe[i % 4]);
            let (shift, ctrl) = unsafe { (vk_down(VK_SHIFT), vk_down(VK_CONTROL)) };
            let hit = extras
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.0 == vk && e.1 == shift && e.2 == ctrl)
                || keys.lock().unwrap().contains(&vk)
                || matches!(vk, 0x0D | 0x23..=0x28)
                || ws.lock().unwrap().contains(&vk);
            hits += hit as u32;
        }
        let old = t.elapsed();
        let t = Instant::now();
        for i in 0..n {
            let vk = black_box(probe[i % 4]) as usize;
            let m = unsafe { live_mods(0xA4, true) };
            hits += (BINDS[(m as usize) << 8 | vk].load(Ordering::Acquire) != 0) as u32;
        }
        let new = t.elapsed();
        let per = |d: std::time::Duration| d.as_nanos() as f64 / n as f64;
        println!(
            "per press: old lookup {:.1} ns, table {:.1} ns",
            per(old),
            per(new)
        );
        assert_eq!(hits as usize, 2 * n * 3 / 4);
    }

    #[test]
    fn every_spec_scroll_action_resolves_and_nothing_else_does() {
        for name in [
            "focus_column_left",
            "focus_column_right",
            "move_column_left",
            "move_column_right",
            "cycle_width",
            "cycle_height",
            "center_column",
            "consume_left",
            "consume_right",
            "toggle_tabbed",
            "maximize_column",
            "first_column",
            "last_column",
        ] {
            assert!(scroll_action(name).is_some(), "{name}");
        }
        assert!(matches!(
            scroll_action("focus_column_left"),
            Some(Cmd::ScrollFocus(-1))
        ));
        assert!(matches!(
            scroll_action("last_column"),
            Some(Cmd::ColumnEdge {
                last: true,
                carry: false
            })
        ));
        assert!(scroll_action("focus_next").is_none());
        assert!(scroll_action("").is_none());
    }

    #[test]
    fn alt_wheel_steps_per_notch_per_swipe_distance_and_forgets_after_a_pause() {
        let (mut acc, mut latch, mut stepped) = (0, 0, 0);
        let mut s = |last, now, delta| {
            scroll_wheel_steps(&mut acc, &mut latch, &mut stepped, last, now, delta)
        };
        // A notch is a column, and a fast spin can carry two in one event.
        assert_eq!(s(0, 10, 120), 1);
        assert_eq!(s(10, 20, 120), 1);
        assert_eq!(s(20, 30, -240), -2);
        // A swipe's small deltas add up to one column...
        assert_eq!(s(30, 40, 40), 0);
        assert_eq!(s(40, 50, 40), 0);
        assert_eq!(s(50, 60, 40), 1);
        // ...and a longer one steps again per 120, but not within 150 ms of
        // its last step: the 120 reached at 90 waits for 210.
        for t in 0..14 {
            assert_eq!(s(60 + t * 10, 70 + t * 10, 40), 0, "at {}", 70 + t * 10);
        }
        // A whole 120 inside the swipe waits too: no skip, no banked double.
        assert_eq!(s(200, 205, 120), 0);
        assert_eq!(s(205, 210, 40), 1);
        // A slow stretch steps only once it has added up 120 again, the 40
        // left over from the step at 210 included.
        assert_eq!(s(210, 400, 50), 0);
        assert_eq!(s(400, 420, 50), 1);
        assert_eq!(s(420, 440, 50), 0);
        // After a pause over 300 ms the next swipe steps afresh.
        assert_eq!(s(440, 800, 130), 1);
        // A reversal ends a swipe too, drops its remainder and its cooldown.
        assert_eq!(s(800, 810, 60), 0);
        assert_eq!(s(810, 820, -60), 0);
        assert_eq!(s(820, 830, -60), -1);
        // A partial delta is dropped after a pause, kept inside one.
        assert_eq!(s(830, 840, 100), 0);
        assert_eq!(s(840, 1200, 100), 0);
        assert_eq!(s(1200, 1210, 20), 1);
        // The hook clock wraps (GetTickCount-style).
        assert_eq!(s(u32::MAX - 5, 10, -130), -1);
        // 240 of swipe is two columns: the 30 past the first step carries.
        let (mut acc, mut latch, mut stepped) = (0, 0, 0);
        let mut s = |last, now, delta| {
            scroll_wheel_steps(&mut acc, &mut latch, &mut stepped, last, now, delta)
        };
        assert_eq!(s(0, 10, 100), 0);
        assert_eq!(s(10, 20, 50), 1);
        assert_eq!(s(20, 180, 90), 1);
        // One event reaching two columns steps once; the second waits.
        let (mut acc, mut latch, mut stepped) = (0, 0, 0);
        let mut s = |last, now, delta| {
            scroll_wheel_steps(&mut acc, &mut latch, &mut stepped, last, now, delta)
        };
        assert_eq!(s(0, 10, 100), 0);
        assert_eq!(s(10, 20, 150), 1);
        assert_eq!(s(20, 180, 10), 1);
    }

    #[test]
    fn queued_alt_wheel_scrolls_fold_only_with_the_same_kind_direction_and_strip() {
        let wheel = |steps, carry, x| Cmd::ScrollWheel {
            steps,
            carry,
            x,
            y: 0,
        };
        // Two strips: x < 1000 and x >= 1000.
        let mon_of = |x: i32, _y: i32| Some((x >= 1000) as usize);
        let mut q: VecDeque<Cmd> = [
            wheel(1, false, 10),
            wheel(2, false, 20),
            wheel(-1, false, 30), // reversal: stops the fold
            wheel(1, false, 40),
        ]
        .into();
        let mut c = wheel(1, false, 0);
        assert_eq!(fold_scrolls(&mut c, &mut q, mon_of), 2);
        assert!(matches!(c, Cmd::ScrollWheel { steps: 4, .. }));
        assert_eq!(q.len(), 2);
        // Another strip, or a move instead of a focus, is not folded either.
        let mut q: VecDeque<Cmd> = [wheel(1, false, 1500), wheel(1, true, 10)].into();
        let mut c = wheel(1, false, 0);
        assert_eq!(fold_scrolls(&mut c, &mut q, mon_of), 0);
        let mut c = wheel(1, true, 1200);
        q.pop_front();
        assert_eq!(fold_scrolls(&mut c, &mut q, mon_of), 0);
        // Any other command folds nothing.
        let mut c = Cmd::ScrollFocus(1);
        assert_eq!(fold_scrolls(&mut c, &mut q, mon_of), 0);
    }

    #[test]
    fn scrolling_monitors_publish_for_the_hook_only_on_a_change() {
        let left = rect(0, 0, 1920, 1080);
        let right = rect(1920, -200, 4480, 1240);
        scrollmon_publish(&[right]);
        assert!(scrollmon_at(POINT { x: 2000, y: -100 }));
        assert!(!scrollmon_at(POINT { x: 100, y: 100 }), "not scrolling");
        assert!(
            !scrollmon_at(POINT { x: 4480, y: 0 }),
            "right edge is outside"
        );
        scrollmon_publish(&[left, right]);
        assert!(scrollmon_at(POINT { x: 100, y: 100 }));
        scrollmon_publish(&[]);
        assert!(!scrollmon_at(POINT { x: 2000, y: 0 }));
        // More monitors than slots: the extra ones are not routed, no panic.
        scrollmon_publish(&[left; MAX_SCROLLMONS + 2]);
        assert_eq!(SCROLLMON_N.load(Ordering::Relaxed) as usize, MAX_SCROLLMONS);
        scrollmon_publish(&[]);
    }

    /// A sliver click queued behind a switch away from its workspace is
    /// dropped (ActivateWindow would switch straight back).
    #[test]
    fn a_stale_peek_click_does_not_undo_a_switch() {
        let mut m = test_manager(1, 2);
        let h = 0x5000;
        m.monitors[0].workspaces[0].windows.push(h);
        assert!(peek_click_live(&m, h), "on the active workspace: acts");
        m.monitors[0].active = 1;
        assert!(!peek_click_live(&m, h), "switched away: dropped");
        unsafe { process(&mut m, Cmd::PeekClick(h)) };
        assert_eq!(m.monitors[0].active, 1);
    }

    /// 2026-11-23: tile area 0..3840, outer 8, peek 48, so the region
    /// reaches 2 * 48 + 8 = 104 px in from each strip-axis edge.
    #[test]
    fn peek_slivers_cover_the_end_sliver_and_clip_a_half_visible_column() {
        let area = rect(0, 0, 3840, 2000);
        let at = |raw| peek_slivers(area, 8, 48, false, raw).collect::<Vec<RECT>>();
        // An end sliver (2 * peek wide, strip_base) is all Astur's.
        let l = at(rect(-1764, 8, 96, 1992));
        let r = at(rect(3744, 8, 5604, 1992));
        assert_eq!(l, [rect(0, 8, 96, 1992)]);
        assert_eq!(r, [rect(3744, 8, 3840, 1992)]);
        // A middle-of-strip sliver (peek wide) too.
        assert_eq!(at(rect(-1812, 8, 48, 1992)), [rect(0, 8, 48, 1992)]);
        // Half visible (scroll_center = always): only the 104 px band.
        assert_eq!(at(rect(-900, 8, 960, 1992)), [rect(0, 8, 104, 1992)]);
        assert_eq!(at(rect(2900, 8, 4760, 1992)), [rect(3736, 8, 3840, 1992)]);
        assert!(at(rect(500, 8, 2360, 1992)).is_empty());
        // Peek 0: no region at all.
        let none = peek_slivers(area, 8, 0, false, rect(-900, 8, 24, 1992));
        assert_eq!(none.count(), 0);
        // Vertical: the top and bottom bands.
        let v: Vec<RECT> = peek_slivers(area, 8, 48, true, rect(8, -1764, 3832, 96)).collect();
        assert_eq!(v, [rect(8, 0, 3832, 96)]);
        // The hook finds the whole end sliver, nothing past it.
        peek_publish(&[(l[0], 7), (r[0], 9)]);
        assert_eq!(peek_at(POINT { x: 10, y: 20 }), 7);
        assert_eq!(peek_at(POINT { x: 95, y: 20 }), 7, "all 96 px");
        assert_eq!(peek_at(POINT { x: 3800, y: 20 }), 9);
        assert_eq!(peek_at(POINT { x: 96, y: 20 }), 0, "right edge is outside");
        assert_eq!(peek_at(POINT { x: 10, y: 4 }), 0, "gap above the tile");
        peek_publish(&[]);
        assert_eq!(peek_at(POINT { x: 10, y: 20 }), 0);
    }

    #[test]
    fn column_steps_clamp_and_start_from_outside_the_strip() {
        assert_eq!(column_target(Some(1), 1, 3), Some(2));
        assert_eq!(column_target(Some(1), -5, 3), Some(0), "clamped");
        assert_eq!(column_target(Some(2), 1, 3), None, "strip end");
        assert_eq!(column_target(Some(0), -1, 3), None);
        assert_eq!(column_target(Some(1), 0, 3), None);
        assert_eq!(column_target(None, 1, 3), Some(0));
        assert_eq!(column_target(None, -1, 3), Some(2));
        assert_eq!(column_target(None, 1, 0), None, "empty strip");
    }

    #[test]
    fn a_drop_picks_the_window_quarter_its_own_slot_a_gap_or_a_strip_end() {
        let view = rect(0, 0, 1920, 1080);
        let t = Some((A, rect(400, 0, 800, 1080)));
        let at = |x, y, own| drop_zone(POINT { x, y }, t, own, view, &[], &[]);
        assert_eq!(at(450, 500, None), Some(DropAt::Before(A)));
        assert_eq!(at(700, 500, None), Some(DropAt::After(A)));
        assert_eq!(at(799, 500, None), Some(DropAt::After(A)));
        assert_eq!(at(600, 500, None), Some(DropAt::Below(A)));
        let none = |x, own| drop_zone(POINT { x, y: 500 }, None, own, view, &[], &[]);
        assert_eq!(none(100, None), Some(DropAt::First));
        assert_eq!(none(1500, None), Some(DropAt::Last));
        // Back in its own slot: stay put, never a reorder.
        assert_eq!(none(1500, Some(rect(1000, 0, 1900, 1080))), None);
        assert_eq!(
            none(100, Some(rect(1000, 0, 1900, 1080))),
            Some(DropAt::First)
        );
        // In a gap between on-screen tiles B | C (D off screen): the slot
        // between them, from the nearer side; past the outermost, an end.
        let tiles = [
            (B, rect(8, 8, 956, 1072)),
            (C, rect(964, 8, 1912, 1072)),
            (D, rect(1920, 8, 2868, 1072)),
        ];
        let gap = |x, y| drop_zone(POINT { x, y }, None, None, view, &tiles, &[]);
        assert_eq!(gap(958, 500), Some(DropAt::After(B)));
        assert_eq!(gap(962, 500), Some(DropAt::Before(C)));
        assert_eq!(gap(500, 2), Some(DropAt::Below(B)), "above the middle of B");
        assert_eq!(gap(1915, 500), Some(DropAt::Last));
        assert_eq!(gap(3, 500), Some(DropAt::First));
        // A stacked column B over C: under C = below C, between them = below B.
        let stack = [(B, rect(8, 8, 956, 536)), (C, rect(8, 544, 956, 1072))];
        let st = |y| drop_zone(POINT { x: 500, y }, None, None, view, &stack, &[]);
        assert_eq!(st(1076), Some(DropAt::Below(C)));
        assert_eq!(st(542), Some(DropAt::Below(B)));
        assert_eq!(st(2), Some(DropAt::Below(B)));
        // Its own slot still wins over the gap rule.
        let own = Some(rect(8, 8, 956, 1072));
        assert_eq!(
            drop_zone(POINT { x: 500, y: 500 }, None, own, view, &tiles, &[]),
            None
        );
        // Vertical (R8): the caller transposes, so a row's top quarter is a
        // new row above it, its middle joins it.
        let row = Some((A, transpose(rect(0, 400, 1920, 800))));
        let v = |y| drop_zone(POINT { x: y, y: 900 }, row, None, transpose(view), &[], &[]);
        assert_eq!(v(450), Some(DropAt::Before(A)));
        assert_eq!(v(600), Some(DropAt::Below(A)));
        assert_eq!(v(790), Some(DropAt::After(A)));
        // A vertical strip that fits is top-aligned: below its last row is
        // the end, even above the view's middle.
        let rows = [
            (B, transpose(rect(0, 8, 1920, 108))),
            (C, transpose(rect(0, 116, 1920, 216))),
        ];
        let below = POINT { x: 300, y: 900 };
        assert_eq!(
            drop_zone(below, None, None, transpose(view), &rows, &[]),
            Some(DropAt::Last)
        );
        // A tabbed column [A, B] showing B: its tab bar answers for B, but
        // A still answers when it is the only candidate (B being dragged).
        let tab = rect(8, 48, 956, 1072);
        let bar = POINT { x: 500, y: 20 };
        assert_eq!(
            drop_zone(bar, None, None, view, &[(A, tab), (B, tab)], &[A]),
            Some(DropAt::Below(B))
        );
        assert_eq!(
            drop_zone(bar, None, None, view, &[(A, tab)], &[A]),
            Some(DropAt::Below(A))
        );
    }

    #[test]
    fn a_dropped_window_lands_in_its_zone_without_splitting_a_column() {
        // [A] [B C] [D], F floating between.
        let fresh = || {
            let mut ws = strip_ws(&[A, F, B, C, D], &[(B, 1), (C, 1)]);
            ws.floating = vec![F];
            ws.strip.weights.insert(B, 0.3);
            ws.focused = A;
            ws
        };
        let t = [A, B, C, D];
        const E: isize = 0xE;
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Before(C)));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![E], vec![B, C], vec![D]]);
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::After(B)));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B, C], vec![E], vec![D]]);
        // Below joins the column right under the target, heights equal again.
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Below(B)));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B, E, C], vec![D]]);
        assert!(ws.strip.weights.is_empty());
        // A lone target becomes a column of two.
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Below(D)));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B, C], vec![D, E]]);
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::First));
        assert_eq!(cols_of(&ws), vec![vec![E], vec![A], vec![B, C], vec![D]]);
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Last));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![B, C], vec![D], vec![E]]);
        // No zone (or an index): right of the focused column, the default.
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Index(0)));
        assert_eq!(cols_of(&ws), vec![vec![A], vec![E], vec![B, C], vec![D]]);
        // Right after the column's last window, so the floating one between
        // columns keeps its place in the order.
        assert_eq!(ws.windows, vec![A, E, F, B, C, D]);
        // A target that left the strip meanwhile: the end, nothing lost.
        let mut ws = fresh();
        ws.insert_in_strip(&t, E, Some(DropAt::Below(0x99)));
        assert_eq!(ws.windows.last(), Some(&E));
    }

    #[test]
    fn a_resize_release_reports_only_the_edges_that_moved() {
        // Window rects carry 7 px invisible borders around the visible slot.
        let slot = rect(100, 8, 1000, 1072);
        let placed = rect(93, 8, 1007, 1079);
        let moved = |l, t, r, b| strip_resize(rect(l, t, r, b), placed, slot);
        assert_eq!(moved(93, 8, 1207, 1079), (Some(1100), None), "wider");
        assert_eq!(moved(93, 208, 1007, 1079), (None, Some(864)), "shorter");
        assert_eq!(moved(93, 8, 1009, 1079), (None, None), "within the slop");
        assert_eq!(moved(-7, 8, 1007, 879), (Some(1000), Some(864)));
    }

    #[test]
    fn the_bar_shows_the_focused_column_of_a_scrolling_strip() {
        assert_eq!(scroll_label("scrolling", Some(1), 5), "scrolling 2/5");
        let l = "scrolling";
        assert_eq!(scroll_label(l, None, 3), "scrolling -/3", "focus floating");
        assert_eq!(scroll_label(l, None, 0), "scrolling");
        let v = "scrolling_vertical";
        assert_eq!(scroll_label(v, Some(0), 2), "vertical 1/2");
        assert_eq!(scroll_label(v, None, 0), "scrolling_vertical");
    }

    #[test]
    fn only_a_tile_wholly_on_its_monitor_is_full() {
        let left = rect(0, 0, 1920, 1080);
        let right = rect(1920, 0, 3840, 1080);
        let map = PlaceMap {
            own: Some(left),
            others: vec![right],
            all: vec![left, right],
            hidden: vec![B],
        };
        assert_eq!(map.vis(A, rect(100, 8, 1000, 1072)), Vis::Full);
        assert_eq!(map.vis(A, rect(-500, 8, 400, 1072)), Vis::Peek);
        assert_eq!(map.vis(A, rect(1500, 8, 2400, 1072)), Vis::Park);
        assert_eq!(
            map.vis(B, rect(100, 8, 1000, 1072)),
            Vis::Park,
            "hidden tab"
        );
        // Off scrolling every tile is Full, wherever it is.
        assert_eq!(
            PlaceMap::default().vis(A, rect(-500, 8, 400, 1072)),
            Vis::Full
        );
    }

    // ---- bar visuals (batch 20, BAR-3 / BAR-9 / BAR-19) -------------------------

    #[test]
    fn a_retargeted_pill_slide_starts_where_the_highlight_is() {
        use std::time::Duration;
        let t0 = Instant::now();
        let a = PillAnim {
            from: 0.0,
            to_i: 4,
            start: t0,
        };
        let mid = t0 + Duration::from_millis(80); // half of PILL_ANIM_MS
        let (before, arrived) = pill_pos(&a, mid);
        assert!(!arrived && before > 0.0 && before < 4.0);
        // Alt+5 then Alt+2 mid-slide: the new slide begins exactly where the
        // highlight was, not back at update_bar's previous target (4).
        let b = pill_retarget(Some(&a), 4, 1, mid);
        assert_eq!(b.from, before);
        assert_eq!(pill_pos(&b, mid), (before, false));
        // Same curve and duration, ending on the new target.
        let (end, done) = pill_pos(&b, mid + Duration::from_millis(160));
        assert!(done && (end - 1.0).abs() < 1e-9);
        // A finished slide, or none, starts from the previous target as before.
        let late = pill_retarget(Some(&a), 4, 2, t0 + Duration::from_millis(200));
        assert_eq!(late.from, 4.0);
        assert_eq!(pill_retarget(None, 3, 5, t0).from, 3.0);
    }

    #[test]
    fn a_rename_refreshes_the_bar_of_any_monitor_showing_that_window() {
        let slots = [
            AtomicIsize::new(0x10),
            AtomicIsize::new(0x20),
            AtomicIsize::new(0),
        ];
        // Monitor 2's title while the user types on monitor 1: the case the
        // foreground-only filter left stale. A slot hit never asks for fg.
        assert!(namechange_forward(
            0x20,
            || unreachable!("slot matched"),
            &slots
        ));
        // The foreground window still counts (the only test past MAX_BARS).
        assert!(namechange_forward(0x30, || 0x30, &slots));
        // Shown nowhere and not foreground: kept off the manager queue.
        assert!(!namechange_forward(0x40, || 0x10, &slots));
        // An empty slot (0) never matches a null handle.
        assert!(!namechange_forward(0, || 0, &slots));
    }

    #[test]
    fn only_a_fullscreen_app_snaps_the_bar_hidden_and_never_under_the_pointer() {
        assert!(bar_snap_hide(true, false, false));
        // The pointer is on the bar or its reveal strip: the timer decides.
        assert!(!bar_snap_hide(true, false, true));
        // Configured auto-hide keeps its slide; no auto-hide, nothing to do.
        assert!(!bar_snap_hide(true, true, false));
        assert!(!bar_snap_hide(false, true, false));
        assert!(!bar_snap_hide(false, false, false));

        let strip = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 2,
        };
        let over = |x, y| bar_cursor_over(POINT { x, y }, 0, 1920, 100, 30, 8, strip);
        assert!(over(10, 110), "on the bar");
        assert!(over(10, 92) && over(10, 137), "inside the grab slack");
        assert!(!over(10, 91) && !over(10, 138));
        assert!(!over(1920, 110), "right edge is exclusive");
        assert!(over(1919, 1), "in the reveal strip");

        // Snap parks a new bar hidden in one step, and later rebuilds keep it
        // there (progress 1) through a geometry change.
        let geo = AhBar {
            x: 0,
            w: 1920,
            h: 30,
            y_shown: 0,
            y_hidden: -32,
            y_cur: 0.0,
            shown: true,
            strip,
            tol: 8,
        };
        let (snapped, fresh) = (-0x5eed_0001, -0x5eed_0002); // never a real bar hwnd
        assert_eq!(ah_bar_update(snapped, &geo, true), (-32, false));
        assert_eq!(ah_bar_update(snapped, &geo, false), (-32, false));
        let taller = AhBar {
            h: 40,
            y_hidden: -42,
            ..geo
        };
        assert_eq!(ah_bar_update(snapped, &taller, false), (-42, false));
        // Without a snap a new bar starts shown, as it always did.
        assert_eq!(ah_bar_update(fresh, &geo, false), (0, true));
        if let Some(m) = AH_BARS.lock().unwrap().as_mut() {
            m.remove(&snapped);
            m.remove(&fresh);
        }
    }

    #[test]
    fn a_launch_command_reaches_cmd_verbatim_so_arguments_work() {
        // #16: std quoted each of these whole (inner quotes as \"), and
        // `start` took the whole text for one program name.
        assert_eq!(
            start_line("wt -p Ubuntu", false),
            r#"start "" wt -p Ubuntu"#
        );
        assert_eq!(
            start_line(r#"explorer.exe "rio.exe""#, false),
            r#"start "" explorer.exe "rio.exe""#
        );
        assert_eq!(
            start_line(r#""C:\Program Files\Rio\rio.exe" --flag"#, false),
            r#"start "" "C:\Program Files\Rio\rio.exe" --flag"#
        );
        assert_eq!(start_line("wt", false), r#"start "" wt"#);
        assert_eq!(start_line("http://", false), r#"start "" http://"#);
        // A bare existing path with spaces is quoted whole, as std did, so it
        // still opens rather than running `C:\Program` with arguments.
        assert_eq!(
            start_line(r"C:\Program Files\Rio\rio.exe", true),
            r#"start "" "C:\Program Files\Rio\rio.exe""#
        );
        // The probe sees the path cmd will run: %VAR%s expanded, an unset,
        // empty or invalid name kept as written (std::env::var may panic on
        // the last two, and panic = abort).
        let pf = |n: &str| (n == "PF").then(|| r"C:\Program Files".to_string());
        assert_eq!(
            expand_env(r"%PF%\Mozilla Firefox\firefox.exe", pf),
            r"C:\Program Files\Mozilla Firefox\firefox.exe"
        );
        assert_eq!(expand_env("50% %NOPE% x", pf), "50% %NOPE% x");
        assert_eq!(
            expand_env("a%%b%=x%c%PF%", pf),
            r"a%%b%=x%cC:\Program Files"
        );
        assert_eq!(expand_env("100%", pf), "100%");
        // The only typed text that can reach cmd (a `cmd:` web-search
        // template) is URL-encoded first: no cmd operator, quote or space
        // survives it.
        let q = url_encode(r#"a & b | c < d > e ^ f "g" (h)"#);
        assert!(!q.contains(|c: char| "&|<>^\"() ".contains(c)), "{q}");
    }

    #[test]
    fn plain_commands_skip_cmd_and_shell_syntax_keeps_it() {
        // #30: a plain command goes to ShellExecuteEx as (program, args).
        assert_eq!(
            split_command("wt -p Ubuntu", false),
            Some(("wt", "-p Ubuntu"))
        );
        assert_eq!(
            split_command(r#""C:\Program Files\Rio\rio.exe"  --flag"#, false),
            Some((r"C:\Program Files\Rio\rio.exe", "--flag"))
        );
        assert_eq!(
            split_command(r"C:\Program Files\Rio\rio.exe", true),
            Some((r"C:\Program Files\Rio\rio.exe", ""))
        );
        assert_eq!(split_command("http://", false), Some(("http://", "")));
        assert_eq!(
            split_command("ms-settings:sound", false),
            Some(("ms-settings:sound", ""))
        );
        assert_eq!(
            split_command("NOTEPAD.EXE a.txt", false),
            Some(("NOTEPAD.EXE", "a.txt"))
        );
        // Only cmd can run these: the old `cmd /C start` path, unchanged.
        for shell in [
            "a & b",
            "dir | more",
            "x > out.txt",
            "a ^& b",
            r#""C:\Program Files\x.exe --flag"#,
            "/min notepad",
            r#""" notepad"#,
            // cmd's own variables, which expand_env leaves alone.
            "wt -d %CD%",
            r"notepad C:\n\%DATE:~-4%.txt",
            // `start` keeps a .bat open (cmd /K) and zone-prompts a document.
            r#""C:\VS\VsDevCmd.bat" -arch=x64"#,
            "devshell.CMD",
            r"C:\Users\me\Downloads\x.hta",
        ] {
            assert_eq!(split_command(shell, false), None, "{shell}");
        }
        assert_eq!(split_command(r"C:\VS\VsDevCmd.bat", true), None);
        // A bare name that exists only in the cwd (a `wezterm` folder):
        // `start` runs a PATH wezterm.exe first.
        assert_eq!(split_command("wezterm", true), None);
    }

    #[test]
    fn exit_unhook_runs_once_and_only_on_the_hook_thread() {
        // The only test that touches the hook statics. Fake handles (tests
        // install no hooks), with uniqueness bits set so they can never name
        // a real object in this session: UnhookWindowsHookEx just fails.
        MOUSE_HOOK_H.store(0x7FFE_0001, Ordering::Relaxed);
        KBD_HOOK_H.store(0x7FFE_0002, Ordering::Relaxed);
        HOOK_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        std::thread::spawn(|| unsafe { unhook_input() })
            .join()
            .unwrap();
        assert_eq!(
            MOUSE_HOOK_H.load(Ordering::Relaxed),
            0x7FFE_0001,
            "another thread unhooked"
        );
        assert_eq!(
            KBD_HOOK_H.load(Ordering::Relaxed),
            0x7FFE_0002,
            "another thread unhooked"
        );
        unsafe { unhook_input() };
        assert_eq!(MOUSE_HOOK_H.load(Ordering::Relaxed), 0);
        assert_eq!(KBD_HOOK_H.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn border_recheck_runs_twice_after_the_last_focus_change_then_forgets() {
        let ms = std::time::Duration::from_millis;
        let t0 = Instant::now();
        let mut r = BorderRecheck::default();
        assert_eq!(r.wait(t0), None, "nothing owed: the plain wait");
        r.note(t0, 0, 0);
        assert_eq!(r.wait(t0), None, "no window, nothing owed");
        r.note(t0, 0xA, 0xB);
        // A second change inside the first one's delay: A lost focus first
        // and is still owed its border; the passes restart from the last.
        r.note(t0 + ms(100), 0xB, 0xC);
        assert_eq!(r.windows, [0xA, 0xB, 0xC]);
        assert_eq!(r.wait(t0 + ms(150)), Some(ms(100)));
        assert_eq!(r.wait(t0 + ms(300)), Some(ms(0)));
        r.ran();
        assert_eq!(r.wait(t0 + ms(300)), Some(ms(400)), "the late pass");
        r.ran();
        assert_eq!(r.wait(t0 + ms(900)), None);
        assert!(r.windows.is_empty());
    }

    #[test]
    fn reserved_alt_swallows_only_typing_editing_and_navigation_keys() {
        // D, 1, Delete, Backspace, F4, F12, Space, Enter, Esc, Left, Apps,
        // numpad 0, ';', OEM_102 (the ISO < > key): each would reach the app
        // as the bare key.
        for vk in [
            0x44, 0x31, 0x2E, 0x08, 0x73, 0x7B, 0x20, 0x0D, 0x1B, 0x25, 0x5D, 0x60, 0xBA, 0xE2,
        ] {
            assert!(swallow_unbound(vk), "{vk:#04x}");
        }
        // Tab (the Alt+Tab path), Win, PrintScreen, F13, Caps Lock, Pause,
        // volume up, play/pause, launch app 2: still reach the system.
        for vk in [0x09, 0x5B, 0x2C, 0x7C, 0x14, 0x13, 0xAF, 0xB3, 0xB7] {
            assert!(!swallow_unbound(vk), "{vk:#04x}");
        }
        // A modifier is never eaten: its swallowed key-up would stick it down.
        assert!((0..256)
            .filter(|&vk| is_modifier_vk(vk))
            .all(|vk| !swallow_unbound(vk)));
    }

    #[test]
    fn alt_drag_never_takes_a_shell_surface() {
        let utf16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let overlapped = 0x00CF_0000; // WS_OVERLAPPEDWINDOW
                                      // An app window drags, whatever its class.
        assert!(!never_dragged(overlapped, 0, &utf16("Chrome_WidgetWin_1")));
        assert!(!never_dragged(
            overlapped,
            0,
            &utf16("WinUIDesktopWin32WindowClass")
        ));
        // Quick Settings and friends: refused by style, as tiling does.
        assert!(never_dragged(
            0,
            WS_EX_TOOLWINDOW.0,
            &utf16("ControlCenterWindow")
        ));
        assert!(never_dragged(0, WS_EX_NOACTIVATE.0, &utf16("Anything")));
        // An app's captioned tool palette (OBS dock) still drags: refusing
        // it turned the Alt+press into a real click inside the app.
        let caption = 0x00C0_0000; // WS_CAPTION
        assert!(!never_dragged(
            caption,
            WS_EX_TOOLWINDOW.0,
            &utf16("Qt5QWindowToolSaveBits")
        ));
        // Start/Search, the taskbar and Astur's own surfaces: by class.
        assert!(never_dragged(
            overlapped,
            0,
            &utf16("Windows.UI.Core.CoreWindow")
        ));
        assert!(never_dragged(overlapped, 0, &utf16("Shell_TrayWnd")));
        assert!(never_dragged(overlapped, 0, &utf16("astur_slide")));
        assert!(never_dragged(overlapped, 0, &utf16("astur_bar")));
    }

    #[test]
    fn an_uncloak_retries_only_a_recent_show() {
        let mut slots = [(0isize, 0u64); 4];
        uncloak_retry_mark(&mut slots, 0x10, 1_000);
        assert!(uncloak_retry_live(&slots, 0x10, 500));
        // Expired, or never shown (a virtual-desktop switch): no retry.
        assert!(!uncloak_retry_live(&slots, 0x10, 1_000));
        assert!(!uncloak_retry_live(&slots, 0x20, 500));
        // Not consumed by a check: a frame may uncloak twice while starting.
        assert!(uncloak_retry_live(&slots, 0x10, 600));
        // A re-show refreshes its own slot instead of taking another.
        uncloak_retry_mark(&mut slots, 0x10, 5_000);
        assert_eq!(slots.iter().filter(|s| s.0 == 0x10).count(), 1);
        // Full: the soonest-expiring slot makes room.
        for (h, d) in [(0x20, 2_000), (0x30, 3_000), (0x40, 4_000)] {
            uncloak_retry_mark(&mut slots, h, d);
        }
        uncloak_retry_mark(&mut slots, 0x50, 6_000);
        assert!(!uncloak_retry_live(&slots, 0x20, 0));
        assert!(uncloak_retry_live(&slots, 0x10, 0));
        assert!(uncloak_retry_live(&slots, 0x50, 0));
    }

    #[test]
    fn a_revealing_unpark_never_hides_a_window_its_posted_show_shows() {
        let (hide, min, na) = (
            SW_HIDE.0 as u32,
            SW_SHOWMINNOACTIVE.0 as u32,
            SW_SHOWNA.0 as u32,
        );
        // Manager callers keep the state they read.
        assert_eq!(placement_show_cmd(false, true, false), hide);
        assert_eq!(placement_show_cmd(false, false, false), hide);
        assert_eq!(placement_show_cmd(true, true, false), min);
        assert_eq!(placement_show_cmd(true, false, false), na);
        // Exit restore and rescue (#19): their ShowWindowAsync may land after
        // the read, so a hidden read still ends shown, minimised or not.
        assert_eq!(placement_show_cmd(false, true, true), min);
        assert_eq!(placement_show_cmd(false, false, true), na);
        assert_eq!(placement_show_cmd(true, true, true), min);
        assert_eq!(placement_show_cmd(true, false, true), na);
    }
}
