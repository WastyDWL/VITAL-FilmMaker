use super::*;

pub(super) const AUDIO_FADES_CHANGED: u32 = WM_APP + 22;
pub(super) struct FadeChange {
    pub uid: u64,
    pub fade_in: f32,
    pub fade_out: f32,
}

const CLASS: &str = "VitalAudioFadesDialog";
const PROP: &str = "VitalAudioFadesDialogWindow";
const WIDTH: i32 = 600;
const HEIGHT: i32 = 284;
const EDIT_IDS: [usize; 2] = [961, 962];
const PRESETS: [f32; 8] = [0., 0.01, 0.05, 0.1, 0.25, 0.5, 1., 2.];
const LABELS: [&str; 8] = ["0", "0,01", "0,05", "0,1", "0,25", "0,5", "1", "2"];
const APPLY: RECT = RECT {
    left: 308,
    top: 244,
    right: 582,
    bottom: 274,
};
const CANCEL: RECT = RECT {
    left: 18,
    top: 244,
    right: 298,
    bottom: 274,
};

fn preset(row: usize, col: usize) -> RECT {
    r(18 + 71 * col as i32, 98 + 83 * row as i32, 65, 32)
}
fn input_box(row: usize) -> RECT {
    r(438, 61 + 83 * row as i32, 110, 30)
}
fn input_rect(row: usize) -> RECT {
    let a = input_box(row);
    r(
        a.left + 6,
        a.top + 5,
        a.right - a.left - 12,
        a.bottom - a.top - 8,
    )
}
fn parse_fade(s: &str, duration: f32) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    // Each fade is independent. A deliberately overlapping pair is allowed.
    (duration.is_finite() && duration > 0. && v.is_finite() && v >= 0. && v <= duration)
        .then_some(if v == 0. { 0. } else { v })
}
fn fmt_fade(v: f32) -> String {
    format!("{v}").replace('.', ",")
}
fn valid_initial(v: f32, duration: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0., duration)
    } else {
        0.
    }
}
#[derive(Clone, PartialEq)]
struct Source {
    uid: u64,
    name: String,
    duration: f32,
    fade_in: f32,
    fade_out: f32,
}
struct State {
    owner: HWND,
    edits: [HWND; 2],
    source: Source,
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    error: Option<usize>,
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
unsafe fn value(edit: HWND, duration: f32) -> Option<f32> {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    parse_fade(&String::from_utf16_lossy(&buf[..len]), duration)
}
unsafe fn write_field(edit: HWND, value: f32) {
    SetWindowTextW(edit, w(&fmt_fade(value)).as_ptr());
}
unsafe fn load_source(hwnd: HWND, source: Source) {
    let edits = {
        let Some(s) = state(hwnd) else { return };
        s.source = source.clone();
        s.error = None;
        s.edits
    };
    write_field(edits[0], source.fade_in);
    write_field(edits[1], source.fade_out);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn apply(hwnd: HWND) {
    let action = {
        let Some(s) = state(hwnd) else { return };
        let a = value(s.edits[0], s.source.duration);
        let b = value(s.edits[1], s.source.duration);
        match (a, b) {
            (Some(fade_in), Some(fade_out)) => Some((
                s.owner,
                FadeChange {
                    uid: s.source.uid,
                    fade_in,
                    fade_out,
                },
            )),
            _ => {
                s.error = Some(if a.is_none() { 0 } else { 1 });
                InvalidateRect(hwnd, null(), 0);
                None
            }
        }
    };
    if let Some((owner, change)) = action {
        let p = Box::into_raw(Box::new(change));
        if PostMessageW(owner, AUDIO_FADES_CHANGED, 0, p as isize) != 0 {
            DestroyWindow(hwnd);
        } else {
            drop(Box::from_raw(p));
            if let Some(s) = state(hwnd) {
                s.error = Some(2);
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }
}
unsafe fn draw_button(dc: HDC, s: &State, b: RECT, label: &str, selected: bool, enabled: bool) {
    rounded(
        dc,
        b,
        if selected {
            SELECTED
        } else if enabled {
            CARD
        } else {
            LIST_BG
        },
        if selected { ACC } else { LINE },
        7,
    );
    centered(
        dc,
        s.regular,
        if selected {
            ACC
        } else if enabled {
            FG
        } else {
            SOFT
        },
        b,
        label,
    );
}
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let parent = GetParent(hwnd);
    if msg == WM_KEYDOWN && (wp == 0x0d || wp == 0x1b) {
        PostMessageW(parent, WM_KEYDOWN, wp, lp);
        return 0;
    }
    let prev = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    let old: WNDPROC = if prev != 0 {
        std::mem::transmute(prev)
    } else {
        None
    };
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
            fill(dc, r(0, 0, WIDTH, 52), HEADER);
            txt(dc, s.bold, ACC, 18, 8, "Плавные переходы звука");
            let title = format!(
                "{} · длительность клипа: {} сек.",
                s.source.name,
                fmt_fade(s.source.duration)
            );
            clipped(dc, s.regular, SOFT, r(18, 30, 564, 20), &title);
            for row in 0..2 {
                let y = 68 + 83 * row as i32;
                let label = if row == 0 {
                    "Появление · Fade-in"
                } else {
                    "Затухание · Fade-out"
                };
                txt(dc, s.bold, FG, 18, y, label);
                txt(dc, s.regular, SOFT, 558, y, "сек.");
                let current = value(s.edits[row], s.source.duration);
                rounded(
                    dc,
                    input_box(row),
                    LIST_BG,
                    if s.error == Some(row) { GOLD } else { LINE },
                    6,
                );
                for i in 0..PRESETS.len() {
                    let enabled = PRESETS[i] <= s.source.duration;
                    let selected = current.is_some_and(|x| (x - PRESETS[i]).abs() < 0.000001);
                    draw_button(dc, s, preset(row, i), LABELS[i], selected, enabled);
                }
            }
            let caption = if s.error == Some(2) {
                "Не удалось отправить настройки в проект.".into()
            } else if s.error.is_some() {
                format!("Введите от 0 до {} секунд.", fmt_fade(s.source.duration))
            } else {
                "0 — без обработки. Значения задаются только вручную.".into()
            };
            clipped(
                dc,
                s.regular,
                if s.error.is_some() { GOLD } else { SOFT },
                r(18, 216, 564, 24),
                &caption,
            );
            draw_button(dc, s, CANCEL, "Отмена", false, true);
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
        WM_COMMAND
            if EDIT_IDS.contains(&(wp & 0xffff)) && (wp >> 16) as u16 == EN_CHANGE as u16 =>
        {
            s.error = None;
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
            } else {
                let cell = (0..2).find_map(|row| {
                    (0..PRESETS.len())
                        .find(|col| hit(preset(row, *col), x, y))
                        .map(|col| (row, col))
                });
                if let Some((row, col)) = cell {
                    if PRESETS[col] <= s.source.duration {
                        let edit = s.edits[row];
                        write_field(edit, PRESETS[col]);
                        SetFocus(edit);
                        SendMessageW(edit, 0x00b1, 0, -1);
                    }
                }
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
pub(super) unsafe fn close(owner: HWND) {
    let hwnd = GetPropW(owner, w(PROP).as_ptr());
    if !hwnd.is_null() && IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    } else if !hwnd.is_null() {
        RemovePropW(owner, w(PROP).as_ptr());
    }
}
pub(super) unsafe fn open(
    owner: HWND,
    uid: u64,
    name: &str,
    duration: f32,
    fade_in: f32,
    fade_out: f32,
) -> Result<HWND, String> {
    open_inner(owner, uid, name, duration, fade_in, fade_out, true)
}
unsafe fn open_inner(
    owner: HWND,
    uid: u64,
    name: &str,
    duration: f32,
    fade_in: f32,
    fade_out: f32,
    show: bool,
) -> Result<HWND, String> {
    if !duration.is_finite() || duration <= 0. {
        return Err("У звукового клипа нет положительной длительности.".into());
    }
    let source = Source {
        uid,
        name: name.into(),
        duration,
        fade_in: valid_initial(fade_in, duration),
        fade_out: valid_initial(fade_out, duration),
    };
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        if state(existing).is_some_and(|s| s.source != source) {
            load_source(existing, source);
        }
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
        w("Vital Filmmaker | Fade-in / Fade-out").as_ptr(),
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
        return Err("Не удалось открыть окно плавных переходов.".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let mut edits = [null_mut(); 2];
    for i in 0..2 {
        let b = input_rect(i);
        edits[i] = CreateWindowExW(
            0,
            w("EDIT").as_ptr(),
            w("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            hwnd,
            EDIT_IDS[i] as HMENU,
            module,
            null(),
        );
        if edits[i].is_null() {
            DestroyWindow(hwnd);
            return Err("Не удалось создать числовое поле.".into());
        }
    }
    let s = Box::new(State {
        owner,
        edits,
        source: source.clone(),
        regular: font(14, 400),
        bold: font(17, 600),
        brush: CreateSolidBrush(LIST_BG),
        error: None,
    });
    for edit in edits {
        SendMessageW(edit, WM_SETFONT, s.regular as usize, 1);
        SendMessageW(edit, 0x00c5, 24, 0);
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
    for edit in edits {
        let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
        SetWindowLongPtrW(edit, GWLP_USERDATA, prev);
    }
    SetPropW(owner, w(PROP).as_ptr(), hwnd);
    load_source(hwnd, source);
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(edits[0]);
        SendMessageW(edits[0], 0x00b1, 0, -1);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fade_input_and_presets() {
        for (s, v) in [("0", 0.), ("0,01", 0.01), (" 0.125 ", 0.125), ("1", 1.)] {
            assert_eq!(parse_fade(s, 1.), Some(v));
        }
        for s in ["-1", "1.0001", "NaN", "inf", "x", "0,1.2"] {
            assert!(parse_fade(s, 1.).is_none());
        }
        assert!(parse_fade("0", 0.).is_none());
    }
    #[test]
    fn fade_layout_and_label_width() {
        let buttons: Vec<_> = (0..2)
            .flat_map(|row| (0..8).map(move |i| (preset(row, i), LABELS[i])))
            .chain([(CANCEL, "Отмена"), (APPLY, "Применить")])
            .collect();
        let rects: Vec<_> = buttons
            .iter()
            .map(|(r, _)| *r)
            .chain((0..2).map(input_box))
            .collect();
        for (i, a) in rects.iter().enumerate() {
            assert!(a.left >= 0 && a.top >= 52 && a.right <= WIDTH && a.bottom <= HEIGHT);
            for b in rects.iter().skip(i + 1) {
                assert!(
                    a.right <= b.left
                        || b.right <= a.left
                        || a.bottom <= b.top
                        || b.bottom <= a.top
                );
            }
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let f = font(14, 400);
            let old = SelectObject(dc, f as HGDIOBJ);
            for (r, label) in buttons {
                let t = w(label);
                let mut sz: SIZE = zeroed();
                assert_ne!(
                    GetTextExtentPoint32W(dc, t.as_ptr(), (t.len() - 1) as i32, &mut sz),
                    0
                );
                assert!(
                    sz.cx + 6 <= r.right - r.left && sz.cy <= r.bottom - r.top,
                    "{label}"
                );
            }
            SelectObject(dc, old);
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
        }
    }
    #[test]
    fn native_modeless_audio_fades_validation_delivery_and_close() {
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
            let hwnd = open_inner(owner, 7, "audio", 0.3, 0., 0., false).unwrap();
            let edits = state(hwnd).unwrap().edits;
            let click = |b: RECT| {
                let lp = (b.left + 5) as isize | (((b.top + 5) as isize) << 16);
                SendMessageW(hwnd, WM_LBUTTONDOWN, 0, lp);
            };
            assert_eq!(value(edits[0], 0.3), Some(0.));
            click(preset(0, 7));
            assert_eq!(value(edits[0], 0.3), Some(0.)); // disabled 2s
            click(preset(0, 2));
            assert_eq!(value(edits[0], 0.3), Some(0.05));
            assert_eq!(
                open_inner(owner, 7, "audio", 0.3, 0., 0., false).unwrap(),
                hwnd
            );
            assert_eq!(value(edits[0], 0.3), Some(0.05)); // draft preserved
            assert_eq!(
                open_inner(owner, 8, "other", 1., 0.1, 0.2, false).unwrap(),
                hwnd
            );
            assert_eq!(value(edits[0], 1.), Some(0.1));
            assert_eq!(value(edits[1], 1.), Some(0.2));
            SetWindowTextW(edits[1], w("1.1").as_ptr());
            apply(hwnd);
            assert_eq!(state(hwnd).unwrap().error, Some(1));
            SetWindowTextW(edits[0], w("0,125").as_ptr());
            SetWindowTextW(edits[1], w("0,95").as_ptr());
            apply(hwnd);
            assert_eq!(IsWindow(hwnd), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut msg,
                    owner,
                    AUDIO_FADES_CHANGED,
                    AUDIO_FADES_CHANGED,
                    PM_REMOVE
                ),
                0
            );
            let res = *Box::from_raw(msg.lParam as *mut FadeChange);
            assert_eq!(res.uid, 8);
            assert_eq!(res.fade_in, 0.125);
            assert_eq!(res.fade_out, 0.95);
            let hwnd = open_inner(owner, 9, "close", 2., 0., 0., false).unwrap();
            close(owner);
            assert_eq!(IsWindow(hwnd), 0);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            assert_eq!(
                PeekMessageW(
                    &mut msg,
                    owner,
                    AUDIO_FADES_CHANGED,
                    AUDIO_FADES_CHANGED,
                    PM_REMOVE
                ),
                0
            );
            DestroyWindow(owner);
        }
    }
}
