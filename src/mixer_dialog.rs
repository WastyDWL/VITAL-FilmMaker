use super::*;
use vital_filmmaker::audio::{AudioBus, AudioClip, AudioMixer, SpatialSource};

pub(super) const MIXER_CHANGED: u32 = WM_APP + 23;
#[derive(Clone, Debug)]
pub(super) struct ClipMixChange {
    pub uid: u64,
    pub bus: AudioBus,
    pub gain: f32,
    pub pan: f32,
    pub spatial: Option<SpatialSource>,
}
pub(super) struct MixerChange {
    pub mixer: AudioMixer,
    pub clip: Option<ClipMixChange>,
}
const CLASS: &str = "VitalMixerDialog";
const PROP: &str = "VitalMixerDialogWindow";
const WIDTH: i32 = 652;
const HEIGHT: i32 = 586;
const EDIT_BASE: usize = 980;
fn row_y(i: usize) -> i32 {
    76 + i as i32 * 42
}
fn bus_edit(i: usize) -> RECT {
    r(244, row_y(i) + 4, 82, 27)
}
fn mute(i: usize) -> RECT {
    r(372, row_y(i), 118, 34)
}
fn solo(i: usize) -> RECT {
    r(498, row_y(i), 136, 34)
}
fn route(i: usize) -> RECT {
    r(18 + i as i32 * 123, 344, 116, 34)
}
fn clip_gain() -> RECT {
    r(201, 391, 92, 26)
}
fn clip_pan() -> RECT {
    r(498, 391, 92, 26)
}
fn spatial_toggle() -> RECT {
    r(18, 432, 152, 31)
}
fn spatial_xyz(i: usize) -> RECT {
    r(43 + i as i32 * 207, 472, 180, 27)
}
fn spatial_near() -> RECT {
    r(148, 512, 136, 27)
}
fn spatial_far() -> RECT {
    r(458, 512, 176, 27)
}
fn apply_rect() -> RECT {
    r(435, 550, 199, 29)
}
fn cancel_rect() -> RECT {
    r(233, 550, 193, 29)
}
fn reset_rect() -> RECT {
    r(18, 550, 207, 29)
}
fn parse_percent(s: &str, low: f32, high: f32) -> Option<f32> {
    let v = s
        .trim()
        .trim_end_matches('%')
        .trim()
        .replace(',', ".")
        .parse::<f32>()
        .ok()?;
    (v.is_finite() && v >= low && v <= high).then_some(v / 100.0)
}
fn percent(v: f32) -> String {
    format!("{}", v * 100.0).replace('.', ",")
}
fn metres(v: f32) -> String {
    format!("{v}").replace('.', ",")
}
fn parse_metres(s: &str) -> Option<f32> {
    let v = s.trim().replace(',', ".").parse::<f32>().ok()?;
    v.is_finite().then_some(v)
}
fn sane(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}
#[derive(Clone)]
struct SelectedClip {
    name: String,
    auto_bus: AudioBus,
    edit: ClipMixChange,
}
struct State {
    owner: HWND,
    mixer: AudioMixer,
    clip: Option<SelectedClip>,
    edits: [HWND; 12],
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    error: bool,
    dirty: bool,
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
unsafe fn read(edit: HWND, low: f32, high: f32) -> Option<f32> {
    if edit.is_null() {
        return None;
    }
    let mut buf = [0u16; 64];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    parse_percent(&String::from_utf16_lossy(&buf[..len]), low, high)
}
unsafe fn read_metres(edit: HWND) -> Option<f32> {
    if edit.is_null() {
        return None;
    }
    let mut buf = [0u16; 64];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    parse_metres(&String::from_utf16_lossy(&buf[..len]))
}
unsafe fn set_metres(edit: HWND, v: f32) {
    if !edit.is_null() {
        SetWindowTextW(edit, w(&metres(v)).as_ptr());
    }
}
unsafe fn set_edit(e: HWND, v: f32) {
    if !e.is_null() {
        SetWindowTextW(e, w(&percent(v)).as_ptr());
    }
}
unsafe fn reload(s: &State) {
    set_edit(s.edits[0], sane(s.mixer.master_gain, 0., 4., 1.));
    for (i, bus) in AudioBus::MIX_BUSES.into_iter().enumerate() {
        set_edit(s.edits[i + 1], sane(s.mixer.bus(bus).gain, 0., 4., 1.));
    }
    if let Some(clip) = s.clip.as_ref() {
        set_edit(s.edits[5], sane(clip.edit.gain, 0., 4., 1.));
        set_edit(s.edits[6], sane(clip.edit.pan, -1., 1., 0.));
        let source = clip.edit.spatial.unwrap_or_default();
        for (i, &v) in source.position.iter().enumerate() {
            set_metres(s.edits[7 + i], v);
        }
        set_metres(s.edits[10], source.reference_distance);
        set_metres(s.edits[11], source.far_distance);
        enable_spatial(&s.edits, clip.edit.spatial.is_some());
    }
}
unsafe fn enable_spatial(edits: &[HWND; 12], enabled: bool) {
    for &edit in &edits[7..] {
        if !edit.is_null() {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(edit, enabled as i32);
        }
    }
}
unsafe fn draw_btn(dc: HDC, s: &State, b: RECT, label: &str, active: bool) {
    rounded(
        dc,
        b,
        if active { SELECTED } else { CARD },
        if active { ACC } else { LINE },
        6,
    );
    centered(dc, s.regular, if active { ACC } else { FG }, b, label);
}
unsafe fn validated(s: &State) -> Option<MixerChange> {
    let mut mixer = s.mixer.clone();
    mixer.master_gain = read(s.edits[0], 0., 400.)?;
    for (i, bus) in AudioBus::MIX_BUSES.into_iter().enumerate() {
        mixer.bus_mut(bus).gain = read(s.edits[i + 1], 0., 400.)?;
    }
    let clip = if let Some(c) = &s.clip {
        let mut edit = c.edit.clone();
        edit.gain = read(s.edits[5], 0., 400.)?;
        edit.pan = read(s.edits[6], -100., 100.)?;
        if edit.spatial.is_some() {
            let source = SpatialSource {
                position: [
                    read_metres(s.edits[7])?,
                    read_metres(s.edits[8])?,
                    read_metres(s.edits[9])?,
                ],
                reference_distance: read_metres(s.edits[10])?,
                far_distance: read_metres(s.edits[11])?,
            };
            if !source.valid() {
                return None;
            }
            edit.spatial = Some(source);
        }
        Some(edit)
    } else {
        None
    };
    Some(MixerChange { mixer, clip })
}
unsafe fn submit(hwnd: HWND) {
    let Some(s) = state(hwnd) else { return };
    let Some(change) = validated(s) else {
        s.error = true;
        InvalidateRect(hwnd, null(), 0);
        return;
    };
    let owner = s.owner;
    let p = Box::into_raw(Box::new(change));
    if PostMessageW(owner, MIXER_CHANGED, 0, p as isize) != 0 {
        DestroyWindow(hwnd);
    } else {
        drop(Box::from_raw(p));
        if let Some(s) = state(hwnd) {
            s.error = true;
            InvalidateRect(hwnd, null(), 0);
        }
    }
}
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && (wp == 0x0d || wp == 0x1b) {
        PostMessageW(GetParent(hwnd), WM_KEYDOWN, wp, lp);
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
            txt(dc, s.bold, ACC, 18, 8, "ЗВУКОВОЙ МИКШЕР");
            txt(
                dc,
                s.regular,
                if s.error { GOLD } else { SOFT },
                18,
                30,
                if s.error {
                    "Проверьте уровни, баланс и радиусы: 0,01 ≤ ближний < дальний ≤ 10000 м"
                } else {
                    "Группы • громкость • mute / solo • стереобаланс • 3D"
                },
            );
            txt(dc, s.regular, SOFT, 243, 57, "Уровень, %");
            for i in 0..5 {
                let (name, muted, is_solo) = if i == 0 {
                    ("Мастер", s.mixer.master_mute, false)
                } else {
                    let bus = AudioBus::MIX_BUSES[i - 1];
                    let b = s.mixer.bus(bus);
                    (bus.label(), b.mute, b.solo)
                };
                rounded(dc, r(18, row_y(i) - 2, 616, 38), CARD, LINE, 6);
                txt(dc, s.bold, FG, 30, row_y(i) + 6, name);
                rounded(dc, bus_edit(i), LIST_BG, LINE, 5);
                draw_btn(
                    dc,
                    s,
                    mute(i),
                    if muted {
                        "Без звука ✓"
                    } else {
                        "Mute"
                    },
                    muted,
                );
                if i > 0 {
                    draw_btn(
                        dc,
                        s,
                        solo(i),
                        if is_solo { "Соло ✓" } else { "Solo" },
                        is_solo,
                    );
                }
            }
            fill(dc, r(18, 294, 616, 1), LINE);
            if let Some(clip) = &s.clip {
                clipped(
                    dc,
                    s.bold,
                    ACC,
                    r(18, 306, 616, 27),
                    &format!("ВЫБРАННЫЙ КЛИП: {}", clip.name),
                );
                let active = if clip.edit.bus == AudioBus::Auto {
                    clip.auto_bus
                } else {
                    clip.edit.bus
                };
                clipped(
                    dc,
                    s.regular,
                    SOFT,
                    r(18, 327, 616, 17),
                    &format!(
                        "Авто → {}  •  Активная группа: {}",
                        clip.auto_bus.label(),
                        active.label()
                    ),
                );
                for (i, bus) in AudioBus::ALL.into_iter().enumerate() {
                    draw_btn(dc, s, route(i), bus.label(), bus == clip.edit.bus);
                }
                txt(dc, s.regular, FG, 18, 393, "Громкость клипа, %");
                rounded(dc, clip_gain(), LIST_BG, LINE, 5);
                txt(dc, s.regular, FG, 318, 393, "Баланс L / R, %");
                rounded(dc, clip_pan(), LIST_BG, LINE, 5);
                fill(dc, r(18, 422, 616, 1), LINE);
                let on = clip.edit.spatial.is_some();
                draw_btn(
                    dc,
                    s,
                    spatial_toggle(),
                    if on {
                        "3D-источник ✓"
                    } else {
                        "3D-источник"
                    },
                    on,
                );
                txt(
                    dc,
                    s.regular,
                    SOFT,
                    185,
                    439,
                    if on {
                        "Позиция в мире (метры, Y вверх)"
                    } else {
                        "Стерео 2D • включите, чтобы указать точку в мире"
                    },
                );
                for (i, label) in ["X", "Y", "Z"].iter().enumerate() {
                    let b = spatial_xyz(i);
                    txt(
                        dc,
                        s.regular,
                        if on { FG } else { SOFT },
                        b.left - 22,
                        b.top + 5,
                        label,
                    );
                    rounded(dc, b, LIST_BG, if on { LINE } else { CARD }, 5);
                }
                txt(
                    dc,
                    s.regular,
                    if on { FG } else { SOFT },
                    18,
                    516,
                    "Ближняя, м",
                );
                rounded(dc, spatial_near(), LIST_BG, if on { LINE } else { CARD }, 5);
                txt(
                    dc,
                    s.regular,
                    if on { FG } else { SOFT },
                    318,
                    516,
                    "Дальняя, м",
                );
                rounded(dc, spatial_far(), LIST_BG, if on { LINE } else { CARD }, 5);
            } else {
                txt(dc, s.bold, SOFT, 18, 310, "ВЫБЕРИТЕ АУДИОКЛИП В МОНТАЖЕ");
                txt(
                    dc,
                    s.regular,
                    SOFT,
                    18,
                    345,
                    "Тогда здесь можно назначить группу, уровень и панораму.",
                );
                txt(
                    dc,
                    s.regular,
                    SOFT,
                    18,
                    381,
                    "100% = исходная громкость. Панорама: -100…100%.",
                );
            }
            draw_btn(dc, s, reset_rect(), "Сбросить уровни", false);
            draw_btn(dc, s, cancel_rect(), "Отмена", false);
            rounded(dc, apply_rect(), ACC, ACC, 6);
            centered(dc, s.bold, INK, apply_rect(), "Применить");
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            SetTextColor(dc, if msg == WM_CTLCOLORSTATIC { SOFT } else { FG });
            SetBkColor(dc, LIST_BG);
            s.brush as isize
        }
        WM_COMMAND
            if (EDIT_BASE..EDIT_BASE + 12).contains(&(wp & 0xffff))
                && (wp >> 16) as u16 == EN_CHANGE as u16 =>
        {
            s.error = false;
            s.dirty = true;
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if hit(apply_rect(), x, y) {
                PostMessageW(hwnd, WM_KEYDOWN, 0x0d, 0);
            } else if hit(cancel_rect(), x, y) {
                // Explicit Cancel discards the draft, never sends a stale change.
                DestroyWindow(hwnd);
                return 0;
            } else if hit(reset_rect(), x, y) {
                s.mixer = AudioMixer::default();
                s.dirty = true;
                if let Some(c) = s.clip.as_mut() {
                    c.edit.bus = AudioBus::Auto;
                    c.edit.gain = 1.;
                    c.edit.pan = 0.;
                }
                let e = s.edits;
                let _ = s;
                for i in 0..6 {
                    set_edit(e[i], 1.);
                }
                set_edit(e[6], 0.);
            } else {
                for i in 0..5 {
                    if hit(mute(i), x, y) {
                        s.dirty = true;
                        if i == 0 {
                            s.mixer.master_mute = !s.mixer.master_mute;
                        } else {
                            let b = s.mixer.bus_mut(AudioBus::MIX_BUSES[i - 1]);
                            b.mute = !b.mute;
                        }
                    } else if i > 0 && hit(solo(i), x, y) {
                        s.dirty = true;
                        let b = s.mixer.bus_mut(AudioBus::MIX_BUSES[i - 1]);
                        b.solo = !b.solo;
                    }
                }
                if let Some(c) = s.clip.as_mut() {
                    for (i, bus) in AudioBus::ALL.into_iter().enumerate() {
                        if hit(route(i), x, y) && c.edit.bus != bus {
                            c.edit.bus = bus;
                            s.dirty = true;
                        }
                    }
                    if hit(spatial_toggle(), x, y) {
                        c.edit.spatial = if c.edit.spatial.is_some() {
                            None
                        } else {
                            Some(SpatialSource::default())
                        };
                        s.dirty = true;
                        let enabled = c.edit.spatial.is_some();
                        let edits = s.edits;
                        let _ = s;
                        enable_spatial(&edits, enabled);
                    }
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN if wp == 0x0d => {
            submit(hwnd);
            0
        }
        WM_KEYDOWN if wp == 0x1b => {
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
            let dirty = s.dirty;
            let _ = s;
            if !dirty || ask_discard(hwnd, "Закрыть микшер без применения черновика?")
            {
                DestroyWindow(hwnd);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn ask_discard(hwnd: HWND, message: &str) -> bool {
    MessageBoxW(
        hwnd,
        w(message).as_ptr(),
        w("Настройки микшера").as_ptr(),
        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    ) == IDYES
}
pub(super) unsafe fn has_dirty(owner: HWND) -> bool {
    let h = GetPropW(owner, w(PROP).as_ptr());
    !h.is_null() && IsWindow(h) != 0 && state(h).is_some_and(|s| s.dirty)
}
/// Use before starting an export or switching projects if a draft is open. False
/// leaves the document and old dialog untouched so the author can Apply or cancel.
pub(super) unsafe fn request_close(owner: HWND) -> bool {
    let h = GetPropW(owner, w(PROP).as_ptr());
    if h.is_null() || IsWindow(h) == 0 {
        return true;
    }
    if has_dirty(owner) && !ask_discard(h,"В микшере есть черновик. Отбросить его и продолжить?\nНет — вернуться к микшеру и применить изменения.") {return false;}
    DestroyWindow(h);
    true
}
pub(super) unsafe fn close(owner: HWND) {
    let h = GetPropW(owner, w(PROP).as_ptr());
    if !h.is_null() && IsWindow(h) != 0 {
        DestroyWindow(h);
    }
}
pub(super) unsafe fn open(
    owner: HWND,
    mixer: &AudioMixer,
    selected: Option<(u64, &str, &AudioClip)>,
) -> Result<HWND, String> {
    open_inner(owner, mixer, selected, true, |old| {
        ask_discard(old,"Выбран другой клип, но текущий черновик микшера не применён.\nДа — отбросить черновик и открыть новый клип.\nНет — оставить прежний микшер для применения или отмены.")
    })
}
unsafe fn open_inner(
    owner: HWND,
    mixer: &AudioMixer,
    selected: Option<(u64, &str, &AudioClip)>,
    show: bool,
    confirm_discard: impl FnOnce(HWND) -> bool,
) -> Result<HWND, String> {
    let desired_uid = selected.as_ref().map(|(uid, _, _)| *uid);
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        let (same, dirty) = state(existing).map_or((false, false), |s| {
            (s.clip.as_ref().map(|c| c.edit.uid) == desired_uid, s.dirty)
        });
        if same && dirty {
            // Preserve explicit in-progress edits to exactly this UID.
            if show {
                ShowWindow(existing, SW_SHOWNORMAL);
                SetForegroundWindow(existing);
            }
            return Ok(existing);
        }
        if !same && dirty && !confirm_discard(existing) {
            if show {
                ShowWindow(existing, SW_SHOWNORMAL);
                SetForegroundWindow(existing);
            }
            return Err(
                "Микшер оставлен у прежнего клипа. Примените или отмените его черновик.".into(),
            );
        }
        // Clean snapshots retarget even if the same UID changed by Undo. A dirty
        // different UID reaches here only after explicit discard confirmation.
        DestroyWindow(existing);
    }
    let selected = selected.map(|(uid, name, clip)| SelectedClip {
        name: name.into(),
        auto_bus: AudioBus::classify(&clip.path),
        edit: ClipMixChange {
            uid,
            bus: clip.bus,
            gain: clip.gain,
            pan: clip.pan,
            spatial: clip.spatial,
        },
    });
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
        w("Vital Filmmaker | Звуковой микшер").as_ptr(),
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
        return Err("Не удалось открыть микшер".into());
    }
    let dark = 1i32;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let mut edits = [null_mut(); 12];
    let regular = font(14, 400);
    let bold = font(17, 600);
    for i in 0..if selected.is_some() { 12 } else { 5 } {
        let b = match i {
            0..=4 => bus_edit(i),
            5 => clip_gain(),
            6 => clip_pan(),
            7..=9 => spatial_xyz(i - 7),
            10 => spatial_near(),
            _ => spatial_far(),
        };
        edits[i] = CreateWindowExW(
            0,
            w("EDIT").as_ptr(),
            w("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            b.left + 5,
            b.top + 4,
            b.right - b.left - 10,
            b.bottom - b.top - 8,
            hwnd,
            (EDIT_BASE + i) as HMENU,
            module,
            null(),
        );
        if edits[i].is_null() {
            DeleteObject(regular as HGDIOBJ);
            DeleteObject(bold as HGDIOBJ);
            DestroyWindow(hwnd);
            return Err("Не удалось создать поле микшера".into());
        }
        SendMessageW(edits[i], WM_SETFONT, regular as usize, 1);
        SendMessageW(edits[i], 0x00c5, 24, 0);
        let prev = SetWindowLongPtrW(edits[i], GWLP_WNDPROC, edit_proc as *const () as isize);
        SetWindowLongPtrW(edits[i], GWLP_USERDATA, prev);
    }
    let s = Box::new(State {
        owner,
        mixer: mixer.clone(),
        clip: selected,
        edits,
        regular,
        bold,
        brush: CreateSolidBrush(LIST_BG),
        error: false,
        dirty: false,
    });
    reload(&s);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
    if SetPropW(owner, w(PROP).as_ptr(), hwnd) == 0 {
        DestroyWindow(hwnd);
        return Err("Не удалось связать окно микшера с проектом".into());
    }
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    }
    Ok(hwnd)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retargeted_mixer_keeps_or_discards_draft_explicitly_and_delivers_spatial() {
        unsafe {
            let owner = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                w("Mixer QA owner").as_ptr(),
                WS_POPUP,
                0,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!owner.is_null());
            let mixer = AudioMixer::default();
            let a: AudioClip = serde_json::from_str(
                r#"{"path":{"kind":"game","path":"sounds/VOICES/test.wav"},"duration":2.0}"#,
            )
            .unwrap();
            let mut b = a.clone();
            b.path = vital_filmmaker::audio::AudioPath::Game("sounds/AMB/test.wav".into());
            b.set_spatial([3., 4., 5.], 2., 90.);
            let first = open_inner(owner, &mixer, Some((1, "A", &a)), false, |_| {
                panic!("clean open")
            })
            .unwrap();
            assert_eq!(
                state(first).unwrap().clip.as_ref().unwrap().auto_bus,
                AudioBus::Voice
            );
            let edit = state(first).unwrap().edits[5];
            set_edit(edit, 0.5);
            assert!(has_dirty(owner));
            // Keep same-UID draft and explicitly refuse retargeting a dirty old selection.
            assert_eq!(
                open_inner(owner, &mixer, Some((1, "A", &a)), false, |_| panic!(
                    "same UID"
                ))
                .unwrap(),
                first
            );
            assert!(open_inner(owner, &mixer, Some((2, "B", &b)), false, |_| false).is_err());
            assert_eq!(state(first).unwrap().clip.as_ref().unwrap().edit.uid, 1);
            assert_eq!(read(edit, 0., 400.), Some(0.5));
            let dialog = open_inner(owner, &mixer, Some((2, "B", &b)), false, |_| true).unwrap();
            assert_eq!(state(dialog).unwrap().clip.as_ref().unwrap().edit.uid, 2);
            assert_eq!(
                state(dialog).unwrap().clip.as_ref().unwrap().auto_bus,
                AudioBus::Environment
            );
            let edits = state(dialog).unwrap().edits;
            assert_eq!(read_metres(edits[7]), Some(3.));
            assert_eq!(read_metres(edits[11]), Some(90.));
            let mut msg: MSG = zeroed();
            assert_eq!(
                PeekMessageW(&mut msg, owner, MIXER_CHANGED, MIXER_CHANGED, PM_REMOVE),
                0,
                "discard must not apply A"
            );
            set_metres(edits[7], 14.5);
            set_metres(edits[8], -2.);
            set_metres(edits[9], 8.);
            set_metres(edits[10], 10.);
            set_metres(edits[11], 5.);
            submit(dialog);
            assert_ne!(
                IsWindow(dialog),
                0,
                "invalid distance may not close or apply"
            );
            assert_eq!(
                PeekMessageW(&mut msg, owner, MIXER_CHANGED, MIXER_CHANGED, PM_REMOVE),
                0
            );
            set_metres(edits[11], 75.);
            submit(dialog);
            assert_eq!(IsWindow(dialog), 0);
            assert_ne!(
                PeekMessageW(&mut msg, owner, MIXER_CHANGED, MIXER_CHANGED, PM_REMOVE),
                0
            );
            let change = *Box::from_raw(msg.lParam as *mut MixerChange);
            let c = change.clip.unwrap();
            assert_eq!(c.uid, 2);
            assert_eq!(
                c.spatial,
                Some(SpatialSource {
                    position: [14.5, -2., 8.],
                    reference_distance: 10.,
                    far_distance: 75.
                })
            );
            // Opening without a selection and choosing a clip must recreate controls.
            let empty = open_inner(owner, &mixer, None, false, |_| false).unwrap();
            assert!(state(empty).unwrap().edits[7].is_null());
            let selected = open_inner(owner, &mixer, Some((1, "A", &a)), false, |_| {
                panic!("clean retarget")
            })
            .unwrap();
            assert!(!state(selected).unwrap().edits[7].is_null());
            let b = spatial_toggle();
            let lp = (b.left + 5) as isize | (((b.top + 5) as isize) << 16);
            SendMessageW(selected, WM_LBUTTONDOWN, 0, lp);
            assert!(state(selected)
                .unwrap()
                .clip
                .as_ref()
                .unwrap()
                .edit
                .spatial
                .is_some());
            SendMessageW(selected, WM_LBUTTONDOWN, 0, lp);
            submit(selected);
            assert_ne!(
                PeekMessageW(&mut msg, owner, MIXER_CHANGED, MIXER_CHANGED, PM_REMOVE),
                0
            );
            let change = *Box::from_raw(msg.lParam as *mut MixerChange);
            assert!(change.clip.unwrap().spatial.is_none());
            close(owner);
            DestroyWindow(owner);
        }
    }
    #[test]
    fn percentage_parser_limits_and_legacy_center() {
        assert_eq!(parse_percent("100", 0., 400.), Some(1.));
        assert_eq!(parse_percent("-100", -100., 100.), Some(-1.));
        assert_eq!(parse_percent("25,5%", 0., 400.), Some(0.255));
        assert_eq!(parse_percent("NaN", 0., 400.), None);
        assert_eq!(parse_percent("401", 0., 400.), None);
        assert_eq!(parse_percent("-1", 0., 400.), None);
    }
}
