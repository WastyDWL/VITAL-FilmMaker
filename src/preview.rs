use super::*;
use vital_filmmaker::{asset::ClipInfo, model::ActorModel, renderer::Camera, world::MeshScene};

pub(super) const PREVIEW_ACTION: u32 = WM_APP + 12;
pub(super) const PREVIEW_CLOSED: u32 = WM_APP + 15;
const VIEW_INPUT: u32 = WM_APP + 13;
const VIEW_DIRTY: u32 = WM_APP + 14;
const CLIPS: usize = 901;
const FILTER: usize = 902;

#[derive(Clone)]
pub(super) struct ClipRow {
    pub asset: usize,
    pub clip: ClipInfo,
    pub semantic: Option<String>,
}
impl ClipRow {
    fn is_face(&self) -> bool {
        self.semantic
            .as_deref()
            .is_some_and(|s| s.to_ascii_uppercase().starts_with("FACE_"))
    }
    fn caption(&self) -> String {
        if let Some(name) = &self.semantic {
            format!("#{:03}  {}", self.clip.clip_id, name)
        } else {
            format!("#{:03}  QRC", self.clip.clip_id)
        }
    }
    fn timing(&self) -> String {
        format!(
            "{}–{}  ·  {:.2} с  ·  {} FPS",
            self.clip.first,
            self.clip.last,
            self.clip.duration(),
            self.clip.fps
        )
    }
    fn matches_query(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        let aliases = if self
            .semantic
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("FACE_MOUSETALK"))
        {
            "лицо мимика рот губы губ челюсть челюсти речь реплика диалог lip sync mouth jaw"
        } else if self
            .semantic
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("FACE_EYES"))
        {
            "лицо мимика глаза взгляд eyes"
        } else if self
            .semantic
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("FACE_EYELID"))
        {
            "лицо мимика веки моргание blink"
        } else if self.is_face() {
            "лицо мимика face"
        } else if self
            .semantic
            .as_deref()
            .is_some_and(|s| s.to_ascii_uppercase().contains("TALK"))
        {
            "диалог речь разговор talk"
        } else {
            ""
        };
        let haystack = format!("{} {}", self.label().to_lowercase(), aliases);
        q.split_whitespace().all(|word| haystack.contains(word))
    }
    fn label(&self) -> String {
        format!("{}  |  {}", self.caption(), self.timing())
    }
}
pub(super) fn model_clips(
    catalog: &Catalog,
    path: &str,
    model_id: Option<u32>,
    frames: u16,
) -> Vec<ClipRow> {
    let mut out: Vec<_> = catalog
        .assets
        .iter()
        .enumerate()
        .filter_map(|(asset, a)| {
            let c = a.clip.as_ref()?;
            if a.kind != Kind::Animation
                || !a
                    .relative
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(path))
                || c.first >= frames
                || c.last >= frames
                || c.fps == 0
            {
                return None;
            }
            Some(ClipRow {
                asset,
                clip: c.clone(),
                semantic: vital_filmmaker::asset::animation_semantic(a).map(str::to_owned),
            })
        })
        .collect();
    if let Some(mid) = model_id.filter(|m| out.iter().any(|r| r.clip.model_id == *m)) {
        out.retain(|r| r.clip.model_id == mid);
    }
    out.sort_by_key(|r| {
        (
            r.clip.clip_id,
            r.clip.model_id,
            r.clip.first,
            r.clip.last,
            r.clip.fps,
        )
    });
    out.dedup_by_key(|r| (r.clip.clip_id, r.clip.first, r.clip.last, r.clip.fps));
    out
}

struct Geometry {
    view: RECT,
    list: RECT,
    search: RECT,
    groups: [RECT; 2],
    side: RECT,
    scrub: RECT,
    buttons: [RECT; 6],
}
fn geometry(w: i32, h: i32) -> Geometry {
    let side = (w / 3).clamp(245, 320);
    let vw = (w - side - 28).max(100);
    let vh = (h - 195).max(90);
    let view = r(12, 60, vw, vh);
    let side = r(view.right + 8, 60, side - 4, vh);
    let search = r(side.left + 8, 98, side.right - side.left - 16, 27);
    let group_width = (side.right - side.left - 22) / 2;
    let groups = [
        r(side.left + 8, 130, group_width, 26),
        r(side.left + 14 + group_width, 130, group_width, 26),
    ];
    let list = r(
        side.left + 8,
        162,
        side.right - side.left - 16,
        (side.bottom - 170).max(40),
    );
    let scrub = r(12, h - 88, w - 24, 24);
    let widths = [108, 73, 73, 103, 143, 190];
    let avail = (w - 24) / 6;
    let mut x = 12;
    let buttons = std::array::from_fn(|i| {
        let ww = widths[i].min(avail.max(60));
        let b = r(x, h - 50, ww - 5, 33);
        x += ww;
        b
    });
    Geometry {
        view,
        list,
        search,
        groups,
        side,
        scrub,
        buttons,
    }
}
struct Preview {
    owner: HWND,
    view: HWND,
    list: HWND,
    search: HWND,
    font: HFONT,
    bold: HFONT,
    small: HFONT,
    brush: HBRUSH,
    renderer: Renderer,
    name: String,
    details: String,
    clips: Vec<ClipRow>,
    filtered: Vec<usize>,
    face_only: bool,
    selected: Option<usize>,
    add: Option<usize>,
    apply: bool,
    playing: bool,
    t: f32,
    last: Instant,
    mouse: Option<(i32, i32)>,
    scrubbing: bool,
    dirty: bool,
    fit: Camera,
    width: i32,
    height: i32,
    error: Option<String>,
}
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            for f in [self.font, self.bold, self.small] {
                DeleteObject(f as HGDIOBJ);
            }
            DeleteObject(self.brush as HGDIOBJ);
        }
    }
}
impl Preview {
    fn clip(&self) -> Option<&ClipRow> {
        self.selected.and_then(|i| self.clips.get(i))
    }
    fn duration(&self) -> f32 {
        self.clip().map_or(0., |c| c.clip.duration())
    }
    unsafe fn refresh(&mut self) {
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(self.search, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let q = String::from_utf16_lossy(&buf[..n]).to_lowercase();
        self.filtered = self
            .clips
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                ((!self.face_only || c.is_face()) && c.matches_query(&q)).then_some(i)
            })
            .collect();
        SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
        for &i in &self.filtered {
            SendMessageW(
                self.list,
                LB_ADDSTRING,
                0,
                w(&self.clips[i].label()).as_ptr() as isize,
            );
        }
        if self.filtered.is_empty() {
            let message = if self.clips.is_empty() {
                "Нет родных QRC-клипов"
            } else {
                "Ничего не найдено"
            };
            SendMessageW(self.list, LB_ADDSTRING, 0, w(message).as_ptr() as isize);
        }
        if let Some(row) = self
            .selected
            .and_then(|i| self.filtered.iter().position(|v| *v == i))
        {
            SendMessageW(self.list, LB_SETCURSEL, row, 0);
        }
    }
    unsafe fn select(&mut self, i: usize, play: bool) {
        let Some(c) = self.clips.get(i) else { return };
        match self.renderer.assign_clip(0, c.clip.clone()) {
            Ok(()) => {
                self.selected = Some(i);
                self.t = 0.;
                self.playing = play;
                self.last = Instant::now();
                self.dirty = true;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e.to_string());
                self.playing = false;
            }
        }
    }
    unsafe fn seek(&mut self, t: f32) {
        let max = self.clip().map_or(0., |r| {
            (r.clip.first.abs_diff(r.clip.last)) as f32 / r.clip.fps.max(1) as f32
        });
        self.t = t.clamp(0., max);
        self.playing = false;
        self.dirty = true;
    }
    unsafe fn render(&mut self) {
        let dt = self.last.elapsed().as_secs_f32().min(0.15);
        self.last = Instant::now();
        if self.playing && self.duration() > 0. {
            self.t = (self.t + dt) % self.duration();
        }
        if self.playing || self.dirty {
            if let Err(e) = self
                .renderer
                .set_time(self.t)
                .and_then(|_| self.renderer.draw().map_err(std::io::Error::other))
            {
                self.error = Some(e.to_string());
                self.playing = false;
            }
            self.dirty = false;
        }
    }
    unsafe fn paint(&self, dc: HDC) {
        let l = geometry(self.width, self.height);
        fill(dc, r(0, 0, self.width, self.height), BG);
        fill(dc, r(0, 0, self.width, 52), HEADER);
        clipped(
            dc,
            self.bold,
            ACC,
            r(12, 6, self.width - 24, 22),
            &self.name,
        );
        clipped(
            dc,
            self.small,
            SOFT,
            r(12, 29, self.width - 24, 20),
            &self.details,
        );
        rounded(dc, l.side, PANEL, LINE, 9);
        clipped(
            dc,
            self.bold,
            FG,
            r(
                l.side.left + 8,
                l.side.top + 4,
                l.side.right - l.side.left - 16,
                29,
            ),
            &format!("Родные клипы · {}", self.clips.len()),
        );
        let face_count = self.clips.iter().filter(|c| c.is_face()).count();
        let groups = [
            format!("Все ({})", self.clips.len()),
            format!("Лицо ({face_count})"),
        ];
        for i in 0..2 {
            let active = self.face_only == (i == 1);
            rounded(
                dc,
                l.groups[i],
                if active { SELECTED } else { CARD },
                if active { ACC } else { LINE },
                6,
            );
            centered(
                dc,
                self.font,
                if active { ACC } else { FG },
                l.groups[i],
                &groups[i],
            );
        }
        let info = if let Some(e) = &self.error {
            e.clone()
        } else if let Some(c) = self.clip() {
            let frame_idx = (self.t * c.clip.fps.max(1) as f32) as u16;
            let frame = if c.clip.first <= c.clip.last {
                c.clip.first.saturating_add(frame_idx).min(c.clip.last)
            } else {
                c.clip.first.saturating_sub(frame_idx).max(c.clip.last)
            };
            format!(
                "{}   •   Кадр {}   •   {:.2} / {:.2} с   •   {} FPS",
                c.semantic.as_deref().unwrap_or("QRC"),
                frame,
                self.t,
                c.clip.duration(),
                c.clip.fps
            )
        } else {
            "Исходная модель • ЛКМ: орбита • колёсико: масштаб".into()
        };
        clipped(
            dc,
            self.small,
            if self.error.is_some() { GOLD } else { SOFT },
            r(12, l.view.bottom + 3, self.width - 24, 22),
            &info,
        );
        rounded(dc, l.scrub, CARD, LINE, 8);
        let f = if self.duration() > 0. {
            (self.t / self.duration()).clamp(0., 1.)
        } else {
            0.
        };
        let bar = r(
            l.scrub.left + 5,
            l.scrub.top + 8,
            ((l.scrub.right - l.scrub.left - 10) as f32 * f) as i32,
            8,
        );
        if bar.right > bar.left {
            fill(dc, bar, ACC);
        }
        fill(
            dc,
            r(
                l.scrub.left + 4 + ((l.scrub.right - l.scrub.left - 10) as f32 * f) as i32,
                l.scrub.top + 4,
                3,
                16,
            ),
            ACC,
        );
        let labels = [
            if self.playing {
                "Ⅱ Пауза"
            } else {
                "▶ Пуск"
            },
            "− Кадр",
            "+ Кадр",
            "Кадрировать",
            "+ В сцену",
            "Применить клип",
        ];
        for i in 0..6 {
            let enabled = match i {
                0..=2 => self.clip().is_some(),
                4 => self.add.is_some(),
                5 => self.apply && self.clip().is_some(),
                _ => true,
            };
            let b = l.buttons[i];
            rounded(
                dc,
                b,
                if enabled && i == 0 { SELECTED } else { CARD },
                LINE,
                8,
            );
            centered(dc, self.font, if enabled { FG } else { SOFT }, b, labels[i]);
        }
    }
}
pub(super) unsafe fn report(hwnd: HWND, message: &str) {
    if let Some(a) = state(hwnd) {
        a.error = Some(message.to_owned());
        InvalidateRect(hwnd, null(), 0);
    }
}
unsafe fn state(hwnd: HWND) -> Option<&'static mut Preview> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview).as_mut()
}
unsafe extern "system" fn view_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut p: PAINTSTRUCT = zeroed();
            BeginPaint(hwnd, &mut p);
            EndPaint(hwnd, &p);
            PostMessageW(GetParent(hwnd), VIEW_DIRTY, 0, 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            SetFocus(hwnd);
            SetCapture(hwnd);
            PostMessageW(GetParent(hwnd), VIEW_INPUT, msg as usize, lp);
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_CAPTURECHANGED => {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            PostMessageW(GetParent(hwnd), VIEW_INPUT, msg as usize, lp);
            0
        }
        WM_MOUSEMOVE => {
            if wp & 3 != 0 {
                PostMessageW(GetParent(hwnd), VIEW_INPUT, msg as usize, lp);
            }
            0
        }
        WM_MOUSEWHEEL => {
            PostMessageW(
                GetParent(hwnd),
                VIEW_INPUT,
                msg as usize,
                (wp >> 16) as i16 as isize,
            );
            0
        }
        WM_KEYDOWN => {
            PostMessageW(GetParent(hwnd), WM_KEYDOWN, wp, lp);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe extern "system" fn proc_preview(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        KillTimer(hwnd, 1);
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if !ptr.is_null() {
            let owned = Box::from_raw(ptr);
            if !owned.owner.is_null() {
                PostMessageW(owned.owner, PREVIEW_CLOSED, 0, hwnd as isize);
            }
            drop(owned);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_GETMINMAXINFO {
        let m = &mut *(lp as *mut MINMAXINFO);
        m.ptMinTrackSize.x = 760;
        m.ptMinTrackSize.y = 460;
        return 0;
    }
    let Some(a) = state(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut p: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut p);
            a.paint(dc);
            EndPaint(hwnd, &p);
            0
        }
        WM_SIZE => {
            if wp != SIZE_MINIMIZED as usize {
                a.width = (lp as u16 as i32).max(1);
                a.height = ((lp >> 16) as u16 as i32).max(1);
                let l = geometry(a.width, a.height);
                for (child, b) in [(a.view, l.view), (a.list, l.list), (a.search, l.search)] {
                    MoveWindow(child, b.left, b.top, b.right - b.left, b.bottom - b.top, 0);
                }
                if let Err(e) = a.renderer.resize(
                    (l.view.right - l.view.left) as u32,
                    (l.view.bottom - l.view.top) as u32,
                ) {
                    a.error = Some(e.to_string());
                }
                a.dirty = true;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_DRAWITEM => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            if item.CtlID as usize == CLIPS {
                let b = item.rcItem;
                let selected = item.itemState & ODS_SELECTED != 0;
                fill(item.hDC, b, LIST_BG);
                if selected {
                    rounded(
                        item.hDC,
                        r(
                            b.left + 2,
                            b.top + 1,
                            b.right - b.left - 4,
                            b.bottom - b.top - 2,
                        ),
                        SELECTED,
                        SELECTED,
                        7,
                    );
                    fill(
                        item.hDC,
                        r(b.left + 3, b.top + 3, 2, (b.bottom - b.top - 6).max(1)),
                        ACC,
                    );
                }
                if item.itemID != u32::MAX {
                    if let Some(c) = a
                        .filtered
                        .get(item.itemID as usize)
                        .and_then(|i| a.clips.get(*i))
                    {
                        clipped(
                            item.hDC,
                            a.font,
                            if selected { ACC } else { FG },
                            r(b.left + 9, b.top + 1, b.right - b.left - 14, 18),
                            &c.caption(),
                        );
                        clipped(
                            item.hDC,
                            a.small,
                            if c.is_face() { ACC } else { SOFT },
                            r(b.left + 9, b.top + 19, b.right - b.left - 14, 17),
                            &c.timing(),
                        );
                    } else {
                        let label = if a.clips.is_empty() {
                            "Нет родных QRC-клипов"
                        } else {
                            "Ничего не найдено"
                        };
                        clipped(
                            item.hDC,
                            a.font,
                            SOFT,
                            r(b.left + 9, b.top, b.right - b.left - 14, b.bottom - b.top),
                            label,
                        );
                    }
                }
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wp as HDC;
            SetTextColor(dc, FG);
            SetBkColor(dc, LIST_BG);
            a.brush as isize
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let code = (wp >> 16) & 0xffff;
            if id == FILTER && code == EN_CHANGE as usize {
                a.refresh();
                InvalidateRect(hwnd, null(), 0);
            } else if id == CLIPS && (code == LBN_SELCHANGE as usize || code == LBN_DBLCLK as usize)
            {
                let row = SendMessageW(a.list, LB_GETCURSEL, 0, 0);
                if row >= 0 {
                    if let Some(i) = a.filtered.get(row as usize).copied() {
                        a.select(i, true);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_TIMER => {
            if IsIconic(hwnd) == 0 && IsWindowVisible(hwnd) != 0 {
                let redraw = a.playing || a.dirty;
                a.render();
                if redraw {
                    let l = geometry(a.width, a.height);
                    let b = r(8, l.view.bottom, a.width - 16, a.height - l.view.bottom);
                    InvalidateRect(hwnd, &b, 0);
                }
            } else {
                a.last = Instant::now();
            }
            0
        }
        VIEW_DIRTY => {
            a.dirty = true;
            0
        }
        VIEW_INPUT => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            match wp as u32 {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN => a.mouse = Some((x, y)),
                WM_LBUTTONUP | WM_RBUTTONUP | WM_CAPTURECHANGED => a.mouse = None,
                WM_MOUSEMOVE => {
                    if let Some((px, py)) = a.mouse {
                        a.renderer.camera.orbit((x - px) as f32, (y - py) as f32);
                        a.mouse = Some((x, y));
                        a.dirty = true;
                    }
                }
                WM_MOUSEWHEEL => {
                    a.renderer.camera.zoom(lp as f32);
                    a.dirty = true;
                }
                _ => {}
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let l = geometry(a.width, a.height);
            if let Some(i) = l.groups.iter().position(|g| hit(*g, x, y)) {
                a.face_only = i == 1;
                a.refresh();
            } else if hit(l.scrub, x, y) {
                a.scrubbing = true;
                SetCapture(hwnd);
                let f = (x - l.scrub.left) as f32 / (l.scrub.right - l.scrub.left).max(1) as f32;
                a.seek(f * a.duration());
            } else if let Some(i) = l.buttons.iter().position(|b| hit(*b, x, y)) {
                match i {
                    0 if a.clip().is_some() => {
                        a.playing = !a.playing;
                        a.last = Instant::now();
                        a.dirty = true;
                    }
                    1 | 2 => {
                        if let Some(c) = a.clip() {
                            let step = 1. / c.clip.fps.max(1) as f32;
                            a.seek(a.t + if i == 1 { -step } else { step });
                        }
                    }
                    3 => {
                        a.renderer.camera = a.fit.clone();
                        a.dirty = true;
                    }
                    4 => {
                        if let Some(asset) = a.add {
                            PostMessageW(a.owner, PREVIEW_ACTION, 0, asset as isize);
                        }
                    }
                    5 if a.apply => {
                        if let Some(c) = a.clip() {
                            PostMessageW(a.owner, PREVIEW_ACTION, 1, c.asset as isize);
                        }
                    }
                    _ => {}
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE if a.scrubbing => {
            let x = lp as i16 as i32;
            let b = geometry(a.width, a.height).scrub;
            let f = (x - b.left) as f32 / (b.right - b.left).max(1) as f32;
            a.seek(f * a.duration());
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED if a.scrubbing => {
            a.scrubbing = false;
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            0
        }
        WM_KEYDOWN => {
            if wp == 0x20 && a.clip().is_some() {
                a.playing = !a.playing;
                a.last = Instant::now();
                a.dirty = true;
                InvalidateRect(hwnd, null(), 0);
            } else if wp == 0x1b {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub(super) unsafe fn open(
    owner: HWND,
    name: String,
    model: ActorModel,
    clips: Vec<ClipRow>,
    initial: Option<usize>,
    add: Option<usize>,
    apply: bool,
    show: bool,
) -> Result<HWND, String> {
    let module = GetModuleHandleW(null());
    for (cls, proc) in [
        (
            "VitalAssetPreview",
            proc_preview as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        ),
        (
            "VitalAssetViewport",
            view_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        ),
    ] {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module,
            lpszClassName: w(cls).as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app_icon(32),
            ..zeroed()
        });
    }
    let hwnd = CreateWindowExW(
        0,
        w("VitalAssetPreview").as_ptr(),
        w("Vital Filmmaker | Предпросмотр ресурса").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        1000,
        690,
        owner,
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        return Err("Не удалось открыть окно предпросмотра".into());
    }
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let l = geometry(client.right, client.bottom);
    let child = |class: &str, b: RECT, style: u32, id: usize| {
        CreateWindowExW(
            0,
            w(class).as_ptr(),
            w("").as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            hwnd,
            id as HMENU,
            module,
            null(),
        )
    };
    let view = child("VitalAssetViewport", l.view, WS_CLIPSIBLINGS, 0);
    let list = child(
        "LISTBOX",
        l.list,
        (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32
            | WS_VSCROLL,
        CLIPS,
    );
    let search = child("EDIT", l.search, ES_AUTOHSCROLL as u32 | WS_BORDER, FILTER);
    if view.is_null() || list.is_null() || search.is_null() {
        DestroyWindow(hwnd);
        return Err("Не удалось создать элементы окна".into());
    }
    let dims: [f32; 3] = std::array::from_fn(|i| model.mesh.max[i] - model.mesh.min[i]);
    let extent = dims.iter().copied().fold(0., f32::max).max(0.01);
    let details = format!(
        "ОРИГИНАЛЬНЫЙ RF2  •  {} треуг.  •  {:.2} × {:.2} × {:.2} м  •  {}",
        model.mesh.triangles, dims[0], dims[1], dims[2], model.source.rf2
    );
    let scene = MeshScene {
        name: "Изолированный просмотр".into(),
        batches: vec![],
        lightmaps: vec![],
        masks: vec![],
        min: [-2., 0., -2.],
        max: [2., 3., 2.],
        vertices: 0,
        triangles: 0,
        missing_mat: 0,
        cells: 0,
        entities: vec![],
        grids: vec![],
        detail_grids: vec![],
    };
    let mut renderer = match Renderer::new(
        DxHwnd(view),
        (l.view.right - l.view.left) as u32,
        (l.view.bottom - l.view.top) as u32,
        &scene,
    ) {
        Ok(r) => r,
        Err(e) => {
            DestroyWindow(hwnd);
            return Err(e.to_string());
        }
    };
    renderer.use_game_light = false;
    renderer.background = 0xff405060;
    if let Err(e) = renderer.add_actor(
        0,
        model,
        ActorTransform {
            scale: 3. / extent,
            ..Default::default()
        },
        0.,
        3600.,
        None,
    ) {
        drop(renderer);
        DestroyWindow(hwnd);
        return Err(e.to_string());
    }
    renderer.focus_actor(0);
    renderer.selected = None;
    renderer.camera.hfov = 55.;
    renderer.camera.pitch = 0.15;
    renderer.camera.yaw = 0.1;
    renderer.camera.distance =
        (renderer.width as f32 / renderer.height.max(1) as f32).max(1.) * 4.5;
    let fit = renderer.camera.clone();
    let mut a = Box::new(Preview {
        owner,
        view,
        list,
        search,
        font: font(14, 400),
        bold: font(18, 600),
        small: font(12, 400),
        brush: CreateSolidBrush(LIST_BG),
        renderer,
        name,
        details,
        clips,
        filtered: vec![],
        face_only: false,
        selected: None,
        add,
        apply,
        playing: false,
        t: 0.,
        last: Instant::now(),
        mouse: None,
        scrubbing: false,
        dirty: true,
        fit,
        width: client.right,
        height: client.bottom,
        error: None,
    });
    for c in [list, search] {
        SendMessageW(c, WM_SETFONT, a.font as usize, 1);
        SetWindowTheme(c, w("DarkMode_Explorer").as_ptr(), null());
    }
    SendMessageW(list, LB_SETITEMHEIGHT, 0, 38);
    SendMessageW(
        search,
        EM_SETCUEBANNER,
        1,
        w("Имя, номер или лицо…").as_ptr() as isize,
    );
    if let Some(i) = initial.and_then(|id| a.clips.iter().position(|c| c.asset == id)) {
        a.select(i, true);
    }
    a.refresh();
    a.render();
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(a) as isize);
    let dark = 1i32;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetTimer(hwnd, 1, 33, None);
        UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_semantic_label_and_face_search() {
        let native = ClipRow {
            asset: 9,
            clip: ClipInfo {
                model_id: 124,
                clip_id: 195,
                first: 12,
                last: 38,
                fps: 25,
                class: 2,
                parts: 0,
                sound: 0,
            },
            semantic: Some("FACE_MOUSETALK".into()),
        };
        assert_eq!(native.caption(), "#195  FACE_MOUSETALK");
        assert!(native.is_face());
        assert!(native.matches_query("лицо рот"));
        assert!(native.matches_query("#195 mouth"));
        assert!(native.matches_query("face_mousetalk 25 fps"));
        assert!(!native.matches_query("глаза"));
        assert!(!native.matches_query("ходьба"));
        let idle = ClipRow {
            semantic: Some("AB_STAYA".into()),
            ..native.clone()
        };
        assert!(!idle.is_face());
    }
    #[test]
    fn preview_layout_leaves_room_for_model_and_controls() {
        for (w, h) in [(740, 420), (980, 650), (1600, 900)] {
            let g = geometry(w, h);
            assert!(g.view.right < g.side.left);
            assert!(g.view.bottom + 25 < g.scrub.top);
            assert!(g.search.bottom < g.groups[0].top);
            assert!(g.groups[0].right < g.groups[1].left);
            assert!(g.groups[1].bottom < g.list.top);
            assert!(g.list.bottom < g.side.bottom);
            assert!(g.scrub.bottom < g.buttons[0].top);
            assert!(g.buttons.last().unwrap().right <= w - 12);
            for p in g.buttons.windows(2) {
                assert!(p[0].right < p[1].left);
            }
        }
    }
    #[test]
    #[ignore = "installed game and D3D9 GPU required; hidden preview window"]
    fn native_model_preview_draws_original_animation_and_prop() {
        unsafe {
            let game = GameRoot::detect().unwrap();
            let cat = Catalog::load(&game).unwrap();
            let actor = cat
                .assets
                .iter()
                .find(|a| a.kind == Kind::Sid && a.key == "sid:1578")
                .unwrap();
            let m = ActorModel::load(&game, model::source(actor).unwrap()).unwrap();
            let frames = m.tape.as_ref().unwrap().frames();
            let clips = model_clips(&cat, &m.source.rf2, Some(124), frames);
            assert!(clips.len() > 50);
            println!("Original actor clips: {}", clips.len());
            let i = clips
                .iter()
                .position(|c| c.clip.clip_id == 18)
                .unwrap_or_else(|| {
                    clips
                        .iter()
                        .position(|c| c.clip.first.abs_diff(c.clip.last) > 10)
                        .unwrap()
                });
            let initial = clips[i].asset;
            let hwnd = open(
                null_mut(),
                actor.name.clone(),
                m,
                clips,
                Some(initial),
                None,
                true,
                false,
            )
            .unwrap();
            {
                let list = state(hwnd).unwrap().list;
                SendMessageW(list, LB_SETCURSEL, i, 0);
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    CLIPS | ((LBN_SELCHANGE as usize) << 16),
                    list as isize,
                );
                let p = state(hwnd).unwrap();
                assert!(p.error.is_none(), "{:?}", p.error);
                assert!(p.selected.is_some());
                let d = p.duration();
                p.seek(0.);
                p.render();
                p.renderer
                    .capture_bmp(std::path::Path::new("qa/preview-073-actor-start.bmp"))
                    .unwrap();
                p.seek(d * 0.68);
                p.render();
                p.renderer
                    .capture_bmp(std::path::Path::new("qa/preview-073-actor-motion.bmp"))
                    .unwrap();
                assert_ne!(
                    std::fs::read("qa/preview-073-actor-start.bmp").unwrap(),
                    std::fs::read("qa/preview-073-actor-motion.bmp").unwrap()
                );
                assert!(p.error.is_none(), "{:?}", p.error);
                let before = p.renderer.camera.yaw;
                p.renderer.camera.orbit(75., 0.);
                p.dirty = true;
                p.render();
                assert_ne!(before, p.renderer.camera.yaw);
                p.renderer
                    .capture_bmp(std::path::Path::new("qa/preview-073-actor-orbit.bmp"))
                    .unwrap();
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = 40;
                info.bmiHeader.biWidth = p.width;
                info.bmiHeader.biHeight = -p.height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                let dc = CreateCompatibleDC(null_mut());
                let mut data = null_mut();
                let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
                let old = SelectObject(dc, bmp as HGDIOBJ);
                p.paint(dc);
                let g = geometry(p.width, p.height);
                let screen = std::fs::read("qa/preview-073-actor-orbit.bmp").unwrap();
                StretchDIBits(
                    dc,
                    g.view.left,
                    g.view.top,
                    g.view.right - g.view.left,
                    g.view.bottom - g.view.top,
                    0,
                    0,
                    p.renderer.width as i32,
                    p.renderer.height as i32,
                    screen.as_ptr().add(54).cast(),
                    screen.as_ptr().add(14).cast(),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                for (child, b) in [(p.list, g.list), (p.search, g.search)] {
                    let saved = SaveDC(dc);
                    SetViewportOrgEx(dc, b.left, b.top, null_mut());
                    SendMessageW(
                        child,
                        WM_PRINTCLIENT,
                        dc as usize,
                        (PRF_CLIENT | PRF_ERASEBKGND) as isize,
                    );
                    RestoreDC(dc, saved);
                }
                GdiFlush();
                let n = (p.width * p.height * 4) as usize;
                let mut out = Vec::with_capacity(n + 54);
                out.extend(b"BM");
                out.extend((n as u32 + 54).to_le_bytes());
                out.extend([0; 4]);
                out.extend(54u32.to_le_bytes());
                out.extend(40u32.to_le_bytes());
                out.extend(p.width.to_le_bytes());
                out.extend((-p.height).to_le_bytes());
                out.extend(1u16.to_le_bytes());
                out.extend(32u16.to_le_bytes());
                out.extend([0; 24]);
                out.extend(std::slice::from_raw_parts(data as *const u8, n));
                std::fs::write("qa/preview-073-ui.bmp", out).unwrap();
                SelectObject(dc, old);
                DeleteObject(bmp as HGDIOBJ);
                DeleteDC(dc);
            }
            DestroyWindow(hwnd);
            let prop = cat
                .assets
                .iter()
                .find(|a| {
                    a.kind == Kind::Model
                        && a.relative
                            .as_deref()
                            .is_some_and(|p| p.eq_ignore_ascii_case("rf2/doors/bur_doorMain.rf2"))
                })
                .unwrap();
            let m = ActorModel::load(&game, model::source(prop).unwrap()).unwrap();
            let clips = model_clips(
                &cat,
                &m.source.rf2,
                None,
                m.tape.as_ref().map(|t| t.frames()).unwrap_or(0),
            );
            let hwnd = open(
                null_mut(),
                prop.name.clone(),
                m,
                clips,
                None,
                None,
                false,
                false,
            )
            .unwrap();
            {
                let p = state(hwnd).unwrap();
                assert!(p.error.is_none());
                p.renderer
                    .capture_bmp(std::path::Path::new("qa/preview-073-prop.bmp"))
                    .unwrap();
            }
            DestroyWindow(hwnd);
        }
    }
}
