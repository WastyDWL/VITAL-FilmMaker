use super::*;
use vital_filmmaker::environment::Environment;

pub(super) const ENVIRONMENT_CHANGED: u32 = WM_APP + 21;
const CLASS: &str = "VitalEnvironmentDialog";
const PROP: &str = "VitalEnvironmentDialogWindow";
const WIDTH: i32 = 640;
const HEIGHT: i32 = 530;
const EDIT_IDS: [usize; 3] = [941, 942, 943];
const PRESETS: [u16; 4] = [390, 720, 1170, 1380];
const PRESET_LABELS: [&str; 4] = ["06:30", "12:00", "19:30", "23:00"];
const WEATHER: [&str; 3] = ["Ясно", "Пасмурно", "Облачно"];
const RAIN: [&str; 4] = ["Авто", "Нет", "Слабый", "Сильный"];
const FOG: [&str; 3] = ["Оригинал", "Без тумана", "Своё расстояние"];
const SKY: [&str; 11] = [
    "Авто", "Sky00", "Sky01", "Sky02", "Sky03", "Sky04", "Sky05", "Sky06", "Sky07", "Sky08",
    "Sky09",
];
const APPLY: RECT = RECT {
    left: 350,
    top: 486,
    right: 620,
    bottom: 520,
};
const CANCEL: RECT = RECT {
    left: 20,
    top: 486,
    right: 340,
    bottom: 520,
};
fn preset(i: usize) -> RECT {
    r(148 + 119 * i as i32, 85, 111, 32)
}
fn weather(i: usize) -> RECT {
    r(18 + i as i32 * 204, 151, 196, 32)
}
fn sky(i: usize) -> RECT {
    r(18 + (i % 6) as i32 * 102, 218 + (i / 6) as i32 * 36, 94, 29)
}
fn rain(i: usize) -> RECT {
    r(18 + i as i32 * 153, 318, 145, 32)
}
fn fog(i: usize) -> RECT {
    r(18 + i as i32 * 204, 383, 196, 32)
}
fn edit_box(i: usize) -> RECT {
    match i {
        0 => r(18, 85, 116, 32),
        1 => r(88, 433, 174, 28),
        _ => r(352, 433, 174, 28),
    }
}
fn edit_rect(i: usize) -> RECT {
    let a = edit_box(i);
    r(
        a.left + 6,
        a.top + 6,
        a.right - a.left - 12,
        a.bottom - a.top - 10,
    )
}

fn parse_minute(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let h = h.parse::<u16>().ok()?;
    let m = m.parse::<u16>().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn fmt_minute(v: u16) -> String {
    let v = v.min(1439);
    format!("{:02}:{:02}", v / 60, v % 60)
}
fn parse_distance(s: &str) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    (v.is_finite() && (0. ..=100000.).contains(&v)).then_some(v)
}
fn parse_fog(a: &str, b: &str) -> Option<(f32, f32)> {
    let a = parse_distance(a)?;
    let b = parse_distance(b)?;
    (a < b).then_some((a, b))
}
fn fmt_distance(v: f32) -> String {
    format!("{v}").replace('.', ",")
}
fn equal(a: Environment, b: Environment) -> bool {
    a.minute == b.minute
        && a.sky == b.sky
        && a.weather == b.weather
        && a.rain == b.rain
        && a.fog == b.fog
        && a.fog_start.to_bits() == b.fog_start.to_bits()
        && a.fog_end.to_bits() == b.fog_end.to_bits()
}
struct State {
    owner: HWND,
    edits: [HWND; 3],
    setting: Environment,
    source: Environment,
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    error: Option<&'static str>,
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
unsafe fn edit_value(edit: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..len])
}
unsafe fn write_field(edit: HWND, value: &str) {
    SetWindowTextW(edit, w(value).as_ptr());
}
unsafe fn update_mode(hwnd: HWND, mode: u8, edits: [HWND; 3]) {
    // Use real edit enable state. Disabled inputs retain their original values.
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(edits[1], (mode == 2) as i32);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(edits[2], (mode == 2) as i32);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn load_setting(hwnd: HWND, value: Environment) {
    let edits = {
        let Some(s) = state(hwnd) else { return };
        s.setting = value;
        s.source = value;
        s.error = None;
        s.edits
    };
    write_field(edits[0], &fmt_minute(value.minute));
    write_field(edits[1], &fmt_distance(value.fog_start));
    write_field(edits[2], &fmt_distance(value.fog_end));
    update_mode(hwnd, value.fog, edits);
}
unsafe fn apply(hwnd: HWND) {
    // Finish all reads before posting or destroying the dialog.
    let action = {
        let Some(s) = state(hwnd) else { return };
        let mut v = s.setting;
        if let Some(minute) = parse_minute(&edit_value(s.edits[0])) {
            v.minute = minute;
            if v.fog == 2 {
                if let Some((a, b)) = parse_fog(&edit_value(s.edits[1]), &edit_value(s.edits[2])) {
                    v.fog_start = a;
                    v.fog_end = b;
                    Some((s.owner, v))
                } else {
                    s.error = Some("Туман: 0 ≤ начало < конец ≤ 100 000 м.");
                    InvalidateRect(hwnd, null(), 0);
                    None
                }
            } else {
                Some((s.owner, v))
            }
        } else {
            s.error = Some("Время должно быть в формате ЧЧ:ММ (00:00 – 23:59).");
            InvalidateRect(hwnd, null(), 0);
            None
        }
    };
    if let Some((owner, value)) = action {
        let data = Box::into_raw(Box::new(value));
        if PostMessageW(owner, ENVIRONMENT_CHANGED, 0, data as isize) != 0 {
            DestroyWindow(hwnd);
        } else {
            drop(Box::from_raw(data));
            if let Some(s) = state(hwnd) {
                s.error = Some("Не удалось передать настройки в окно проекта.");
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }
}
unsafe fn button(dc: HDC, s: &State, a: RECT, label: &str, selected: bool) {
    rounded(
        dc,
        a,
        if selected { SELECTED } else { CARD },
        if selected { ACC } else { LINE },
        7,
    );
    centered(dc, s.regular, if selected { ACC } else { FG }, a, label);
}
unsafe fn section(dc: HDC, s: &State, y: i32, title: &str) {
    txt(dc, s.regular, SOFT, 18, y, title);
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
            fill(dc, r(0, 0, WIDTH, 53), HEADER);
            txt(dc, s.bold, ACC, 18, 8, "Окружение");
            txt(
                dc,
                s.regular,
                SOFT,
                18,
                32,
                "Время суток, оригинальные небеса, дождь и туман",
            );
            section(dc, s, 63, "Время суток · ЧЧ:ММ");
            let minute = parse_minute(&edit_value(s.edits[0]));
            for i in 0..4 {
                button(
                    dc,
                    s,
                    preset(i),
                    PRESET_LABELS[i],
                    minute == Some(PRESETS[i]),
                );
            }
            section(dc, s, 129, "Погода");
            for i in 0..3 {
                button(dc, s, weather(i), WEATHER[i], s.setting.weather == i as u8);
            }
            section(
                dc,
                s,
                196,
                "Оригинальное небо · Авто учитывает время и погоду",
            );
            for i in 0..11 {
                let v = if i == 0 { None } else { Some((i - 1) as u8) };
                button(dc, s, sky(i), SKY[i], s.setting.sky == v);
            }
            section(dc, s, 296, "Дождь");
            for i in 0..4 {
                button(dc, s, rain(i), RAIN[i], s.setting.rain == i as u8);
            }
            section(dc, s, 361, "Туман");
            for i in 0..3 {
                button(dc, s, fog(i), FOG[i], s.setting.fog == i as u8);
            }
            txt(dc, s.regular, SOFT, 18, 439, "Начало, м");
            txt(dc, s.regular, SOFT, 280, 439, "Конец, м");
            for i in 0..3 {
                rounded(
                    dc,
                    edit_box(i),
                    LIST_BG,
                    if i == 0 && minute.is_none()
                        || s.error.is_some() && (i == 0 || s.setting.fog == 2)
                    {
                        GOLD
                    } else {
                        LINE
                    },
                    6,
                );
            }
            let caption = s
                .error
                .unwrap_or("Настройки сохраняются в проекте и применяются к экспорту.");
            clipped(
                dc,
                s.regular,
                if s.error.is_some() { GOLD } else { SOFT },
                r(18, 463, 604, 20),
                caption,
            );
            button(dc, s, CANCEL, "Отмена", false);
            rounded(dc, APPLY, ACC, ACC, 7);
            centered(dc, s.bold, INK, APPLY, "Применить");
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let active = lp as HWND == s.edits[0] || s.setting.fog == 2;
            SetTextColor(dc, if active { FG } else { SOFT });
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
            } else if let Some(i) = (0..4).find(|i| hit(preset(*i), x, y)) {
                let edit = s.edits[0];
                write_field(edit, &fmt_minute(PRESETS[i]));
                SetFocus(edit);
                SendMessageW(edit, 0x00b1, 0, -1);
            } else if let Some(i) = (0..3).find(|i| hit(weather(*i), x, y)) {
                s.setting.weather = i as u8;
                InvalidateRect(hwnd, null(), 0);
            } else if let Some(i) = (0..11).find(|i| hit(sky(*i), x, y)) {
                s.setting.sky = if i == 0 { None } else { Some((i - 1) as u8) };
                InvalidateRect(hwnd, null(), 0);
            } else if let Some(i) = (0..4).find(|i| hit(rain(*i), x, y)) {
                s.setting.rain = i as u8;
                InvalidateRect(hwnd, null(), 0);
            } else if let Some(i) = (0..3).find(|i| hit(fog(*i), x, y)) {
                s.setting.fog = i as u8;
                s.error = None;
                let edits = s.edits;
                update_mode(hwnd, i as u8, edits);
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
pub(super) unsafe fn open(owner: HWND, setting: Environment) -> Result<HWND, String> {
    open_inner(owner, setting, true)
}
unsafe fn open_inner(owner: HWND, setting: Environment, show: bool) -> Result<HWND, String> {
    let setting = setting.clean();
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        // Preserve unapplied changes when the project's setting hasn't changed.
        if state(existing).is_some_and(|s| !equal(s.source, setting)) {
            load_setting(existing, setting);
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
        w("Vital Filmmaker | Окружение").as_ptr(),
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
        return Err("Не удалось открыть окно окружения".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let mut edits = [null_mut(); 3];
    for i in 0..3 {
        let b = edit_rect(i);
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
            return Err("Не удалось создать поля окружения".into());
        }
    }
    let s = Box::new(State {
        owner,
        edits,
        setting,
        source: setting,
        regular: font(14, 400),
        bold: font(18, 600),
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
    load_setting(hwnd, setting);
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
    fn environment_input_parsing() {
        assert_eq!(parse_minute("06:30"), Some(390));
        assert_eq!(parse_minute(" 6:30 "), Some(390));
        assert_eq!(parse_minute("19:30"), Some(1170));
        assert_eq!(parse_minute("23:59"), Some(1439));
        for v in ["24:00", "12:60", "6:3", "12", "a:b", "-1:00", "01:00:00"] {
            assert!(parse_minute(v).is_none());
        }
        assert_eq!(parse_fog("12,5", "500.25"), Some((12.5, 500.25)));
        for (a, b) in [
            ("-1", "10"),
            ("20", "20"),
            ("10", "9"),
            ("NaN", "100"),
            ("0", "100001"),
        ] {
            assert!(parse_fog(a, b).is_none());
        }
    }
    #[test]
    fn environment_layout_has_separate_controls_and_fitting_labels() {
        let mut buttons = Vec::new();
        for (i, label) in PRESET_LABELS.iter().enumerate() {
            buttons.push((preset(i), *label));
        }
        for (i, label) in WEATHER.iter().enumerate() {
            buttons.push((weather(i), *label));
        }
        for (i, label) in SKY.iter().enumerate() {
            buttons.push((sky(i), *label));
        }
        for (i, label) in RAIN.iter().enumerate() {
            buttons.push((rain(i), *label));
        }
        for (i, label) in FOG.iter().enumerate() {
            buttons.push((fog(i), *label));
        }
        buttons.push((CANCEL, "Отмена"));
        buttons.push((APPLY, "Применить"));
        let rects: Vec<_> = buttons
            .iter()
            .map(|(r, _)| *r)
            .chain((0..3).map(edit_box))
            .collect();
        for (i, a) in rects.iter().enumerate() {
            assert!(a.left >= 0 && a.top >= 53 && a.right <= WIDTH && a.bottom <= HEIGHT);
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
                let mut extent: SIZE = zeroed();
                assert_ne!(
                    GetTextExtentPoint32W(dc, t.as_ptr(), (t.len() - 1) as i32, &mut extent),
                    0
                );
                assert!(extent.cx + 6 <= r.right - r.left, "{label}");
                assert!(extent.cy <= r.bottom - r.top, "{label}");
            }
            SelectObject(dc, old);
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
        }
    }
    #[test]
    fn native_modeless_environment_delivery() {
        unsafe {
            let owner = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                900,
                700,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!owner.is_null());
            let mut a = Environment::default();
            a.minute = 720;
            a.fog_start = 10.;
            a.fog_end = 100.;
            let hwnd = open_inner(owner, a, false).unwrap();
            let edits = state(hwnd).unwrap().edits;
            let click = |b: RECT| {
                let lp = (b.left + 5) as isize | (((b.top + 5) as isize) << 16);
                SendMessageW(hwnd, WM_LBUTTONDOWN, 0, lp);
            };
            click(preset(2));
            click(weather(1));
            click(sky(10));
            click(rain(3));
            click(fog(2));
            assert_eq!(parse_minute(&edit_value(edits[0])), Some(1170));
            assert_eq!(open_inner(owner, a, false).unwrap(), hwnd);
            assert_eq!(state(hwnd).unwrap().setting.sky, Some(9));
            let mut changed = a;
            changed.minute = 390;
            assert_eq!(open_inner(owner, changed, false).unwrap(), hwnd);
            assert_eq!(parse_minute(&edit_value(edits[0])), Some(390));
            click(preset(2));
            click(weather(1));
            click(sky(10));
            click(rain(3));
            click(fog(2));
            write_field(edits[0], "24:00");
            apply(hwnd);
            assert!(state(hwnd).unwrap().error.is_some());
            write_field(edits[0], "17:05");
            write_field(edits[1], "900");
            write_field(edits[2], "100");
            apply(hwnd);
            assert!(state(hwnd).unwrap().error.is_some());
            write_field(edits[1], "12,5");
            write_field(edits[2], "400.5");
            apply(hwnd);
            assert_eq!(IsWindow(hwnd), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut msg,
                    owner,
                    ENVIRONMENT_CHANGED,
                    ENVIRONMENT_CHANGED,
                    PM_REMOVE
                ),
                0
            );
            let result = *Box::from_raw(msg.lParam as *mut Environment);
            assert_eq!(result.minute, 1025);
            assert_eq!(result.weather, 1);
            assert_eq!(result.sky, Some(9));
            assert_eq!(result.rain, 3);
            assert_eq!(result.fog, 2);
            assert_eq!(result.fog_start, 12.5);
            assert_eq!(result.fog_end, 400.5);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            DestroyWindow(owner);
        }
    }
}
