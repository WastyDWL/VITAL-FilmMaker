use super::*;
use vital_filmmaker::camera_shots::CameraLens;
pub(super) const CAMERA_CHANGED: u32 = WM_APP + 32;
const CLASS: &str = "VitalCameraSettings";
const PROP: &str = "VitalCameraSettingsWindow";
const WIDTH: i32 = 536;
const HEIGHT: i32 = 314;
const IDS: [usize; 4] = [991, 992, 993, 994];
#[derive(Clone, Debug)]
pub(super) struct CameraChange {
    pub id: u32,
    pub name: String,
    pub at: f32,
    pub hfov: f32,
    pub fov_changed: bool,
    pub lens: CameraLens,
}
#[derive(Clone)]
struct Source {
    id: u32,
    name: String,
    at: f32,
    hfov: f32,
    lens: CameraLens,
}
struct State {
    owner: HWND,
    edits: [HWND; 4],
    source: Source,
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    error: bool,
}
impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.regular as HGDIOBJ);
            DeleteObject(self.bold as HGDIOBJ);
            DeleteObject(self.brush as HGDIOBJ);
        }
    }
}
fn box_at(i: usize) -> RECT {
    r(242, 62 + i as i32 * 48, 278, 34)
}
fn cancel_box() -> RECT {
    r(16, 263, 246, 36)
}
fn apply_box() -> RECT {
    r(274, 263, 246, 36)
}
fn number(s: &str, lo: f32, hi: f32) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    (v.is_finite() && (lo..=hi).contains(&v)).then_some(v)
}
unsafe fn state(h: HWND) -> Option<&'static mut State> {
    (GetWindowLongPtrW(h, GWLP_USERDATA) as *mut State).as_mut()
}
unsafe fn value(h: HWND) -> String {
    let mut b = [0u16; 257];
    let n = GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}
unsafe fn fill_source(h: HWND, source: Source) {
    let edits = {
        let Some(s) = state(h) else { return };
        s.source = source.clone();
        s.error = false;
        s.edits
    };
    let lens = source.lens.clean();
    for (e, v) in edits.into_iter().zip([
        source.name,
        source.hfov.to_string(),
        lens.focus_distance.to_string(),
        (lens.dof_strength * 100.).to_string(),
    ]) {
        SetWindowTextW(e, w(&v).as_ptr());
    }
    InvalidateRect(h, null(), 0);
}
unsafe fn apply(h: HWND) {
    let out = {
        let Some(s) = state(h) else { return };
        let name = value(s.edits[0]).trim().to_owned();
        let fov = number(&value(s.edits[1]), 10., 160.);
        let focus = number(&value(s.edits[2]), 0.1, 40000.);
        let dof = number(&value(s.edits[3]), 0., 100.);
        if let (Some(hfov), Some(focus_distance), Some(strength)) = (fov, focus, dof) {
            if !name.is_empty() && name.chars().count() <= 128 {
                Some((
                    s.owner,
                    CameraChange {
                        id: s.source.id,
                        name,
                        at: s.source.at,
                        hfov,
                        fov_changed: (hfov - s.source.hfov).abs() > 1e-4,
                        lens: CameraLens {
                            focus_distance,
                            dof_strength: strength / 100.,
                        },
                    },
                ))
            } else {
                s.error = true;
                None
            }
        } else {
            s.error = true;
            None
        }
    };
    if let Some((owner, c)) = out {
        let b = Box::into_raw(Box::new(c));
        if PostMessageW(owner, CAMERA_CHANGED, 0, b as isize) != 0 {
            DestroyWindow(h);
            return;
        }
        drop(Box::from_raw(b));
    }
    InvalidateRect(h, null(), 0);
}
unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_KEYDOWN && (wp == 0x0d || wp == 0x1b) {
        PostMessageW(GetParent(h), WM_KEYDOWN, wp, lp);
        return 0;
    }
    let old = GetWindowLongPtrW(h, GWLP_USERDATA);
    if old != 0 {
        CallWindowProcW(std::mem::transmute(old), h, m, wp, lp)
    } else {
        DefWindowProcW(h, m, wp, lp)
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_NCDESTROY {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut State;
        SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        if !p.is_null() {
            let s = Box::from_raw(p);
            if GetPropW(s.owner, w(PROP).as_ptr()) == h {
                RemovePropW(s.owner, w(PROP).as_ptr());
            }
            drop(s);
        }
        return DefWindowProcW(h, m, wp, lp);
    }
    let Some(s) = state(h) else {
        return DefWindowProcW(h, m, wp, lp);
    };
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            fill(dc, r(0, 0, WIDTH, HEIGHT), BG);
            fill(dc, r(0, 0, WIDTH, 50), HEADER);
            txt(dc, s.bold, ACC, 16, 6, "Постановочная камера");
            clipped(
                dc,
                s.regular,
                SOFT,
                r(16, 27, 504, 20),
                &format!(
                    "ID {} • FOV записывается в ключ на {:.2} с",
                    s.source.id, s.source.at
                ),
            );
            for (i, label) in [
                "Имя камеры",
                "Горизонтальный FOV, °",
                "Дистанция фокуса, м",
                "Глубина резкости, %",
            ]
            .into_iter()
            .enumerate()
            {
                txt(dc, s.regular, FG, 16, 70 + i as i32 * 48, label);
                rounded(dc, box_at(i), LIST_BG, if s.error { GOLD } else { LINE }, 7);
            }
            clipped(
                dc,
                s.regular,
                if s.error { GOLD } else { SOFT },
                r(16, 238, 504, 22),
                if s.error {
                    "Имя 1–128; FOV 10–160; фокус 0,1–40000; DOF 0–100."
                } else {
                    "Фокус и глубина резкости относятся ко всей камере; 0% — выкл."
                },
            );
            rounded(dc, cancel_box(), CARD, LINE, 7);
            centered(dc, s.regular, FG, cancel_box(), "Отмена");
            rounded(dc, apply_box(), ACC, ACC, 7);
            centered(dc, s.bold, INK, apply_box(), "Применить");
            EndPaint(h, &ps);
            0
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, FG);
            SetBkColor(dc, LIST_BG);
            s.brush as isize
        }
        WM_COMMAND if IDS.contains(&(wp & 0xffff)) && (wp >> 16) as u16 == EN_CHANGE as u16 => {
            s.error = false;
            InvalidateRect(h, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if hit(apply_box(), x, y) {
                PostMessageW(h, WM_KEYDOWN, 0x0d, 0);
            } else if hit(cancel_box(), x, y) {
                PostMessageW(h, WM_CLOSE, 0, 0);
            }
            0
        }
        WM_KEYDOWN if wp == 0x0d => {
            apply(h);
            0
        }
        WM_KEYDOWN if wp == 0x1b => {
            PostMessageW(h, WM_CLOSE, 0, 0);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
pub(super) unsafe fn close(owner: HWND) {
    let h = GetPropW(owner, w(PROP).as_ptr());
    if !h.is_null() && IsWindow(h) != 0 {
        DestroyWindow(h);
    } else if !h.is_null() {
        RemovePropW(owner, w(PROP).as_ptr());
    }
}
pub(super) unsafe fn open(
    owner: HWND,
    id: u32,
    name: &str,
    at: f32,
    hfov: f32,
    lens: CameraLens,
) -> Result<HWND, String> {
    let source = Source {
        id,
        name: name.into(),
        at,
        hfov: hfov.clamp(10., 160.),
        lens,
    };
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        if state(existing).is_some_and(|s| s.source.id != id || (s.source.at - at).abs() > 0.0001) {
            fill_source(existing, source);
        }
        ShowWindow(existing, SW_SHOWNORMAL);
        SetForegroundWindow(existing);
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
    let h = CreateWindowExW(
        ex,
        w(CLASS).as_ptr(),
        w("Vital Filmmaker | Камера").as_ptr(),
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
    if h.is_null() {
        return Err("Не удалось открыть настройки камеры".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let mut edits = [null_mut(); 4];
    for i in 0..4 {
        let b = box_at(i);
        edits[i] = CreateWindowExW(
            0,
            w("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            b.left + 6,
            b.top + 5,
            b.right - b.left - 12,
            b.bottom - b.top - 8,
            h,
            IDS[i] as HMENU,
            module,
            null(),
        );
        if edits[i].is_null() {
            DestroyWindow(h);
            return Err("Не удалось создать поле камеры".into());
        }
    }
    let s = Box::new(State {
        owner,
        edits,
        source: source.clone(),
        regular: font(14, 400),
        bold: font(17, 600),
        brush: CreateSolidBrush(LIST_BG),
        error: false,
    });
    for (i, e) in edits.into_iter().enumerate() {
        SendMessageW(e, WM_SETFONT, s.regular as usize, 1);
        SendMessageW(e, 0x00c5, if i == 0 { 128 } else { 24 }, 0);
    }
    SetWindowLongPtrW(h, GWLP_USERDATA, Box::into_raw(s) as isize);
    for e in edits {
        let old = SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as isize);
        SetWindowLongPtrW(e, GWLP_USERDATA, old);
    }
    SetPropW(owner, w(PROP).as_ptr(), h);
    fill_source(h, source);
    ShowWindow(h, SW_SHOWNORMAL);
    SetFocus(edits[0]);
    UpdateWindow(h);
    Ok(h)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_numeric_fields() {
        assert_eq!(number("0,25", 0., 100.), Some(0.25));
        assert!(number("NaN", 0., 100.).is_none());
        assert!(number("9", 10., 160.).is_none());
        assert!(number("161", 10., 160.).is_none());
    }
}
