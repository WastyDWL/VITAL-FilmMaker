use super::*;
use std::os::windows::ffi::OsStringExt;
use windows::{
    core::{IUnknown, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
            FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    },
};

pub(super) const CUTSCENE_EXPORT: u32 = WM_APP + 31;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExportRequest {
    pub name: String,
    pub smid: u16,
    pub fps: u32,
    /// Parent of the generated mod package, not the installed game directory.
    pub output: PathBuf,
}

const CLASS: &str = "VitalCutsceneExportDialog";
const PROP: &str = "VitalCutsceneExportDialogWindow";
const WIDTH: i32 = 680;
const HEIGHT: i32 = 438;
const EDIT_IDS: [usize; 3] = [981, 982, 983];
const FPS_PRESETS: [u32; 6] = [24, 25, 30, 50, 60, 120];
const FOLDER: RECT = RECT {
    left: 493,
    top: 274,
    right: 664,
    bottom: 307,
};
const CANCEL: RECT = RECT {
    left: 16,
    top: 391,
    right: 334,
    bottom: 426,
};
const EXPORT: RECT = RECT {
    left: 346,
    top: 391,
    right: 664,
    bottom: 426,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    id: String,
    smid: u16,
    fps: u32,
    label: String,
}
struct State {
    owner: HWND,
    edits: [HWND; 3],
    source: Source,
    output: Option<PathBuf>,
    error: Option<String>,
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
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

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !s.to_ascii_uppercase().starts_with("SCENE-")
}
fn numeric<T: std::str::FromStr>(s: &str) -> Option<T> {
    let v = s.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}
fn parse_smid(s: &str) -> Option<u16> {
    numeric(s)
}
fn parse_fps(s: &str) -> Option<u32> {
    let v = numeric::<u32>(s)?;
    (1..=240).contains(&v).then_some(v)
}
fn initial_name(s: &str) -> String {
    let input = if s.to_ascii_uppercase().starts_with("SCENE-") {
        &s[6..]
    } else {
        s
    };
    if valid_name(input) {
        input.into()
    } else {
        "NEW_SCENE".into()
    }
}
fn edit_box(i: usize) -> RECT {
    match i {
        0 => r(16, 94, 420, 33),
        1 => r(454, 94, 210, 33),
        _ => r(16, 166, 96, 33),
    }
}
fn edit_rect(i: usize) -> RECT {
    let b = edit_box(i);
    r(
        b.left + 6,
        b.top + 5,
        b.right - b.left - 12,
        b.bottom - b.top - 8,
    )
}
fn fps_button(i: usize) -> RECT {
    r(120 + i as i32 * 91, 166, 88, 33)
}
fn validate_output(p: &std::path::Path) -> bool {
    p.is_absolute() && p.is_dir()
}
unsafe fn state(hwnd: HWND) -> Option<&'static mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}
unsafe fn field(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..len])
}
unsafe fn draw_btn(dc: HDC, s: &State, a: RECT, label: &str, active: bool) {
    rounded(
        dc,
        a,
        if active { SELECTED } else { CARD },
        if active { ACC } else { LINE },
        7,
    );
    centered(dc, s.regular, if active { ACC } else { FG }, a, label);
}

/// Use the modern native folder picker; selecting a folder does not write anything.
unsafe fn choose_folder(hwnd: HWND) -> windows::core::Result<Option<PathBuf>> {
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    let result = (|| -> windows::core::Result<Option<PathBuf>> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(PCWSTR(
            w("Vital Filmmaker — отдельная папка экспорта").as_ptr(),
        ))?;
        dialog.SetOkButtonLabel(PCWSTR(w("Выбрать папку").as_ptr()))?;
        match dialog.Show(Some(DxHwnd(hwnd))) {
            Ok(()) => {}
            Err(e) if e.code().0 as u32 == 0x800704C7 => return Ok(None),
            Err(e) => return Err(e),
        }
        let item = dialog.GetResult()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = std::ffi::OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(value)))
    })();
    CoUninitialize();
    result
}
unsafe fn load_source(hwnd: HWND, source: Source) {
    let edits = {
        let Some(s) = state(hwnd) else { return };
        s.source = source.clone();
        s.output = None;
        s.error = None;
        s.edits
    };
    for (edit, value) in
        edits
            .into_iter()
            .zip([source.id, source.smid.to_string(), source.fps.to_string()])
    {
        SetWindowTextW(edit, w(&value).as_ptr());
    }
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn apply(hwnd: HWND) {
    let action = {
        let Some(s) = state(hwnd) else { return };
        let name = field(s.edits[0]);
        let smid = parse_smid(&field(s.edits[1]));
        let fps = parse_fps(&field(s.edits[2]));
        let output = s.output.clone().filter(|p| validate_output(p));
        if !valid_name(&name) {
            s.error =
                Some("ID: только A–Z, a–z, 0–9, _ и -, от 1 до 64 символов, без SCENE-.".into());
            None
        } else if smid.is_none() {
            s.error = Some("SMID: целое число от 0 до 65535.".into());
            None
        } else if fps.is_none() {
            s.error = Some("FPS: целое число от 1 до 240.".into());
            None
        } else if output.is_none() {
            s.error = Some("Выберите отдельную существующую папку для экспорта.".into());
            None
        } else {
            Some((
                s.owner,
                ExportRequest {
                    name,
                    smid: smid.unwrap(),
                    fps: fps.unwrap(),
                    output: output.unwrap(),
                },
            ))
        }
    };
    if let Some((owner, request)) = action {
        let p = Box::into_raw(Box::new(request));
        if PostMessageW(owner, CUTSCENE_EXPORT, 0, p as isize) != 0 {
            DestroyWindow(hwnd);
            return;
        }
        drop(Box::from_raw(p));
        if let Some(s) = state(hwnd) {
            s.error = Some("Не удалось передать запрос на экспорт.".into());
        }
    }
    InvalidateRect(hwnd, null(), 0);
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
            fill(dc, r(0, 0, WIDTH, 56), HEADER);
            txt(dc, s.bold, ACC, 16, 8, "Экспорт кат-сцены Xenus");
            clipped(dc, s.regular, SOFT, r(16, 31, 648, 20), &s.source.label);
            txt(dc, s.bold, FG, 16, 68, "Идентификатор (без SCENE-)");
            txt(dc, s.bold, FG, 454, 68, "SMID клетки");
            let id = field(s.edits[0]);
            let current_smid = parse_smid(&field(s.edits[1]));
            let current_fps = parse_fps(&field(s.edits[2]));
            for (i, ok) in [
                valid_name(&id),
                current_smid.is_some(),
                current_fps.is_some(),
            ]
            .into_iter()
            .enumerate()
            {
                rounded(dc, edit_box(i), LIST_BG, if ok { LINE } else { GOLD }, 7);
            }
            txt(dc, s.bold, FG, 16, 140, "Частота кадров (FPS)");
            for (i, v) in FPS_PRESETS.iter().enumerate() {
                draw_btn(
                    dc,
                    s,
                    fps_button(i),
                    &v.to_string(),
                    current_fps == Some(*v),
                );
            }
            rounded(dc, r(16, 210, 648, 32), PANEL, LINE, 7);
            let folder = if valid_name(&id) {
                format!("RF2/CUTSCENES/SCENE-{id}/")
            } else {
                "RF2/CUTSCENES/SCENE-<ID>/".into()
            };
            clipped(dc, s.regular, ACC, r(26, 214, 628, 24), &folder);
            txt(
                dc,
                s.bold,
                FG,
                16,
                249,
                "Отдельная папка экспорта (не папка игры)",
            );
            rounded(
                dc,
                r(16, 274, 465, 33),
                LIST_BG,
                if s.output.is_some() { LINE } else { GOLD },
                7,
            );
            let path = s
                .output
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Выберите папку через проводник".into());
            clipped(
                dc,
                s.regular,
                if s.output.is_some() { FG } else { SOFT },
                r(25, 278, 447, 25),
                &path,
            );
            draw_btn(dc, s, FOLDER, "Выбрать папку…", false);
            txt(
                dc,
                s.regular,
                SOFT,
                16,
                319,
                "Камера экспортируется в родной RF2; установленная игра не изменяется.",
            );
            txt(
                dc,
                s.regular,
                SOFT,
                16,
                340,
                "Если выбран оригинал, его актёры и события сохраняются без изменений.",
            );
            let caption = s.error.as_deref().unwrap_or(
                "Готовый пакет создаётся отдельно для ручной установки или передачи моддерам.",
            );
            clipped(
                dc,
                s.regular,
                if s.error.is_some() { GOLD } else { SOFT },
                r(16, 365, 648, 22),
                caption,
            );
            draw_btn(dc, s, CANCEL, "Отмена", false);
            rounded(dc, EXPORT, ACC, ACC, 7);
            centered(dc, s.bold, INK, EXPORT, "Экспортировать кат-сцену");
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
            if hit(EXPORT, x, y) {
                PostMessageW(hwnd, WM_KEYDOWN, 0x0d, 0);
            } else if hit(CANCEL, x, y) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else if hit(FOLDER, x, y) {
                // The picker pumps messages; don't retain a borrowed State across Show.
                let selected = choose_folder(hwnd);
                if let Some(s) = state(hwnd) {
                    match selected {
                        Ok(Some(p)) => {
                            s.output = Some(p);
                            s.error = None;
                        }
                        Ok(None) => {}
                        Err(e) => {
                            s.error = Some(format!("Не удалось открыть папку: {e}"));
                        }
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if let Some(i) = (0..FPS_PRESETS.len()).find(|&i| hit(fps_button(i), x, y)) {
                let edit = s.edits[2];
                SetWindowTextW(edit, w(&FPS_PRESETS[i].to_string()).as_ptr());
                SetFocus(edit);
                SendMessageW(edit, 0x00b1, 0, -1);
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
    initial_id: &str,
    smid: u16,
    fps: u32,
    source_label: &str,
) -> Result<HWND, String> {
    open_inner(
        owner,
        Source {
            id: initial_name(initial_id),
            smid,
            fps: fps.clamp(1, 240),
            label: source_label.into(),
        },
        true,
    )
}
unsafe fn open_inner(owner: HWND, source: Source, show: bool) -> Result<HWND, String> {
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
        w("Vital Filmmaker | Кат-сцена Xenus").as_ptr(),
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
        return Err("Не удалось открыть окно экспорта кат-сцены.".into());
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
            null(),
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
            return Err("Не удалось создать поле экспорта.".into());
        }
    }
    let s = Box::new(State {
        owner,
        edits,
        source: source.clone(),
        output: None,
        error: None,
        regular: font(14, 400),
        bold: font(17, 600),
        brush: CreateSolidBrush(LIST_BG),
    });
    for (i, edit) in edits.into_iter().enumerate() {
        SendMessageW(edit, WM_SETFONT, s.regular as usize, 1);
        SendMessageW(edit, 0x00c5, if i == 0 { 64 } else { 10 }, 0);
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
    fn native_cutscene_input_validation() {
        for n in ["A", "A-01", "My_SCENE", "9", "_"] {
            assert!(valid_name(n));
        }
        for n in [
            "", "SCENE-X", "scene-x", "../X", "A B", "Имя", "A/B", "A.txt",
        ] {
            assert!(!valid_name(n));
        }
        assert!(!valid_name(&"A".repeat(65)));
        assert_eq!(initial_name("SCENE-Original"), "Original");
        assert_eq!(initial_name("../bad"), "NEW_SCENE");
        assert_eq!(parse_smid("65535"), Some(65535));
        assert_eq!(parse_smid("0"), Some(0));
        for n in ["-1", "+1", "65536", "1.5", "foo", ""] {
            assert!(parse_smid(n).is_none());
        }
        for fps in FPS_PRESETS {
            assert_eq!(parse_fps(&fps.to_string()), Some(fps));
        }
        assert_eq!(parse_fps("240"), Some(240));
        for n in ["0", "241", "1.5", "+1", "foo"] {
            assert!(parse_fps(n).is_none());
        }
        assert!(!validate_output(std::path::Path::new("relative")));
    }
    #[test]
    fn modeless_export_delivery_without_writing() {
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
                id: "DEMO".into(),
                smid: 3594,
                fps: 30,
                label: "Новая камера".into(),
            };
            let hwnd = open_inner(owner, source.clone(), false).unwrap();
            let edits = state(hwnd).unwrap().edits;
            apply(hwnd);
            assert!(state(hwnd).unwrap().error.is_some()); // no parent folder
            let temp = std::env::temp_dir();
            state(hwnd).unwrap().output = Some(temp.clone());
            SetWindowTextW(edits[0], w("SCENE-INVALID").as_ptr());
            apply(hwnd);
            assert!(state(hwnd).unwrap().error.is_some());
            SetWindowTextW(edits[0], w("MY_SCENE").as_ptr());
            SetWindowTextW(edits[1], w("3722").as_ptr());
            let b = fps_button(4);
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                0,
                (b.left + 5) as isize | (((b.top + 5) as isize) << 16),
            );
            assert_eq!(field(edits[2]), "60");
            assert_eq!(open_inner(owner, source.clone(), false).unwrap(), hwnd);
            apply(hwnd);
            assert_eq!(IsWindow(hwnd), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(&mut msg, owner, CUTSCENE_EXPORT, CUTSCENE_EXPORT, PM_REMOVE),
                0
            );
            let request = *Box::from_raw(msg.lParam as *mut ExportRequest);
            assert_eq!(
                request,
                ExportRequest {
                    name: "MY_SCENE".into(),
                    smid: 3722,
                    fps: 60,
                    output: temp
                }
            );
            let hwnd = open_inner(owner, source, false).unwrap();
            close(owner);
            assert_eq!(IsWindow(hwnd), 0);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            assert_eq!(
                PeekMessageW(&mut msg, owner, CUTSCENE_EXPORT, CUTSCENE_EXPORT, PM_REMOVE),
                0
            );
            DestroyWindow(owner);
        }
    }
}
