use super::*;
use vital_filmmaker::rig::CurveMode;

pub(super) const CURVE_CHANGED: u32 = WM_APP + 27;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct BoneCurve {
    pub bone: usize,
    pub name: String,
    pub mode: CurveMode,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CurveChange {
    pub uid: u64,
    pub bone: Option<BoneCurve>,
    pub clip_curve: CurveMode,
    pub crossfade: f32,
}

const CLASS: &str = "VitalCurveEditor";
const PROP: &str = "VitalCurveEditorWindow";
const WIDTH: i32 = 660;
const HEIGHT: i32 = 462;
const EDIT_ID: usize = 977;
const TIMES: [f32; 5] = [0., 0.15, 0.25, 0.5, 1.];
const CANCEL: RECT = RECT {
    left: 16,
    top: 415,
    right: 324,
    bottom: 450,
};
const APPLY: RECT = RECT {
    left: 336,
    top: 415,
    right: 644,
    bottom: 450,
};
const PLOT: RECT = RECT {
    left: 58,
    top: 125,
    right: 618,
    bottom: 257,
};

#[derive(Clone, Debug, PartialEq)]
struct Source {
    name: String,
    change: CurveChange,
}
struct State {
    owner: HWND,
    edit: HWND,
    original: Source,
    draft: CurveChange,
    clip_tab: bool,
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

fn tabs(clip: bool) -> RECT {
    r(if clip { 336 } else { 16 }, 64, 308, 31)
}
fn curve_rect(i: usize) -> RECT {
    r(16 + i as i32 * 128, 290, 116, 34)
}
fn time_rect(i: usize) -> RECT {
    r(340 + i as i32 * 62, 356, 56, 32)
}
fn input_box() -> RECT {
    r(210, 356, 120, 32)
}
fn parse_seconds(s: &str) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    (v.is_finite() && (0. ..=5.).contains(&v)).then_some(if v == 0. { 0. } else { v })
}
fn format_seconds(v: f32) -> String {
    format!("{v}").replace('.', ",")
}
fn clean_seconds(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0., 5.)
    } else {
        0.
    }
}
fn graph_points(mode: CurveMode) -> Vec<POINT> {
    (0..=140)
        .map(|n| {
            let t = n as f32 / 140.;
            POINT {
                x: PLOT.left + ((PLOT.right - PLOT.left) as f32 * t).round() as i32,
                y: PLOT.bottom - ((PLOT.bottom - PLOT.top) as f32 * mode.shape(t)).round() as i32,
            }
        })
        .collect()
}
/// Derivative dw/du, i.e. speed relative to a linear transition over the same interval.
/// Hold has an instantaneous discontinuity at the end and is not a finite-speed curve.
fn relative_speed(mode: CurveMode, u: f32) -> Option<f32> {
    let u = u.clamp(0., 1.);
    match mode {
        CurveMode::Linear => Some(1.),
        CurveMode::Smooth => Some(6. * u * (1. - u)),
        CurveMode::EaseIn => Some(2. * u),
        CurveMode::EaseOut => Some(2. * (1. - u)),
        CurveMode::Hold => None,
    }
}
fn speed_points(mode: CurveMode) -> Option<Vec<POINT>> {
    (0..=140)
        .map(|n| {
            let t = n as f32 / 140.;
            // Independent right-hand axis: 0× .. 2× average transition speed.
            let v = relative_speed(mode, t)? / 2.;
            Some(POINT {
                x: PLOT.left + ((PLOT.right - PLOT.left) as f32 * t).round() as i32,
                y: PLOT.bottom - ((PLOT.bottom - PLOT.top) as f32 * v).round() as i32,
            })
        })
        .collect()
}
fn description(mode: CurveMode) -> &'static str {
    match mode {
        CurveMode::Linear => "Постоянная скорость между ключами.",
        CurveMode::Smooth => "Мягкий разгон и торможение между ключами.",
        CurveMode::EaseIn => "Медленное начало, затем ускорение.",
        CurveMode::EaseOut => "Быстрое начало, затем плавное замедление.",
        CurveMode::Hold => "Значение удерживается; в конце скачок, скорость не определена.",
    }
}
unsafe fn state(hwnd: HWND) -> Option<&'static mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}
unsafe fn seconds(edit: HWND) -> Option<f32> {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    parse_seconds(&String::from_utf16_lossy(&buf[..len]))
}
unsafe fn write_seconds(edit: HWND, v: f32) {
    SetWindowTextW(edit, w(&format_seconds(v)).as_ptr());
}
unsafe fn draw_btn(dc: HDC, s: &State, a: RECT, label: &str, active: bool, enabled: bool) {
    rounded(
        dc,
        a,
        if active {
            SELECTED
        } else if enabled {
            CARD
        } else {
            LIST_BG
        },
        if active { ACC } else { LINE },
        8,
    );
    centered(
        dc,
        s.regular,
        if active {
            ACC
        } else if enabled {
            FG
        } else {
            SOFT
        },
        a,
        label,
    );
}
unsafe fn draw_plot(dc: HDC, s: &State, mode: CurveMode) {
    rounded(dc, r(16, 106, 628, 178), LIST_BG, LINE, 7);
    let pen = CreatePen(PS_SOLID, 1, LINE);
    let old = SelectObject(dc, pen as HGDIOBJ);
    for n in 0..=4 {
        let x = PLOT.left + (PLOT.right - PLOT.left) * n / 4;
        MoveToEx(dc, x, PLOT.top, null_mut());
        LineTo(dc, x, PLOT.bottom + 1);
        let y = PLOT.top + (PLOT.bottom - PLOT.top) * n / 4;
        MoveToEx(dc, PLOT.left, y, null_mut());
        LineTo(dc, PLOT.right + 1, y);
    }
    SelectObject(dc, old);
    DeleteObject(pen as HGDIOBJ);
    txt(dc, s.regular, SOFT, 23, PLOT.top - 8, "1,0");
    txt(dc, s.regular, SOFT, 23, PLOT.bottom - 9, "0,0");
    centered(dc, s.regular, SOFT, r(PLOT.left - 15, 261, 30, 18), "0%");
    centered(
        dc,
        s.regular,
        SOFT,
        r(PLOT.left + (PLOT.right - PLOT.left) / 2 - 20, 261, 40, 18),
        "50%",
    );
    centered(dc, s.regular, SOFT, r(PLOT.right - 22, 261, 44, 18), "100%");
    let pen = CreatePen(PS_SOLID, 3, ACC);
    let old = SelectObject(dc, pen as HGDIOBJ);
    let points = graph_points(mode);
    Polyline(dc, points.as_ptr(), points.len() as i32);
    SelectObject(dc, old);
    DeleteObject(pen as HGDIOBJ);
    // No editable-looking handles: these are actual interpolation presets.
    txt(dc, s.regular, ACC, 67, 108, "Значение (0–1)");
    if let Some(speed) = speed_points(mode) {
        txt(dc, s.regular, GOLD, 260, 108, "Скорость (× средняя)");
        txt(dc, s.regular, GOLD, PLOT.right + 4, PLOT.top - 8, "2×");
        txt(
            dc,
            s.regular,
            GOLD,
            PLOT.right + 4,
            (PLOT.top + PLOT.bottom) / 2 - 8,
            "1×",
        );
        txt(dc, s.regular, GOLD, PLOT.right + 4, PLOT.bottom - 9, "0×");
        let speed_pen = CreatePen(PS_DASH, 1, GOLD);
        let old = SelectObject(dc, speed_pen as HGDIOBJ);
        Polyline(dc, speed.as_ptr(), speed.len() as i32);
        SelectObject(dc, old);
        DeleteObject(speed_pen as HGDIOBJ);
    } else {
        txt(
            dc,
            s.regular,
            GOLD,
            260,
            108,
            "Скорость: скачок, не определена",
        );
    }
}
unsafe fn switch_tab(hwnd: HWND, clip: bool) {
    let edit = {
        let Some(s) = state(hwnd) else { return };
        if !clip && s.draft.bone.is_none() {
            return;
        }
        s.clip_tab = clip;
        s.edit
    };
    ShowWindow(edit, if clip { SW_SHOW } else { SW_HIDE });
    if clip {
        SetFocus(edit);
    }
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn load_source(hwnd: HWND, source: Source) {
    let (edit, clip) = {
        let Some(s) = state(hwnd) else { return };
        s.original = source.clone();
        s.draft = source.change.clone();
        s.error = None;
        (s.edit, source.change.bone.is_none())
    };
    write_seconds(edit, source.change.crossfade);
    switch_tab(hwnd, clip);
}
unsafe fn apply(hwnd: HWND) {
    let action = {
        let Some(s) = state(hwnd) else { return };
        match seconds(s.edit) {
            Some(v) => {
                let mut out = s.draft.clone();
                out.crossfade = v;
                Some((s.owner, out))
            }
            None => {
                s.error = Some("Введите длительность от 0 до 5 секунд.");
                None
            }
        }
    };
    if let Some((owner, out)) = action {
        let ptr = Box::into_raw(Box::new(out));
        if PostMessageW(owner, CURVE_CHANGED, 0, ptr as isize) != 0 {
            DestroyWindow(hwnd);
        } else {
            drop(Box::from_raw(ptr));
            if let Some(s) = state(hwnd) {
                s.error = Some("Не удалось передать изменения проекту.");
            }
            InvalidateRect(hwnd, null(), 0);
        }
    } else {
        switch_tab(hwnd, true);
    }
}
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && (wp == 0x0d || wp == 0x1b) {
        PostMessageW(GetParent(hwnd), WM_KEYDOWN, wp, lp);
        return 0;
    }
    let prev = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if prev != 0 {
        CallWindowProcW(std::mem::transmute(prev), hwnd, msg, wp, lp)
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
            txt(dc, s.bold, ACC, 16, 8, "Кривые анимации");
            clipped(dc, s.regular, SOFT, r(16, 29, 628, 20), &s.original.name);
            let bone_name = s
                .draft
                .bone
                .as_ref()
                .map(|b| format!("Кость • {}", b.name))
                .unwrap_or_else(|| "Кость • нет ключей".into());
            draw_btn(
                dc,
                s,
                tabs(false),
                &bone_name,
                !s.clip_tab,
                s.draft.bone.is_some(),
            );
            draw_btn(dc, s, tabs(true), "Переход между клипами", s.clip_tab, true);
            let mode = if s.clip_tab {
                s.draft.clip_curve
            } else {
                s.draft
                    .bone
                    .as_ref()
                    .map_or(CurveMode::default(), |b| b.mode)
            };
            draw_plot(dc, s, mode);
            for (i, &m) in CurveMode::ALL.iter().enumerate() {
                draw_btn(dc, s, curve_rect(i), m.label(), m == mode, true);
            }
            clipped(dc, s.regular, SOFT, r(16, 329, 628, 22), description(mode));
            if s.clip_tab {
                txt(dc, s.bold, FG, 16, 361, "Перекрытие (сек.)");
                rounded(
                    dc,
                    input_box(),
                    LIST_BG,
                    if s.error.is_some() { GOLD } else { LINE },
                    7,
                );
                let current = seconds(s.edit);
                for (i, &v) in TIMES.iter().enumerate() {
                    draw_btn(
                        dc,
                        s,
                        time_rect(i),
                        &format_seconds(v),
                        current.is_some_and(|x| (x - v).abs() < 0.0001),
                        true,
                    );
                }
            } else {
                rounded(dc, r(16, 356, 628, 32), PANEL, LINE, 7);
                clipped(
                    dc,
                    s.regular,
                    SOFT,
                    r(26, 359, 608, 26),
                    "Выбранная кривая применяется ко всем ключам этой кости.",
                );
            }
            let status = s.error.unwrap_or(if s.clip_tab {
                "0 — мгновенная смена; плавность только для стыкующихся клипов."
            } else {
                "Выберите форму кривой; положение ключей не меняется."
            });
            clipped(
                dc,
                s.regular,
                if s.error.is_some() { GOLD } else { SOFT },
                r(16, 390, 628, 22),
                status,
            );
            draw_btn(dc, s, CANCEL, "Отмена", false, true);
            rounded(dc, APPLY, ACC, ACC, 8);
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
            } else if hit(tabs(false), x, y) {
                switch_tab(hwnd, false);
            } else if hit(tabs(true), x, y) {
                switch_tab(hwnd, true);
            } else if let Some(i) = (0..CurveMode::ALL.len()).find(|&i| hit(curve_rect(i), x, y)) {
                if s.clip_tab {
                    s.draft.clip_curve = CurveMode::ALL[i];
                } else if let Some(b) = s.draft.bone.as_mut() {
                    b.mode = CurveMode::ALL[i];
                }
                InvalidateRect(hwnd, null(), 0);
            } else if s.clip_tab {
                if let Some(i) = (0..TIMES.len()).find(|&i| hit(time_rect(i), x, y)) {
                    let edit = s.edit;
                    write_seconds(edit, TIMES[i]);
                    SetFocus(edit);
                    SendMessageW(edit, 0x00b1, 0, -1);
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
    track_name: &str,
    bone: Option<BoneCurve>,
    clip_curve: CurveMode,
    crossfade: f32,
) -> Result<HWND, String> {
    open_inner(
        owner,
        Source {
            name: track_name.into(),
            change: CurveChange {
                uid,
                bone,
                clip_curve,
                crossfade: clean_seconds(crossfade),
            },
        },
        true,
    )
}
unsafe fn open_inner(owner: HWND, source: Source, show: bool) -> Result<HWND, String> {
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        if state(existing).is_some_and(|s| s.original != source) {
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
        w("Vital Filmmaker | Кривые анимации").as_ptr(),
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
        return Err("Не удалось открыть редактор кривых.".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let b = input_box();
    let edit = CreateWindowExW(
        0,
        w("EDIT").as_ptr(),
        null(),
        WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        b.left + 6,
        b.top + 5,
        b.right - b.left - 12,
        b.bottom - b.top - 8,
        hwnd,
        EDIT_ID as HMENU,
        module,
        null(),
    );
    if edit.is_null() {
        DestroyWindow(hwnd);
        return Err("Не удалось создать поле перехода.".into());
    }
    let s = Box::new(State {
        owner,
        edit,
        original: source.clone(),
        draft: source.change.clone(),
        clip_tab: source.change.bone.is_none(),
        regular: font(14, 400),
        bold: font(17, 600),
        brush: CreateSolidBrush(LIST_BG),
        error: None,
    });
    SendMessageW(edit, WM_SETFONT, s.regular as usize, 1);
    SendMessageW(edit, 0x00c5, 24, 0);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
    let prev = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
    SetWindowLongPtrW(edit, GWLP_USERDATA, prev);
    SetPropW(owner, w(PROP).as_ptr(), hwnd);
    load_source(hwnd, source);
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curve_graph_tracks_real_presets_and_valid_seconds() {
        for mode in CurveMode::ALL {
            let p = graph_points(mode);
            assert_eq!(p[0].x, PLOT.left);
            assert_eq!(p[0].y, PLOT.bottom);
            assert_eq!(p.last().unwrap().x, PLOT.right);
            assert_eq!(p.last().unwrap().y, PLOT.top);
            assert!(p.windows(2).all(|w| w[1].x >= w[0].x && w[1].y <= w[0].y));
        }
        assert!(graph_points(CurveMode::EaseIn)[70].y > graph_points(CurveMode::Linear)[70].y);
        assert!(graph_points(CurveMode::EaseOut)[70].y < graph_points(CurveMode::Linear)[70].y);
        assert_eq!(relative_speed(CurveMode::Linear, 0.4), Some(1.));
        assert_eq!(relative_speed(CurveMode::Smooth, 0.), Some(0.));
        assert_eq!(relative_speed(CurveMode::Smooth, 0.5), Some(1.5));
        assert_eq!(relative_speed(CurveMode::Smooth, 1.), Some(0.));
        assert_eq!(relative_speed(CurveMode::EaseIn, 1.), Some(2.));
        assert_eq!(relative_speed(CurveMode::EaseOut, 0.), Some(2.));
        assert!(speed_points(CurveMode::Hold).is_none());
        let linear = speed_points(CurveMode::Linear).unwrap();
        assert!(linear.iter().all(|p| p.y == (PLOT.top + PLOT.bottom) / 2));
        assert_eq!(parse_seconds("0,25"), Some(0.25));
        assert_eq!(parse_seconds("5"), Some(5.));
        for s in ["-1", "5.0001", "NaN", "Inf", "foo"] {
            assert!(parse_seconds(s).is_none());
        }
    }

    #[test]
    fn native_modeless_curve_edit_delivery_and_cancel() {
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
            let source = Source {
                name: "Act".into(),
                change: CurveChange {
                    uid: 54,
                    bone: Some(BoneCurve {
                        bone: 12,
                        name: "Head".into(),
                        mode: CurveMode::Smooth,
                    }),
                    clip_curve: CurveMode::Smooth,
                    crossfade: 0.,
                },
            };
            let hwnd = open_inner(owner, source.clone(), false).unwrap();
            let click = |a: RECT| {
                let lp = (a.left + 5) as isize | (((a.top + 5) as isize) << 16);
                SendMessageW(hwnd, WM_LBUTTONDOWN, 0, lp);
            };
            click(curve_rect(2)); // bone EaseIn
            click(tabs(true));
            click(curve_rect(3)); // clip EaseOut
            click(time_rect(3)); // 0.5s
            assert_eq!(seconds(state(hwnd).unwrap().edit), Some(0.5));
            assert_eq!(open_inner(owner, source.clone(), false).unwrap(), hwnd);
            let edit = state(hwnd).unwrap().edit;
            SetWindowTextW(edit, w("5.1").as_ptr());
            apply(hwnd);
            assert!(state(hwnd).unwrap().error.is_some());
            SetWindowTextW(edit, w("0,2").as_ptr());
            apply(hwnd);
            assert_eq!(IsWindow(hwnd), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(&mut msg, owner, CURVE_CHANGED, CURVE_CHANGED, PM_REMOVE),
                0
            );
            let change = *Box::from_raw(msg.lParam as *mut CurveChange);
            assert_eq!(change.uid, 54);
            assert_eq!(change.bone.unwrap().mode, CurveMode::EaseIn);
            assert_eq!(change.clip_curve, CurveMode::EaseOut);
            assert_eq!(change.crossfade, 0.2);
            let hwnd = open_inner(owner, source, false).unwrap();
            close(owner);
            assert_eq!(IsWindow(hwnd), 0);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            assert_eq!(
                PeekMessageW(&mut msg, owner, CURVE_CHANGED, CURVE_CHANGED, PM_REMOVE),
                0
            );
            DestroyWindow(owner);
        }
    }
}
