use super::*;
use vital_filmmaker::dialogue::{SubtitleCue, SubtitleTrack};

pub(super) const DIALOGUE_CHANGED: u32 = WM_APP + 29;
pub(super) struct DialogueChange {
    pub track: SubtitleTrack,
}

const CLASS: &str = "VitalDialogueEditor";
const PROP: &str = "VitalDialogueEditorWindow";
const WIDTH: i32 = 780;
const HEIGHT: i32 = 548;
const LIST_ID: usize = 1200;
const EDIT_IDS: [usize; 4] = [1201, 1202, 1203, 1204];
const EDIT_LIMITS: [usize; 4] = [200, 30, 30, 32_768];
const LIMIT_CUES: usize = 50_000;
const APPLIED: RECT = RECT {
    left: 570,
    top: 505,
    right: 762,
    bottom: 537,
};
const CANCEL: RECT = RECT {
    left: 411,
    top: 505,
    right: 560,
    bottom: 537,
};
const CLEAR: RECT = RECT {
    left: 18,
    top: 440,
    right: 326,
    bottom: 472,
};
const ADD: RECT = RECT {
    left: 348,
    top: 400,
    right: 482,
    bottom: 432,
};
const REPLACE: RECT = RECT {
    left: 492,
    top: 400,
    right: 626,
    bottom: 432,
};
const DELETE: RECT = RECT {
    left: 636,
    top: 400,
    right: 762,
    bottom: 432,
};
const TRANSCRIPT: RECT = RECT {
    left: 348,
    top: 440,
    right: 762,
    bottom: 472,
};

fn input_box(i: usize) -> RECT {
    match i {
        0 => r(348, 92, 414, 32),
        1 => r(348, 163, 202, 32),
        2 => r(560, 163, 202, 32),
        _ => r(348, 229, 414, 158),
    }
}
fn inner(b: RECT) -> RECT {
    r(
        b.left + 5,
        b.top + 5,
        b.right - b.left - 10,
        b.bottom - b.top - 10,
    )
}
fn list_box() -> RECT {
    r(18, 92, 308, 339)
}
fn clean_span(span: Option<(f32, f32)>) -> Option<(f32, f32)> {
    span.filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0. && *b <= 3600. && *a < *b)
}
fn parse_seconds(value: &str) -> Option<f32> {
    let v = value.trim().replace(',', ".").parse::<f32>().ok()?;
    (v.is_finite() && (0.0..=3600.).contains(&v)).then_some(v)
}
fn fmt_seconds(v: f32) -> String {
    format!("{v:.3}").replace('.', ",")
}
fn parse_cue(speaker: &str, start: &str, end: &str, text: &str) -> Result<SubtitleCue, String> {
    let start = parse_seconds(start).ok_or("Укажите начало от 0 до 3600 секунд.")?;
    let end = parse_seconds(end).ok_or("Укажите конец от 0 до 3600 секунд.")?;
    let cue = SubtitleCue {
        start,
        end,
        speaker: speaker.trim().to_owned(),
        text: text.trim().replace("\r\n", "\n").replace('\r', "\n"),
    };
    if !cue.valid() {
        return Err("Конец позже начала; текст обязателен. Имя без [ ] и переносов.".into());
    }
    if cue.text.lines().any(|l| l.trim().is_empty()) {
        return Err("Внутри реплики не должно быть пустых строк (формат SRT).".into());
    }
    Ok(cue)
}
fn cue_label(c: &SubtitleCue) -> String {
    let preview = c.display_text();
    let mut label = format!("{} — {}  |  ", fmt_seconds(c.start), fmt_seconds(c.end),);
    label.extend(
        preview
            .chars()
            .take(80)
            .map(|c| if c.is_control() { ' ' } else { c }),
    );
    if preview.chars().count() > 80 {
        label.push('…');
    }
    label
}

struct State {
    owner: HWND,
    track: SubtitleTrack,
    source_span: Option<(f32, f32)>,
    selected: Option<usize>,
    list: HWND,
    edits: [HWND; 4],
    regular: HFONT,
    bold: HFONT,
    brush: HBRUSH,
    status: String,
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
unsafe fn read_text(edit: HWND, limit: usize) -> Result<String, String> {
    let n = GetWindowTextLengthW(edit).max(0) as usize;
    if n > limit {
        return Err("Слишком длинный текст.".into());
    }
    let mut buf = vec![0u16; n + 1];
    let actual = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    Ok(String::from_utf16_lossy(&buf[..actual]))
}
unsafe fn fields(hwnd: HWND) -> Result<[String; 4], String> {
    let edits = state(hwnd).ok_or("Окно редактора закрыто.")?.edits;
    Ok([
        read_text(edits[0], EDIT_LIMITS[0])?,
        read_text(edits[1], EDIT_LIMITS[1])?,
        read_text(edits[2], EDIT_LIMITS[2])?,
        read_text(edits[3], EDIT_LIMITS[3])?,
    ])
}
unsafe fn change_status(hwnd: HWND, value: impl Into<String>, error: bool) {
    if let Some(s) = state(hwnd) {
        s.status = value.into();
        s.error = error;
    }
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn set_fields(hwnd: HWND, cue: Option<SubtitleCue>) {
    let Some(s) = state(hwnd) else { return };
    let edits = s.edits;
    let (a, b) = s.source_span.unwrap_or((0., 2.));
    let defaults = cue.unwrap_or(SubtitleCue {
        start: a,
        end: b,
        speaker: String::new(),
        text: String::new(),
    });
    let values = [
        defaults.speaker,
        fmt_seconds(defaults.start),
        fmt_seconds(defaults.end),
        defaults.text.replace('\n', "\r\n"),
    ];
    for (edit, text) in edits.into_iter().zip(values) {
        SetWindowTextW(edit, w(&text).as_ptr());
    }
}
unsafe fn refresh_list(hwnd: HWND) {
    let Some(s) = state(hwnd) else { return };
    let list = s.list;
    let selected = s.selected;
    let rows = s.track.cues.iter().map(cue_label).collect::<Vec<_>>();
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for row in rows {
        SendMessageW(list, LB_ADDSTRING, 0, w(&row).as_ptr() as isize);
    }
    SendMessageW(list, LB_SETCURSEL, selected.unwrap_or(usize::MAX), 0);
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, null(), 1);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn load_selected(hwnd: HWND, index: Option<usize>) {
    let cue = {
        let Some(s) = state(hwnd) else { return };
        s.selected = index.filter(|i| *i < s.track.cues.len());
        s.selected.map(|i| s.track.cues[i].clone())
    };
    set_fields(hwnd, cue);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn edit_cue(hwnd: HWND, replacing: bool) {
    let answer = fields(hwnd).and_then(|v| parse_cue(&v[0], &v[1], &v[2], &v[3]));
    let cue = match answer {
        Ok(c) => c,
        Err(e) => {
            change_status(hwnd, e, true);
            return;
        }
    };
    let new_index = {
        let Some(s) = state(hwnd) else { return };
        if replacing {
            let Some(i) = s.selected.filter(|i| *i < s.track.cues.len()) else {
                change_status(hwnd, "Выберите реплику для изменения.", true);
                return;
            };
            s.track.cues.remove(i);
        } else if s.track.cues.len() >= LIMIT_CUES {
            change_status(hwnd, "Слишком много реплик.", true);
            return;
        }
        let i = s.track.cues.partition_point(|c| c.start <= cue.start);
        s.track.cues.insert(i, cue.clone());
        s.selected = Some(i);
        i
    };
    refresh_list(hwnd);
    load_selected(hwnd, Some(new_index));
    change_status(
        hwnd,
        if replacing {
            "Реплика обновлена."
        } else {
            "Реплика добавлена."
        },
        false,
    );
}
unsafe fn delete_selected(hwnd: HWND) {
    let selected = {
        let Some(s) = state(hwnd) else { return };
        let Some(i) = s.selected.filter(|i| *i < s.track.cues.len()) else {
            change_status(hwnd, "Выберите реплику для удаления.", true);
            return;
        };
        s.track.cues.remove(i);
        s.selected = if s.track.cues.is_empty() {
            None
        } else {
            Some(i.min(s.track.cues.len() - 1))
        };
        s.selected
    };
    refresh_list(hwnd);
    load_selected(hwnd, selected);
    change_status(hwnd, "Реплика удалена из черновика.", false);
}
unsafe fn transcript(hwnd: HWND) {
    let Some((start, end)) = state(hwnd).and_then(|s| s.source_span) else {
        change_status(hwnd, "Выберите звуковую реплику на монтаже.", true);
        return;
    };
    let [speaker, _, _, text] = match fields(hwnd) {
        Ok(fields) => fields,
        Err(e) => {
            change_status(hwnd, e, true);
            return;
        }
    };
    let draft = match SubtitleTrack::from_transcript(&text, start, end, speaker.trim()) {
        Ok(track) => track,
        Err(e) => {
            change_status(hwnd, format!("Не удалось разметить текст: {e}"), true);
            return;
        }
    };
    let added = {
        let Some(s) = state(hwnd) else { return };
        if s.track.cues.len().saturating_add(draft.cues.len()) > LIMIT_CUES {
            change_status(hwnd, "Слишком много реплик.", true);
            return;
        }
        let count = draft.cues.len();
        s.track.cues.extend(draft.cues);
        s.track.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        s.selected = None;
        count
    };
    refresh_list(hwnd);
    load_selected(hwnd, None);
    change_status(
        hwnd,
        format!("Добавлено {added} реплик. Уточните тайминг вручную."),
        false,
    );
}
unsafe fn apply(hwnd: HWND) {
    let Some(s) = state(hwnd) else { return };
    let owner = s.owner;
    // Refuse to deliver malformed project data; preserve current draft for correction.
    if s.track.cues.len() > LIMIT_CUES || !s.track.cues.iter().all(SubtitleCue::valid) {
        change_status(hwnd, "Исправьте неверные реплики перед сохранением.", true);
        return;
    }
    let p = Box::into_raw(Box::new(DialogueChange {
        track: s.track.clone(),
    }));
    if PostMessageW(owner, DIALOGUE_CHANGED, 0, p as isize) != 0 {
        DestroyWindow(hwnd);
    } else {
        drop(Box::from_raw(p));
        change_status(hwnd, "Не удалось передать изменения проекту.", true);
    }
}
unsafe fn draw_btn(dc: HDC, s: &State, b: RECT, label: &str, enabled: bool, primary: bool) {
    let back = if primary {
        ACC
    } else if enabled {
        CARD
    } else {
        LIST_BG
    };
    let fg = if primary {
        INK
    } else if enabled {
        FG
    } else {
        SOFT
    };
    rounded(dc, b, back, if primary { ACC } else { LINE }, 7);
    centered(dc, if primary { s.bold } else { s.regular }, fg, b, label);
}

unsafe extern "system" fn child_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && wp == 0x1b {
        PostMessageW(GetParent(hwnd), WM_CLOSE, 0, 0);
        return 0;
    }
    let prev = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if prev != 0 {
        let old: WNDPROC = std::mem::transmute(prev);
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
    if state(hwnd).is_none() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let Some(s) = state(hwnd) else { return 0 };
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            fill(dc, r(0, 0, WIDTH, HEIGHT), BG);
            fill(dc, r(0, 0, WIDTH, 57), HEADER);
            txt(dc, s.bold, ACC, 18, 8, "Субтитры и диалог");
            txt(
                dc,
                s.regular,
                SOFT,
                18,
                32,
                "Текст, персонаж, начало и конец. Все изменения применяются после сохранения.",
            );
            txt(
                dc,
                s.bold,
                FG,
                18,
                66,
                &format!("Реплики  ({})", s.track.cues.len()),
            );
            rounded(dc, list_box(), LIST_BG, LINE, 6);
            txt(dc, s.regular, FG, 348, 69, "Персонаж / говорящий");
            txt(dc, s.regular, FG, 348, 140, "Начало, сек.");
            txt(dc, s.regular, FG, 560, 140, "Конец, сек.");
            txt(dc, s.bold, FG, 348, 204, "Текст реплики / готовый текст");
            for i in 0..4 {
                rounded(dc, input_box(i), LIST_BG, LINE, 6);
            }
            draw_btn(dc, s, CLEAR, "Новая реплика (очистить поля)", true, false);
            draw_btn(dc, s, ADD, "Добавить", true, false);
            draw_btn(dc, s, REPLACE, "Обновить", s.selected.is_some(), false);
            draw_btn(dc, s, DELETE, "Удалить", s.selected.is_some(), false);
            draw_btn(
                dc,
                s,
                TRANSCRIPT,
                "Разметить готовый текст по звуковой реплике",
                s.source_span.is_some(),
                false,
            );
            let audio = s
                .source_span
                .map(|(a, b)| format!("Звук  {} — {} сек.", fmt_seconds(a), fmt_seconds(b)))
                .unwrap_or_else(|| "Звуковая реплика не выбрана".into());
            clipped(dc, s.regular, SOFT, r(18, 475, 308, 22), &audio);
            clipped(
                dc,
                s.regular,
                if s.error { GOLD } else { SOFT },
                r(348, 475, 414, 22),
                &s.status,
            );
            draw_btn(dc, s, CANCEL, "Отмена", true, false);
            draw_btn(dc, s, APPLIED, "Сохранить субтитры", true, true);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
            let Some(s) = state(hwnd) else { return 0 };
            let dc = wp as HDC;
            SetTextColor(dc, FG);
            SetBkColor(dc, LIST_BG);
            s.brush as isize
        }
        WM_COMMAND if (wp & 0xffff) == LIST_ID && (wp >> 16) as u16 == LBN_SELCHANGE as u16 => {
            let list = state(hwnd).unwrap().list;
            let n = SendMessageW(list, LB_GETCURSEL, 0, 0);
            let index = (n >= 0).then_some(n as usize);
            load_selected(hwnd, index);
            change_status(hwnd, "Редактируйте поля и нажмите «Обновить».", false);
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if hit(APPLIED, x, y) {
                apply(hwnd)
            } else if hit(CANCEL, x, y) {
                DestroyWindow(hwnd);
            } else if hit(ADD, x, y) {
                edit_cue(hwnd, false)
            } else if hit(REPLACE, x, y) {
                edit_cue(hwnd, true)
            } else if hit(DELETE, x, y) {
                delete_selected(hwnd)
            } else if hit(TRANSCRIPT, x, y) {
                transcript(hwnd)
            } else if hit(CLEAR, x, y) {
                if let Some(s) = state(hwnd) {
                    s.selected = None;
                }
                refresh_list(hwnd);
                load_selected(hwnd, None);
                change_status(hwnd, "Введите текст и время новой реплики.", false);
            }
            0
        }
        WM_KEYDOWN if wp == 0x1b => {
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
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
    track: &SubtitleTrack,
    audio_span: Option<(f32, f32)>,
) -> Result<HWND, String> {
    open_inner(owner, track, audio_span, true)
}
unsafe fn open_inner(
    owner: HWND,
    track: &SubtitleTrack,
    audio_span: Option<(f32, f32)>,
    show: bool,
) -> Result<HWND, String> {
    let span = clean_span(audio_span);
    let existing = GetPropW(owner, w(PROP).as_ptr());
    if !existing.is_null() && IsWindow(existing) != 0 {
        // Never overwrite an unsaved draft when opening the modeless window again.
        if let Some(s) = state(existing) {
            s.source_span = span;
        }
        InvalidateRect(existing, null(), 0);
        if show {
            ShowWindow(existing, SW_SHOWNORMAL);
            SetForegroundWindow(existing);
        }
        return Ok(existing);
    }
    if track.cues.len() > LIMIT_CUES {
        return Err("Слишком много реплик.".into());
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
    let mut frame = r(0, 0, WIDTH, HEIGHT);
    AdjustWindowRectEx(&mut frame, style, 0, ex);
    let mut owner_rect: RECT = zeroed();
    GetWindowRect(owner, &mut owner_rect);
    let fw = frame.right - frame.left;
    let fh = frame.bottom - frame.top;
    let hwnd = CreateWindowExW(
        ex,
        w(CLASS).as_ptr(),
        w("Vital Filmmaker | Субтитры и диалоги").as_ptr(),
        style,
        owner_rect.left + (owner_rect.right - owner_rect.left - fw) / 2,
        owner_rect.top + (owner_rect.bottom - owner_rect.top - fh) / 2,
        fw,
        fh,
        owner,
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        return Err("Не удалось создать редактор субтитров.".into());
    }
    let dark: i32 = 1;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    let a = inner(list_box());
    let list = CreateWindowExW(
        0,
        w("LISTBOX").as_ptr(),
        w("").as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
        a.left,
        a.top,
        a.right - a.left,
        a.bottom - a.top,
        hwnd,
        LIST_ID as HMENU,
        module,
        null(),
    );
    let mut edits = [null_mut(); 4];
    for i in 0..4 {
        let b = inner(input_box(i));
        let edit_style = if i == 3 {
            WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32
        } else {
            ES_AUTOHSCROLL as u32
        };
        edits[i] = CreateWindowExW(
            0,
            w("EDIT").as_ptr(),
            w("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | edit_style,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            hwnd,
            EDIT_IDS[i] as HMENU,
            module,
            null(),
        );
    }
    if list.is_null() || edits.iter().any(|e| e.is_null()) {
        DestroyWindow(hwnd);
        return Err("Не удалось создать поля редактора.".into());
    }
    let mut draft = track.clone();
    draft.cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    let selected = (!draft.cues.is_empty()).then_some(0);
    let s = Box::new(State {
        owner,
        track: draft,
        source_span: span,
        selected,
        list,
        edits,
        regular: font(14, 400),
        bold: font(16, 600),
        brush: CreateSolidBrush(LIST_BG),
        status: "Готовый текст: одна строка = одна реплика.".into(),
        error: false,
    });
    SendMessageW(list, WM_SETFONT, s.regular as usize, 1);
    for (i, edit) in edits.into_iter().enumerate() {
        SendMessageW(edit, WM_SETFONT, s.regular as usize, 1);
        SendMessageW(edit, 0x00c5, EDIT_LIMITS[i], 0);
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
    if SetPropW(owner, w(PROP).as_ptr(), hwnd) == 0 {
        DestroyWindow(hwnd);
        return Err("Не удалось связать редактор с проектом.".into());
    }
    for child in edits.into_iter().chain(Some(list)) {
        let prev = SetWindowLongPtrW(child, GWLP_WNDPROC, child_proc as *const () as isize);
        SetWindowLongPtrW(child, GWLP_USERDATA, prev);
    }
    refresh_list(hwnd);
    load_selected(hwnd, selected);
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetFocus(edits[3]);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_and_layout() {
        assert_eq!(parse_seconds("1,125"), Some(1.125));
        assert_eq!(parse_seconds("0"), Some(0.));
        assert!(parse_seconds("NaN").is_none());
        assert!(parse_cue("Sol", "3", "2", "Test").is_err());
        assert!(parse_cue("Sol", "3", "4", "A\n\nB").is_err());
        assert!(parse_cue("Sol", "3", "4", "A\r\nB").is_ok());
        let all = [
            list_box(),
            input_box(0),
            input_box(1),
            input_box(2),
            input_box(3),
            CLEAR,
            ADD,
            REPLACE,
            DELETE,
            TRANSCRIPT,
            APPLIED,
            CANCEL,
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(a.left >= 0 && a.top >= 0 && a.right <= WIDTH && a.bottom <= HEIGHT);
            for b in &all[i + 1..] {
                assert!(
                    a.right <= b.left
                        || b.right <= a.left
                        || a.bottom <= b.top
                        || b.bottom <= a.top
                );
            }
        }
    }
    #[test]
    fn native_modeless_edit_transcript_delivery() {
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
            let empty = SubtitleTrack::default();
            let dialog = open_inner(owner, &empty, Some((5., 9.)), false).unwrap();
            assert_eq!(
                open_inner(owner, &empty, Some((5., 9.)), false).unwrap(),
                dialog
            );
            let edits = state(dialog).unwrap().edits;
            let write = |i: usize, t: &str| {
                SetWindowTextW(edits[i], w(t).as_ptr());
            };
            write(0, "Sol");
            write(1, "2,5");
            write(2, "4");
            write(3, "First line");
            edit_cue(dialog, false);
            assert_eq!(state(dialog).unwrap().track.cues.len(), 1);
            write(2, "1");
            edit_cue(dialog, true);
            assert!(state(dialog).unwrap().error);
            assert_eq!(state(dialog).unwrap().track.cues[0].end, 4.);
            write(2, "4,5");
            edit_cue(dialog, true);
            assert_eq!(state(dialog).unwrap().track.cues[0].end, 4.5);
            write(3, "One\r\nLong second line");
            transcript(dialog);
            assert_eq!(state(dialog).unwrap().track.cues.len(), 3);
            load_selected(dialog, Some(0));
            delete_selected(dialog);
            assert_eq!(state(dialog).unwrap().track.cues.len(), 2);
            apply(dialog);
            assert_eq!(IsWindow(dialog), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut msg,
                    owner,
                    DIALOGUE_CHANGED,
                    DIALOGUE_CHANGED,
                    PM_REMOVE
                ),
                0
            );
            let result = Box::from_raw(msg.lParam as *mut DialogueChange);
            assert_eq!(result.track.cues.len(), 2);
            assert_eq!(result.track.cues.first().unwrap().start, 5.);
            assert_eq!(result.track.cues.last().unwrap().end, 9.);
            assert!(GetPropW(owner, w(PROP).as_ptr()).is_null());
            DestroyWindow(owner);
        }
    }
}
