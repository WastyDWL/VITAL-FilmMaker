use super::*;

pub(super) const DURATION_CHANGED: u32 = WM_APP + 20;
const CLASS: &str = "VitalDurationDialog";
const PROP: &str = "VitalDurationDialogWindow";
const EDIT_ID: usize = 931;
const WIDTH: i32 = 452;
const HEIGHT: i32 = 272;
const VALUES: [f32; 6] = [5., 10., 15., 30., 60., 120.];
const APPLY: RECT = RECT {
    left: 226,
    top: 222,
    right: 434,
    bottom: 258,
};
const CANCEL: RECT = RECT {
    left: 18,
    top: 222,
    right: 214,
    bottom: 258,
};

/// Decimal seconds in either Russian or English input format.
fn parse_seconds(s: &str) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    (v.is_finite() && v > 0. && v <= 3600.).then_some(v)
}
fn fmt_seconds(v: f32) -> String {
    format!("{v}").replace('.', ",")
}
fn preset(i: usize) -> RECT {
    r(18 + (i % 3) as i32 * 141, 63 + (i / 3) as i32 * 37, 134, 31)
}

struct State {
    owner: HWND,
    edit: HWND,
    old_edit: WNDPROC,
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    error: bool,
}
impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.brush as HGDIOBJ);
            DeleteObject(self.regular as HGDIOBJ);
            DeleteObject(self.bold as HGDIOBJ);
        }
    }
}
unsafe fn state(hwnd: HWND) -> Option<&'static mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}
unsafe fn value(s: &State) -> Option<f32> {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(s.edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
    parse_seconds(&String::from_utf16_lossy(&buf[..len]))
}
unsafe fn apply(hwnd: HWND) {
    // Drop the borrowed state before DestroyWindow frees it.
    let action = {
        let Some(s) = state(hwnd) else { return };
        if let Some(v) = value(s) {
            Some((s.owner, v))
        } else {
            s.error = true;
            InvalidateRect(hwnd, null(), 0);
            SetFocus(s.edit);
            None
        }
    };
    if let Some((owner, v)) = action {
        if PostMessageW(owner, DURATION_CHANGED, 0, v.to_bits() as isize) != 0 {
            DestroyWindow(hwnd);
        }
    }
}
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let parent = GetParent(hwnd);
    if msg == WM_KEYDOWN && (wp == 0x0d || wp == 0x1b) {
        PostMessageW(parent, WM_KEYDOWN, wp, lp);
        return 0;
    }
    let old = state(parent).and_then(|s| s.old_edit);
    if old.is_some() {
        CallWindowProcW(old, hwnd, msg, wp, lp)
    } else {
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if !p.is_null() {
            let s = Box::from_raw(p);
            if GetPropW(s.owner, w(PROP).as_ptr()) == hwnd {
                RemovePropW(s.owner, w(PROP).as_ptr());
            }
            drop(s);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let Some(s) = state(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            fill(dc, r(0, 0, WIDTH, HEIGHT), BG);
            fill(dc, r(0, 0, WIDTH, 47), HEADER);
            txt(dc, s.bold, ACC, 18, 12, "Длительность монтажа");
            let current = value(s);
            for (i, v) in VALUES.iter().enumerate() {
                let b = preset(i);
                let selected = current.is_some_and(|x| (x - *v).abs() < 0.0001);
                rounded(
                    dc,
                    b,
                    if selected { SELECTED } else { CARD },
                    if selected { ACC } else { LINE },
                    7,
                );
                centered(
                    dc,
                    s.regular,
                    if selected { ACC } else { FG },
                    b,
                    &format!("{} сек", v),
                );
            }
            txt(dc, s.regular, SOFT, 18, 143, "Своя длительность (секунды)");
            rounded(
                dc,
                r(16, 164, 292, 34),
                LIST_BG,
                if s.error { GOLD } else { LINE },
                6,
            );
            txt(dc, s.regular, SOFT, 318, 173, "сек.");
            let caption = if s.error {
                "Введите число больше 0, не более 3600."
            } else {
                "Ключи и клипы за новым концом не удаляются."
            };
            clipped(
                dc,
                s.regular,
                if s.error { GOLD } else { SOFT },
                r(18, 198, 416, 20),
                caption,
            );
            rounded(dc, CANCEL, CARD, LINE, 7);
            centered(dc, s.regular, FG, CANCEL, "Отмена");
            rounded(dc, APPLY, ACC, ACC, 7);
            centered(dc, s.bold, INK, APPLY, "Применить");
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, FG);
            SetBkColor(dc, LIST_BG);
            s.brush as isize
        }
        WM_COMMAND if (wp & 0xffff) == EDIT_ID && (wp >> 16) as u16 == EN_CHANGE as u16 => {
            s.error = false;
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if hit(APPLY, x, y) {
                PostMessageW(hwnd, WM_KEYDOWN, 0x0d, 0);
            } else if hit(CANCEL, x, y) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else if let Some(i) = (0..VALUES.len()).find(|i| hit(preset(*i), x, y)) {
                let edit = s.edit;
                SetWindowTextW(edit, w(&fmt_seconds(VALUES[i])).as_ptr());
                SetFocus(edit);
                SendMessageW(edit, 0x00b1, 0, -1); // EM_SETSEL
            }
            0
        }
        WM_KEYDOWN if wp == 0x0d => {
            apply(hwnd);
            0
        }
        WM_KEYDOWN if wp == 0x1b => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub(super) unsafe fn open(owner: HWND, duration: f32) -> Result<HWND, String> {
    open_inner(owner, duration, true)
}
unsafe fn open_inner(owner: HWND, duration: f32, show: bool) -> Result<HWND, String> {
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        if show {
            ShowWindow(existing, SW_SHOWNORMAL);
            SetForegroundWindow(existing);
        }
        return Ok(existing);
    }
    let module = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: module,
        lpszClassName: w(CLASS).as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: app_icon(32),
        ..zeroed()
    });
    let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let ex = WS_EX_TOOLWINDOW;
    let mut a = r(0, 0, WIDTH, HEIGHT);
    AdjustWindowRectEx(&mut a, style, 0, ex);
    let mut o: RECT = zeroed();
    GetWindowRect(owner, &mut o);
    let ww = a.right - a.left;
    let hh = a.bottom - a.top;
    let hwnd = CreateWindowExW(
        ex,
        w(CLASS).as_ptr(),
        w("Vital Filmmaker | Длительность").as_ptr(),
        style,
        o.left + (o.right - o.left - ww) / 2,
        o.top + (o.bottom - o.top - hh) / 2,
        ww,
        hh,
        owner,
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        return Err("Не удалось открыть окно длительности".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let edit = CreateWindowExW(
        0,
        w("EDIT").as_ptr(),
        w(&fmt_seconds(duration)).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        22,
        169,
        280,
        24,
        hwnd,
        EDIT_ID as HMENU,
        module,
        null(),
    );
    if edit.is_null() {
        DestroyWindow(hwnd);
        return Err("Не удалось создать поле длительности".into());
    }
    let s = Box::new(State {
        owner,
        edit,
        old_edit: None,
        regular: font(14, 400),
        bold: font(17, 600),
        brush: CreateSolidBrush(LIST_BG),
        error: false,
    });
    SendMessageW(edit, WM_SETFONT, s.regular as usize, 1);
    SendMessageW(edit, 0x00c5, 24, 0); // EM_LIMITTEXT
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
    let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
    if let Some(s) = state(hwnd) {
        s.old_edit = if prev != 0 {
            std::mem::transmute(prev)
        } else {
            None
        };
    }
    SetPropW(owner, w(PROP).as_ptr(), hwnd);
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(edit);
        SendMessageW(edit, 0x00b1, 0, -1);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_modeless_duration_presets_and_delivery() {
        unsafe {
            let owner = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                800,
                600,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!owner.is_null());
            let dialog = open_inner(owner, 38., false).unwrap();
            assert_eq!(open_inner(owner, 38., false).unwrap(), dialog);
            let edit = state(dialog).unwrap().edit;
            let b = preset(2);
            let lp = (b.left + 5) as isize | (((b.top + 5) as isize) << 16);
            SendMessageW(dialog, WM_LBUTTONDOWN, 0, lp);
            assert_eq!(value(state(dialog).unwrap()), Some(15.));
            SetWindowTextW(edit, w("0").as_ptr());
            apply(dialog);
            assert!(state(dialog).unwrap().error);
            SetWindowTextW(edit, w("31,25").as_ptr());
            apply(dialog);
            assert_eq!(IsWindow(dialog), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut msg,
                    owner,
                    DURATION_CHANGED,
                    DURATION_CHANGED,
                    PM_REMOVE
                ),
                0
            );
            assert_eq!(f32::from_bits(msg.lParam as u32), 31.25);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            DestroyWindow(owner);
        }
    }
    #[test]
    fn decimal_duration_input() {
        for v in ["15", "30,5", "30.5", " 15,0 "] {
            assert!(parse_seconds(v).is_some());
        }
        assert_eq!(parse_seconds("30,5"), Some(30.5));
        for v in ["0", "-1", "NaN", "inf", "3601", "30,5.1", "abc"] {
            assert!(parse_seconds(v).is_none());
        }
    }
}
