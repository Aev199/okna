//! Native settings in the same executable. The modal dialog runs on its own
//! UI thread when opened from the tray, never on the window-manager hook loop.
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use astur_config::first_run::{parse_workspace_keys, FirstRunSettings, SettingsSnapshot};
use astur_config::{config_path, MainKey, StatusBar, WorkspaceAnchor, MAX_WORKSPACES};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    CheckDlgButton, IsDlgButtonChecked, BST_CHECKED, BST_UNCHECKED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DialogBoxParamW, EndDialog, GetCursorPos, GetDlgItem, GetDlgItemTextW, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, MessageBoxW, SendDlgItemMessageW, SetDlgItemTextW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindowAsync, CBN_SELCHANGE,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, GWLP_USERDATA, IDCANCEL, IDOK, MB_ICONERROR,
    MB_ICONINFORMATION, MB_OK, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_INITDIALOG, WM_NCDESTROY,
};

const RESOURCE: usize = 101;
const MODE: i32 = 2001;
const ANCHOR: i32 = 2002;
const COUNT: i32 = 2003;
const KEYS: i32 = 2004;
const MODIFIER: i32 = 2005;
const BAR: i32 = 2006;
const TILE: i32 = 2007;
const FOLLOW: i32 = 2008;
const LAUNCHER: i32 = 2009;
const PRESET: i32 = 2010;
const HELP: i32 = 2011;
const PROFILE: i32 = 2012;
const STATUS: i32 = 2013;
const TITLE: PCWSTR = w!("Настройки Okna");
const ANCHORS: [WorkspaceAnchor; 3] = [
    WorkspaceAnchor::Primary,
    WorkspaceAnchor::Left,
    WorkspaceAnchor::Right,
];
const BARS: [StatusBar; 4] = [
    StatusBar::Legacy,
    StatusBar::Off,
    StatusBar::Rsb,
    StatusBar::Yasb,
];

static GUI_OPEN: AtomicBool = AtomicBool::new(false);
static GUI_WINDOW: AtomicIsize = AtomicIsize::new(0);

pub(super) fn open_from_tray() {
    if GUI_OPEN.swap(true, Ordering::AcqRel) {
        let window = GUI_WINDOW.load(Ordering::Acquire);
        if window != 0 {
            unsafe {
                let hwnd = HWND(window as *mut _);
                let _ = ShowWindowAsync(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return;
    }
    if let Err(error) = std::thread::Builder::new()
        .name("okna-settings".into())
        .spawn(|| {
            run();
            GUI_OPEN.store(false, Ordering::Release);
        })
    {
        GUI_OPEN.store(false, Ordering::Release);
        crate::log_push(
            crate::LOG_ERROR,
            &format!("could not start Settings UI: {error}"),
        );
    }
}

/// No hooks or single-instance manager mutex: a user can configure the
/// portable profile before starting the window manager for the first time.
pub(super) fn run() -> bool {
    let settings = match SettingsSnapshot::read(
        config_path("ASTUR_CONFIG", "okna.conf"),
        config_path("ASTUR_NAVBAR", "navbar.conf"),
    ) {
        Ok(value) => value,
        Err(error) => {
            alert(&format!("Не удалось прочитать настройки.\r\n\r\n{error}"));
            return false;
        }
    };
    let result = unsafe {
        match GetModuleHandleW(None) {
            Ok(module) => DialogBoxParamW(
                HINSTANCE(module.0),
                PCWSTR(RESOURCE as *const u16),
                None,
                Some(dialog_proc),
                LPARAM((&settings as *const SettingsSnapshot) as isize),
            ),
            Err(_) => -1,
        }
    };
    if result == -1 {
        alert("Не удалось открыть окно настроек Okna.");
        return false;
    }
    true
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn alert(value: &str) {
    let value = wide(value);
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(value.as_ptr()), TITLE, MB_OK | MB_ICONERROR);
    }
}

unsafe fn put_text(hwnd: HWND, id: i32, value: &str) {
    let value = wide(value);
    let _ = SetDlgItemTextW(hwnd, id, PCWSTR(value.as_ptr()));
}

unsafe fn get_text(hwnd: HWND, id: i32) -> String {
    let length = GetDlgItem(hwnd, id).map_or(0, |control| GetWindowTextLengthW(control));
    let mut value = vec![0; length.max(0) as usize + 1];
    let n = GetDlgItemTextW(hwnd, id, &mut value) as usize;
    String::from_utf16_lossy(&value[..n])
}

unsafe fn populate(hwnd: HWND, id: i32, labels: &[&str]) {
    for label in labels {
        let value = wide(label);
        SendDlgItemMessageW(
            hwnd,
            id,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(value.as_ptr() as isize),
        );
    }
}

unsafe fn set_selection(hwnd: HWND, id: i32, index: usize) {
    SendDlgItemMessageW(hwnd, id, CB_SETCURSEL, WPARAM(index), LPARAM(0));
}

unsafe fn selection(hwnd: HWND, id: i32) -> Option<usize> {
    let value = SendDlgItemMessageW(hwnd, id, CB_GETCURSEL, WPARAM(0), LPARAM(0));
    usize::try_from(value.0).ok()
}

unsafe fn checkbox(hwnd: HWND, id: i32, checked: bool) {
    let _ = CheckDlgButton(hwnd, id, if checked { BST_CHECKED } else { BST_UNCHECKED });
}

unsafe fn checked(hwnd: HWND, id: i32) -> bool {
    IsDlgButtonChecked(hwnd, id) == BST_CHECKED.0
}

unsafe fn sync_controls(hwnd: HWND) {
    if let Ok(anchor) = GetDlgItem(hwnd, ANCHOR) {
        let _ = EnableWindow(anchor, selection(hwnd, MODE) == Some(0));
    }
}

unsafe fn fill_controls(hwnd: HWND, values: &FirstRunSettings) {
    set_selection(hwnd, MODE, usize::from(values.per_monitor));
    set_selection(
        hwnd,
        ANCHOR,
        ANCHORS
            .iter()
            .position(|&a| a == values.anchor)
            .unwrap_or(0),
    );
    put_text(hwnd, COUNT, &values.workspaces.to_string());
    put_text(hwnd, KEYS, &values.workspace_keys_text());
    set_selection(
        hwnd,
        MODIFIER,
        MainKey::ALL
            .iter()
            .position(|&m| m == values.modifier)
            .unwrap_or(0),
    );
    set_selection(
        hwnd,
        BAR,
        BARS.iter().position(|&b| b == values.bar).unwrap_or(0),
    );
    checkbox(hwnd, TILE, values.start_tiled);
    checkbox(hwnd, FOLLOW, values.cursor_follows_focus);
    checkbox(hwnd, LAUNCHER, values.launcher_enabled);
    sync_controls(hwnd);
}

unsafe fn read_controls(hwnd: HWND) -> Result<FirstRunSettings, String> {
    let count = get_text(hwnd, COUNT);
    let workspaces = count
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| (1..=MAX_WORKSPACES).contains(&n))
        .ok_or_else(|| format!("Число пространств должно быть от 1 до {MAX_WORKSPACES}."))?;
    let keys = parse_workspace_keys(&get_text(hwnd, KEYS))?;
    let choice_missing = || "Не выбрано значение в одном из списков.".to_string();
    Ok(FirstRunSettings {
        per_monitor: selection(hwnd, MODE).ok_or_else(choice_missing)? == 1,
        anchor: selection(hwnd, ANCHOR)
            .and_then(|i| ANCHORS.get(i))
            .copied()
            .ok_or_else(choice_missing)?,
        workspaces,
        keys,
        modifier: selection(hwnd, MODIFIER)
            .and_then(|i| MainKey::ALL.get(i))
            .copied()
            .ok_or_else(choice_missing)?,
        bar: selection(hwnd, BAR)
            .and_then(|i| BARS.get(i))
            .copied()
            .ok_or_else(choice_missing)?,
        start_tiled: checked(hwnd, TILE),
        cursor_follows_focus: checked(hwnd, FOLLOW),
        launcher_enabled: checked(hwnd, LAUNCHER),
    })
}

const HELP_TEXT: PCWSTR = w!(
    "Расположите два дисплея рядом в параметрах Windows и выберите «Два независимых экрана», если это ваш сценарий.\r\n\r\n\
     При выбранном пресете Win+Alt+1–4 переключает пространства справа, Win+Alt+6–9 — слева. Добавьте Shift к сочетанию, чтобы перенести активное окно. \
     Win+Alt+T включает или выключает тайлинг (2 колонки) только на текущем пространстве, не трогая остальные. \
     Win+Alt+S меняет местами все пространства между двумя мониторами. Win+Alt+пробел открывает поиск приложений. \
     Настройки не привязывают приложения к экранам.\r\n\r\n\
     Сохраните настройки и запустите Okna. После смены начального экрана в запущенной Okna перезапустите её. \
     Перед первым запуском закройте Astur и сохраните работу в открытых приложениях. \
     Чтобы вернуть окна и прекратить управление, выберите «Выход» в меню значка Okna."
);

unsafe fn move_near_pointer(hwnd: HWND) {
    let mut pointer = POINT::default();
    if GetCursorPos(&mut pointer).is_err() {
        return;
    }
    let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut bounds = RECT::default();
    if GetMonitorInfoW(monitor, &mut info).as_bool() && GetWindowRect(hwnd, &mut bounds).is_ok() {
        let area = info.rcWork;
        let x = area.left + ((area.right - area.left - (bounds.right - bounds.left)) / 2).max(0);
        let y = area.top + ((area.bottom - area.top - (bounds.bottom - bounds.top)) / 2).max(0);
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    match message {
        WM_INITDIALOG => {
            // DialogBoxParamW is synchronous: the settings snapshot lives
            // until this dialog closes. Callbacks only take shared borrows.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam.0);
            let snapshot = &*(lparam.0 as *const SettingsSnapshot);
            populate(
                hwnd,
                MODE,
                &["По номерам и экранам", "На каждом экране, по фокусу"],
            );
            populate(
                hwnd,
                ANCHOR,
                &["Основного монитора", "Левого монитора", "Правого монитора"],
            );
            populate(
                hwnd,
                MODIFIER,
                &[
                    "Левый Alt",
                    "Win",
                    "Alt (любой)",
                    "Ctrl + Win",
                    "Win + Alt",
                    "Caps Lock",
                ],
            );
            populate(
                hwnd,
                BAR,
                &["Встроенная", "Выключена", "RSB (внешняя)", "YASB (внешняя)"],
            );
            fill_controls(hwnd, snapshot.settings());
            put_text(hwnd, PROFILE, &snapshot.path().display().to_string());
            put_text(
                hwnd,
                STATUS,
                "Изменения схемы экранов применяются сразу после сохранения настроек.",
            );
            move_near_pointer(hwnd);
            GUI_WINDOW.store(hwnd.0 as isize, Ordering::Release);
            1
        }
        WM_COMMAND => {
            let control = (wparam.0 & 0xffff) as i32;
            let notification = (wparam.0 >> 16) as u32;
            if control == MODE && notification == CBN_SELCHANGE {
                sync_controls(hwnd);
                return 1;
            }
            if notification != 0 {
                return 0;
            }
            match control {
                id if id == IDOK.0 => {
                    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SettingsSnapshot;
                    if let Some(snapshot) = ptr.as_ref() {
                        match read_controls(hwnd).and_then(|values| snapshot.save(&values)) {
                            Ok(_) => {
                                let _ = EndDialog(hwnd, 1);
                            }
                            Err(reason) => put_text(hwnd, STATUS, &reason),
                        }
                    }
                    1
                }
                id if id == IDCANCEL.0 => {
                    let _ = EndDialog(hwnd, 0);
                    1
                }
                PRESET => {
                    fill_controls(hwnd, &FirstRunSettings::two_independent_displays());
                    put_text(
                        hwnd,
                        STATUS,
                        "Справа Alt+1–4, слева Alt+6–9. Пресет применится после сохранения.",
                    );
                    1
                }
                HELP => {
                    let _ = MessageBoxW(hwnd, HELP_TEXT, TITLE, MB_OK | MB_ICONINFORMATION);
                    1
                }
                _ => 0,
            }
        }
        WM_CLOSE => {
            let _ = EndDialog(hwnd, 0);
            1
        }
        WM_NCDESTROY => {
            GUI_WINDOW.store(0, Ordering::Release);
            0
        }
        _ => 0,
    }
}
