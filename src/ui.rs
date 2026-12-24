//! Standalone scene workspace. Never invokes or controls Xenus.exe.
use std::{
    mem::zeroed,
    path::PathBuf,
    ptr::{null, null_mut},
    time::Instant,
};
use vital_filmmaker::{
    asset::{Asset, Catalog, GameRoot, Kind},
    browser::{Category as BrowserCategory, Index as BrowserIndex},
    model::{self, ActorModel},
    project::{ActorTransform, CameraInterpolation, Project},
    renderer::{GizmoHandle, Renderer},
    rig::{bone_group, friendly_bone, humanoid_skeleton, BoneFilter},
    timeline::{
        self, Drag as TLDrag, Mode as TLMode, Selection as TLSelection, Snapshot as TLSnapshot,
        View as TimelineView,
    },
    world,
};
use windows::Win32::Foundation::HWND as DxHwnd;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE},
        Gdi::*,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{Dialogs::*, SetWindowTheme, DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_SELECTED},
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_SPACE},
        WindowsAndMessaging::*,
    },
};
#[path = "audio_fades_dialog.rs"]
mod audio_fades_dialog;
#[path = "duration_dialog.rs"]
mod duration_dialog;
#[path = "environment_dialog.rs"]
mod environment_dialog;
#[path = "preview.rs"]
mod preview;
use vital_filmmaker::movie;

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
const BG: u32 = rgb(15, 21, 30);
const PANEL: u32 = rgb(25, 35, 48);
const CARD: u32 = rgb(35, 48, 64);
const LINE: u32 = rgb(48, 65, 84);
const FG: u32 = rgb(235, 242, 250);
const SOFT: u32 = rgb(164, 184, 204);
const ACC: u32 = rgb(117, 231, 209);
const GOLD: u32 = rgb(243, 192, 109);
const INK: u32 = rgb(13, 36, 39);
const HEADER: u32 = rgb(20, 29, 41);
const HOVER: u32 = rgb(49, 70, 89);
const SELECTED: u32 = rgb(39, 77, 83);
const LIST_BG: u32 = rgb(20, 30, 42);
const REDRAW: u32 = WM_APP + 1;
const INPUT: u32 = WM_APP + 2;
const CAT: usize = 101;
const SEARCH: usize = 102;
const LIST: usize = 103;
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn r(x: i32, y: i32, width: i32, height: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}
fn hit(a: RECT, x: i32, y: i32) -> bool {
    x >= a.left && x < a.right && y >= a.top && y < a.bottom
}
fn size(a: RECT) -> (i32, i32) {
    (a.right - a.left, a.bottom - a.top)
}
unsafe fn font(n: i32, weight: i32) -> HFONT {
    CreateFontW(
        -n,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w("Segoe UI").as_ptr(),
    )
}
unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    let b = CreateSolidBrush(c);
    FillRect(dc, &r, b);
    DeleteObject(b as HGDIOBJ);
}
unsafe fn rounded(dc: HDC, a: RECT, c: u32, stroke: u32, radius: i32) {
    let brush = CreateSolidBrush(c);
    let pen = CreatePen(PS_SOLID, 1, stroke);
    let b = SelectObject(dc, brush as HGDIOBJ);
    let p = SelectObject(dc, pen as HGDIOBJ);
    RoundRect(dc, a.left, a.top, a.right, a.bottom, radius, radius);
    SelectObject(dc, b);
    SelectObject(dc, p);
    DeleteObject(brush as HGDIOBJ);
    DeleteObject(pen as HGDIOBJ);
}
unsafe fn centered(dc: HDC, f: HFONT, c: u32, mut a: RECT, t: &str) {
    SelectObject(dc, f as HGDIOBJ);
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT as i32);
    a.left += 3;
    a.right -= 3;
    let s = w(t);
    DrawTextW(
        dc,
        s.as_ptr(),
        -1,
        &mut a,
        DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS,
    );
}
unsafe fn app_icon(size: i32) -> HICON {
    LoadImageW(
        GetModuleHandleW(null()),
        101usize as *const u16,
        IMAGE_ICON,
        size,
        size,
        LR_SHARED,
    ) as HICON
}
unsafe fn txt(dc: HDC, f: HFONT, c: u32, x: i32, y: i32, t: &str) {
    SelectObject(dc, f as HGDIOBJ);
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT as i32);
    let s = w(t);
    TextOutW(dc, x, y, s.as_ptr(), s.len() as i32 - 1);
}
unsafe fn clipped(dc: HDC, f: HFONT, c: u32, mut a: RECT, t: &str) {
    SelectObject(dc, f as HGDIOBJ);
    SetTextColor(dc, c);
    SetBkMode(dc, TRANSPARENT as i32);
    let s = w(t);
    DrawTextW(
        dc,
        s.as_ptr(),
        -1,
        &mut a,
        DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER,
    );
}
#[derive(Copy, Clone)]
enum Action {
    Load,
    GameFolder,
    ImportAudio,
    TimelineExpand,
    AudioGain(f32),
    AudioMute,
    AudioFades,
    Save,
    Open,
    Key,
    Play,
    Reset,
    DeleteKey,
    Add,
    New,
    Move(usize, f32),
    Rotate(f32),
    TransformMode(bool),
    BonePanel,
    BoneDelta(bool, usize, f32),
    BoneKey,
    BoneReset,
    BoneRest,
    BindObject,
    AttachToHand,
    RestoreAttached,
    DetachObject,
    Scale(f32),
    FocusActor,
    DeleteActor,
    KeyActor,
    BrowseClips,
    ApplyClip,
    PreviewClip,
    LightingToggle,
    SplitTimeline,
    DeleteTimeline,
    UndoTimeline,
    DurationSettings,
    EnvironmentSettings,
    ProjectMenu,
    AnimationMenu,
    MediaMenu,
    ViewMenu,
    TransformDetails,
    ExportMovie,
    ProjectTree,
    ResourceBrowser,
    CameraTransition(CameraInterpolation),
    TimelineZoom(f32),
    TimelineJump(bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneNode {
    Group(usize),
    Camera,
    Track(usize),
}
fn scene_tree_rows(p: &Project, query: &str, open: [bool; 4]) -> Vec<(SceneNode, String)> {
    let q = query.trim().to_lowercase();
    let mut result = vec![];
    let names = ["Камеры", "Мир", "Объекты сцены", "Прочие дорожки"];
    for (group, title) in names.into_iter().enumerate() {
        let mut children = vec![];
        if group == 0 && (q.is_empty() || "камера рабочая camera".contains(&q)) {
            children.push((
                SceneNode::Camera,
                format!("    Камера  ·  {} ключей", p.camera.len()),
            ));
        }
        for (i, t) in p.tracks.iter().enumerate() {
            let g = if matches!(t.kind, Kind::Cell | Kind::Level) {
                1
            } else if t.actor.is_some() {
                2
            } else {
                3
            };
            if g != group {
                continue;
            }
            if q.is_empty()
                || t.name.to_lowercase().contains(&q)
                || t.key.to_lowercase().contains(&q)
                || format!("#{}", i + 1).contains(&q)
            {
                children.push((SceneNode::Track(i), format!("    #{}  {}", i + 1, t.name)));
            }
        }
        if !q.is_empty() && children.is_empty() {
            continue;
        }
        let expanded = open[group] || !q.is_empty();
        result.push((
            SceneNode::Group(group),
            format!(
                "{} {} ({})",
                if expanded { "▾" } else { "▸" },
                title,
                children.len()
            ),
        ));
        if expanded {
            result.extend(children);
        }
    }
    result
}
struct Layout {
    left: RECT,
    view: RECT,
    right: RECT,
    preview: RECT,
    timeline: RECT,
    buttons: Vec<(RECT, Action, &'static str)>,
    inspector_start: usize,
}
fn layout(w: i32, h: i32, large: bool) -> Layout {
    let left = (w / 5).clamp(210, 280);
    let right = (w / 5).clamp(205, 272);
    let bottom = if large {
        (h / 2).clamp(210, (h - 300).max(210))
    } else {
        (h / 3).clamp(210, 285)
    };
    let mid = (w - left - right - 24).max(100);
    let bh = (h - bottom - 131).max(100);
    let l = r(8, 96, left, bh);
    let v = r(l.right + 6, 96, mid, bh);
    let p = r(v.left + 2, v.top + 38, mid - 4, bh - 62);
    let ri = r(v.right + 6, 96, right, bh);
    let tl = r(8, h - bottom - 24, w - 16, bottom);
    let mut buttons = vec![];
    let main = [
        (Action::Load, "Открыть карту", 124),
        (Action::ProjectMenu, "Проект ▾", 100),
        (Action::Save, "Сохранить", 100),
        (Action::MediaMenu, "Медиа ▾", 100),
        (Action::AnimationMenu, "Анимация ▾", 125),
        (Action::ViewMenu, "Вид ▾", 80),
        (Action::EnvironmentSettings, "Окружение", 122),
        (Action::ExportMovie, "Экспорт MP4", 130),
    ];
    let total: i32 = main.iter().map(|(_, _, n)| *n + 6).sum();
    let ratio = ((w - 18) as f32 / total as f32).min(1.);
    let mut x = 9;
    for (action, label, n) in main {
        let width = ((n + 6) as f32 * ratio).floor() as i32;
        buttons.push((r(x, 52, width - 5, 32), action, label));
        x += width;
    }
    let tabw = (left - 28) / 3;
    for (i, (act, label)) in [
        (Action::ResourceBrowser, "Ресурсы"),
        (Action::ProjectTree, "Проект"),
        (Action::BonePanel, "Кости"),
    ]
    .into_iter()
    .enumerate()
    {
        buttons.push((
            r(l.left + 8 + i as i32 * (tabw + 5), l.top + 5, tabw, 25),
            act,
            label,
        ));
    }
    buttons.push((
        r(tl.right - 403, tl.top + 4, 120, 24),
        Action::DurationSettings,
        "Длительность…",
    ));
    buttons.push((
        r(tl.right - 275, tl.top + 4, 110, 24),
        Action::TimelineExpand,
        if large {
            "Монтаж ↓"
        } else {
            "Монтаж ↑"
        },
    ));
    let y = tl.top + 37;
    for (i, (a, s)) in [
        (Action::Play, "▶ / Пауза"),
        (Action::Key, "+ Ключ камеры"),
        (Action::DeleteKey, "− Ключ"),
        (Action::Add, "+ Ресурс"),
        (Action::SplitTimeline, "Разрезать"),
        (Action::DeleteTimeline, "Удалить"),
        (Action::UndoTimeline, "Отменить"),
    ]
    .iter()
    .enumerate()
    {
        let bw = ((tl.right - tl.left - 18) / 7).clamp(88, 132);
        buttons.push((r(tl.left + 8 + i as i32 * bw, y, bw - 5, 26), *a, *s));
    }
    for (i, (act, label)) in [
        (Action::TimelineJump(false), "◀"),
        (Action::TimelineJump(true), "▶"),
        (Action::TimelineZoom(0.8), "−"),
        (Action::TimelineZoom(1.25), "+"),
    ]
    .into_iter()
    .enumerate()
    {
        buttons.push((
            r(tl.left + 5 + i as i32 * 36, tl.bottom - 24, 32, 20),
            act,
            label,
        ));
    }
    let inspector_start = buttons.len();
    let width = (right - 32) / 2;
    for (i, mode) in [
        CameraInterpolation::Smooth,
        CameraInterpolation::Ease,
        CameraInterpolation::Linear,
        CameraInterpolation::Cut,
    ]
    .into_iter()
    .enumerate()
    {
        buttons.push((
            r(ri.left + 8, ri.top + 100 + i as i32 * 29, right - 24, 26),
            Action::CameraTransition(mode),
            mode.label(),
        ));
    }
    buttons.push((
        r(ri.left + 8, ri.top + 126, width, 26),
        Action::TransformMode(false),
        "Перенос",
    ));
    buttons.push((
        r(ri.left + 16 + width, ri.top + 126, width, 26),
        Action::TransformMode(true),
        "Поворот",
    ));
    buttons.push((
        r(ri.left + 8, ri.top + 158, right - 24, 26),
        Action::TransformDetails,
        "Точные настройки ▾",
    ));
    let yy = ri.top + 190;
    for (i, (a, label)) in [
        (Action::Move(0, -0.5), "X − 0.5"),
        (Action::Move(0, 0.5), "X + 0.5"),
        (Action::Move(1, -0.5), "Y − 0.5"),
        (Action::Move(1, 0.5), "Y + 0.5"),
        (Action::Move(2, -0.5), "Z − 0.5"),
        (Action::Move(2, 0.5), "Z + 0.5"),
        (Action::Rotate(-15.), "RY −15°"),
        (Action::Rotate(15.), "RY +15°"),
        (Action::Scale(0.9), "Масштаб −"),
        (Action::Scale(1.1), "Масштаб +"),
        (Action::FocusActor, "К объекту"),
        (Action::DeleteActor, "Удалить"),
        (Action::KeyActor, "+ Ключ объекта"),
        (Action::BrowseClips, "Клипы →"),
    ]
    .into_iter()
    .enumerate()
    {
        buttons.push((
            r(
                ri.left + 8 + (i % 2) as i32 * (width + 8),
                yy + (i / 2) as i32 * 25,
                width,
                23,
            ),
            a,
            label,
        ));
    }
    let bone_ops = [
        (Action::BoneDelta(true, 0, -10.), "RX −10°"),
        (Action::BoneDelta(true, 0, 10.), "RX +10°"),
        (Action::BoneDelta(true, 1, -10.), "RY −10°"),
        (Action::BoneDelta(true, 1, 10.), "RY +10°"),
        (Action::BoneDelta(true, 2, -10.), "RZ −10°"),
        (Action::BoneDelta(true, 2, 10.), "RZ +10°"),
        (Action::BoneDelta(false, 0, -0.05), "X −5 см"),
        (Action::BoneDelta(false, 0, 0.05), "X +5 см"),
        (Action::BoneDelta(false, 1, -0.05), "Y −5 см"),
        (Action::BoneDelta(false, 1, 0.05), "Y +5 см"),
        (Action::BoneDelta(false, 2, -0.05), "Z −5 см"),
        (Action::BoneDelta(false, 2, 0.05), "Z +5 см"),
        (Action::BoneKey, "+ Ключ кости"),
        (Action::BoneReset, "Сброс кости"),
        (Action::BoneRest, "База позы"),
        (Action::BindObject, "Привязать"),
    ];
    for (i, (act, label)) in bone_ops.into_iter().enumerate() {
        buttons.push((
            r(
                ri.left + 8 + (i % 2) as i32 * (width + 8),
                ri.top + 132 + (i / 2) as i32 * 26,
                width,
                24,
            ),
            act,
            label,
        ));
    }
    buttons.push((
        r(ri.left + 8, ri.top + 436, right - 24, 26),
        Action::DetachObject,
        "Отвязать от кости",
    ));
    buttons.push((
        r(ri.left + 8, ri.top + 436, right - 24, 26),
        Action::AttachToHand,
        "К руке актёра  ·  H",
    ));
    buttons.push((
        r(ri.left + 8, ri.top + 466, right - 24, 26),
        Action::RestoreAttached,
        "Вернуть до привязки",
    ));

    buttons.push((
        r(ri.left + 8, ri.top + 115, width, 24),
        Action::AudioGain(-0.15),
        "Громкость −",
    ));
    buttons.push((
        r(ri.left + 16 + width, ri.top + 115, width, 24),
        Action::AudioGain(0.15),
        "Громкость +",
    ));
    buttons.push((
        r(ri.left + 8, ri.top + 145, right - 24, 24),
        Action::AudioMute,
        "Выключить / включить",
    ));
    buttons.push((
        r(ri.left + 8, ri.top + 229, right - 24, 28),
        Action::AudioFades,
        "Вступление / затухание…",
    ));
    Layout {
        left: l,
        view: v,
        right: ri,
        preview: p,
        timeline: tl,
        buttons,
        inspector_start,
    }
}
#[derive(Clone, Debug)]
enum BrowserRow {
    Group(String),
    Asset(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimelineRow {
    Group(usize),
    Track(usize),
    Bone(usize, usize),
}
const TRACK_GROUPS: [&str; 6] = [
    "Мир",
    "Актёры",
    "Реквизит",
    "Эффекты",
    "Голоса",
    "Звуки / аудио",
];
struct ExportState {
    target: vital_filmmaker::renderer::FrameTarget,
    worker: movie::Worker,
    preset: movie::Preset,
    total: u32,
    sent: u32,
    pending: Option<Vec<u8>>,
    ready: bool,
    camera: vital_filmmaker::renderer::Camera,
    cancelling: bool,
    failure: Option<String>,
    close_after: bool,
}
struct App {
    game: Option<GameRoot>,
    catalog: Catalog,
    project: Project,
    file: Option<PathBuf>,
    category: BrowserCategory,
    browser_index: BrowserIndex,
    browser_rows: Vec<BrowserRow>,
    browser_group_overrides: std::collections::HashMap<(BrowserCategory, String), bool>,
    filtered: Vec<usize>,
    sel: Option<usize>,
    search: HWND,
    combo: HWND,
    list: HWND,
    viewport: HWND,
    preview_hwnd: HWND,
    export: Option<ExportState>,
    renderer: Option<Renderer>,
    width: i32,
    height: i32,
    regular: HFONT,
    small: HFONT,
    bold: HFONT,
    brand: HFONT,
    brush: HBRUSH,
    icon: HICON,
    hovered: Option<usize>,
    status: String,
    t: f32,
    playing: bool,
    last: Instant,
    drag: bool,
    pan: bool,
    mouse: (i32, i32),
    scrub: bool,
    world_asset: Option<Asset>,
    actor: Option<usize>,
    drag_axis: Option<GizmoHandle>,
    rotate_gizmo: bool,
    tl_view: TimelineView,
    timeline_open: [bool; 6],
    timeline_large: bool,
    tl_sel: Option<TLSelection>,
    tl_drag: Option<TLDrag>,
    timeline_pan: Option<(i32, f32, bool)>,
    seek_dirty: bool,
    tl_history: Vec<TLSnapshot>,
    keys: u8,
    last_move: Instant,
    look: bool,
    camera_speed: f32,
    look_anchor: Option<POINT>,
    look_return: Option<POINT>,
    viewport_dirty: bool,
    inspector_dirty: bool,
    inspector_scroll: i32,
    inspector_details: bool,
    preview_end: Option<f32>,
    project_panel: bool,
    bone_panel: bool,
    bone_filter: BoneFilter,
    bone_selected: Option<usize>,
    bone_rows: Vec<usize>,
    pose_dirty: bool,
    audio: vital_filmmaker::audio::AudioEngine,
    tree_open: [bool; 4],
    tree_rows: Vec<(SceneNode, String)>,
}
impl App {
    unsafe fn new(game: std::io::Result<GameRoot>) -> Self {
        let (g, cat, status) = match game {
            Ok(g) => match Catalog::load(&g) {
                Ok(c) => (
                    Some(g),
                    c,
                    "Готово. Выберите клетку или уровень LV2.".into(),
                ),
                Err(e) => (Some(g), Catalog::default(), e.to_string()),
            },
            Err(e) => (None, Catalog::default(), e.to_string()),
        };
        let browser_index = BrowserIndex::build(&cat);
        Self {
            game: g,
            catalog: cat,
            project: Project::default(),
            file: None,
            category: BrowserCategory::Locations,
            browser_index,
            browser_rows: vec![],
            browser_group_overrides: Default::default(),
            filtered: vec![],
            sel: None,
            search: null_mut(),
            combo: null_mut(),
            list: null_mut(),
            viewport: null_mut(),
            preview_hwnd: null_mut(),
            export: None,
            renderer: None,
            width: 1280,
            height: 800,
            regular: font(14, 400),
            small: font(12, 400),
            bold: font(16, 600),
            brand: font(23, 700),
            brush: CreateSolidBrush(LIST_BG),
            icon: app_icon(48),
            hovered: None,
            status,
            t: 0.,
            playing: false,
            last: Instant::now(),
            drag: false,
            pan: false,
            mouse: (0, 0),
            scrub: false,
            world_asset: None,
            actor: None,
            drag_axis: None,
            rotate_gizmo: false,
            tl_view: TimelineView::default(),
            timeline_open: [false, true, true, true, true, true],
            timeline_large: false,
            tl_sel: None,
            tl_drag: None,
            timeline_pan: None,
            seek_dirty: false,
            tl_history: vec![],
            keys: 0,
            last_move: Instant::now(),
            look: false,
            camera_speed: 12.,
            look_anchor: None,
            look_return: None,
            viewport_dirty: false,
            inspector_scroll: 0,
            inspector_details: false,
            inspector_dirty: false,
            preview_end: None,
            project_panel: false,
            bone_panel: false,
            bone_filter: BoneFilter::Body,
            bone_selected: None,
            bone_rows: vec![],
            pose_dirty: false,
            audio: vital_filmmaker::audio::AudioEngine::new(),
            tree_open: [true; 4],
            tree_rows: vec![],
        }
    }
    unsafe fn widgets(&mut self, hwnd: HWND) {
        let h = GetModuleHandleW(null());
        let child = |class: &str, style: u32, id: usize| {
            CreateWindowExW(
                0,
                w(class).as_ptr(),
                w("").as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                10,
                10,
                hwnd,
                id as HMENU,
                h,
                null(),
            )
        };
        self.combo = child(
            "COMBOBOX",
            (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32 | WS_VSCROLL,
            CAT,
        );
        self.search = child("EDIT", ES_AUTOHSCROLL as u32 | WS_BORDER, SEARCH);
        self.list = child(
            "LISTBOX",
            (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32
                | WS_VSCROLL,
            LIST,
        );
        self.viewport = child("VitalViewport", WS_CLIPSIBLINGS, 0);
        for c in [self.combo, self.search, self.list] {
            SendMessageW(c, WM_SETFONT, self.regular as usize, 1);
            let theme = w("DarkMode_Explorer");
            SetWindowTheme(c, theme.as_ptr(), null());
        }
        SendMessageW(self.list, LB_SETITEMHEIGHT, 0, 23);
        SendMessageW(self.combo, CB_SETITEMHEIGHT, usize::MAX, 25);
        SendMessageW(self.combo, CB_SETITEMHEIGHT, 0, 24);
        let cue = w("Поиск по ресурсам...");
        SendMessageW(self.search, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
        self.populate_sidebar_combo();
        self.refresh();
        self.resize(hwnd);
    }
    unsafe fn populate_sidebar_combo(&mut self) {
        SendMessageW(self.combo, CB_RESETCONTENT, 0, 0);
        if self.bone_panel {
            for k in BoneFilter::ALL {
                let s = w(k.label());
                SendMessageW(self.combo, CB_ADDSTRING, 0, s.as_ptr() as isize);
            }
            let i = BoneFilter::ALL
                .iter()
                .position(|v| *v == self.bone_filter)
                .unwrap_or(0);
            SendMessageW(self.combo, CB_SETCURSEL, i, 0);
        } else {
            for k in BrowserCategory::ALL {
                let s = w(k.label());
                SendMessageW(self.combo, CB_ADDSTRING, 0, s.as_ptr() as isize);
            }
            let i = BrowserCategory::ALL
                .iter()
                .position(|v| *v == self.category)
                .unwrap_or(0);
            SendMessageW(self.combo, CB_SETCURSEL, i, 0);
        }
    }
    fn compatible(&self, a: &Asset) -> bool {
        let Some(id) = self.actor else { return true };
        let Some(r) = self.renderer.as_ref() else {
            return false;
        };
        let Some(src) = r.actor_source(id) else {
            return false;
        };
        let Some(frames) = r.actor_frames(id) else {
            return false;
        };
        let Some(c) = a.clip.as_ref() else {
            return false;
        };
        if !a
            .relative
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(src))
            || c.first >= frames
            || c.last >= frames
        {
            return false;
        }
        let mid = self
            .project
            .tracks
            .get(id)
            .and_then(|t| {
                self.catalog
                    .assets
                    .iter()
                    .find(|a| a.kind == t.kind && a.key == t.key)
            })
            .and_then(|a| {
                a.details.iter().find_map(|s| {
                    s.strip_prefix("Model ID: ")
                        .and_then(|s| s.split_whitespace().next())
                        .and_then(|s| s.parse::<u32>().ok())
                })
            })
            .filter(|m| *m != 0);
        if let Some(mid) = mid {
            if self.catalog.assets.iter().any(|a| {
                a.kind == Kind::Animation
                    && a.clip.as_ref().is_some_and(|c| c.model_id == mid)
                    && a.relative
                        .as_deref()
                        .is_some_and(|p| p.eq_ignore_ascii_case(src))
            }) {
                return c.model_id == mid;
            }
        }
        true
    }
    unsafe fn browse_clips(&mut self) {
        if self.actor.is_none() {
            self.status = "Сначала выберите актёра в сцене или на дорожке.".into();
            return;
        }
        self.set_project_panel(false);
        self.category = BrowserCategory::Animation;
        SendMessageW(
            self.combo,
            CB_SETCURSEL,
            BrowserCategory::ALL
                .iter()
                .position(|k| *k == BrowserCategory::Animation)
                .unwrap(),
            0,
        );
        SetWindowTextW(self.search, w("").as_ptr());
        self.refresh();
        self.status = format!(
            "{} родных клипов выбранного актёра. Двойной щелчок — предпросмотр.",
            self.filtered.len()
        );
    }
    /// All resources use a separate render device; preview never edits timeline or camera.
    unsafe fn open_resource_preview(
        &mut self,
        hwnd: HWND,
        asset_idx: Option<usize>,
        track_idx: Option<usize>,
    ) -> bool {
        let requested = asset_idx.and_then(|i| self.catalog.assets.get(i)).cloned();
        if requested
            .as_ref()
            .is_some_and(|a| !matches!(a.kind, Kind::Sid | Kind::Model | Kind::Animation))
        {
            return false;
        }
        let requested_clip = requested
            .as_ref()
            .filter(|a| a.kind == Kind::Animation)
            .and(asset_idx);
        let scene_id = track_idx.or_else(|| {
            requested_clip.and_then(|_| {
                self.actor
                    .filter(|_| requested.as_ref().is_some_and(|a| self.compatible(a)))
            })
        });
        let track = scene_id.and_then(|i| self.project.tracks.get(i)).cloned();
        let base = if let Some(t) = &track {
            if !matches!(t.kind, Kind::Sid | Kind::Model) {
                return false;
            }
            self.catalog
                .assets
                .iter()
                .find(|a| a.kind == t.kind && a.key == t.key)
                .cloned()
        } else {
            requested.clone()
        };
        let Some(base) = base else {
            return false;
        };
        let source = if base.kind == Kind::Animation {
            base.relative.as_ref().map(|p| model::ModelRef {
                rf2: p.clone(),
                skin: None,
                model_id: base.clip.as_ref().map(|c| c.model_id),
            })
        } else {
            model::source(&base)
        };
        let Some(mut source) = source else {
            self.status = "У ресурса нет доступной RF2-модели.".into();
            return true;
        };
        let Some(game) = self.game.as_ref() else {
            return false;
        };
        if let Some(skin) = track.as_ref().and_then(|t| t.rig.skin_override.clone()) {
            source.skin = Some(skin);
        }
        let loaded = ActorModel::load(game, source).and_then(|mut m| {
            if let Some(t) = &track {
                m.apply_rig_materials(game, &t.rig)?;
            }
            Ok(m)
        });
        let model = match loaded {
            Ok(m) => m,
            Err(e) => {
                self.status = format!("Предпросмотр RF2: {e}");
                return true;
            }
        };
        let model_id = base
            .clip
            .as_ref()
            .map(|c| c.model_id)
            .or_else(|| {
                base.details.iter().find_map(|s| {
                    s.strip_prefix("Model ID: ")
                        .and_then(|s| s.split_whitespace().next())
                        .and_then(|s| s.parse::<u32>().ok())
                })
            })
            .filter(|m| *m != 0);
        let frames = model.tape.as_ref().map(|t| t.frames()).unwrap_or(0);
        let clips = preview::model_clips(&self.catalog, &model.source.rf2, model_id, frames);
        let initial = requested_clip
            .and_then(|id| {
                let c = self.catalog.assets.get(id)?.clip.as_ref()?;
                clips
                    .iter()
                    .find(|r| {
                        r.asset == id
                            || (r.clip.clip_id == c.clip_id
                                && r.clip.first == c.first
                                && r.clip.last == c.last
                                && r.clip.fps == c.fps)
                    })
                    .map(|r| r.asset)
            })
            .or_else(|| {
                let t = track.as_ref()?;
                let c = t
                    .segments
                    .iter()
                    .rev()
                    .find(|s| s.start <= self.t)
                    .map(|s| &s.clip)
                    .or(t.animation.as_ref())?;
                clips
                    .iter()
                    .find(|r| r.clip.model_id == c.model_id && r.clip.clip_id == c.clip_id)
                    .map(|r| r.asset)
            });
        // Original game actor standing clip is preferable to the unposed RF2 bind
        // frame (which can display an otherwise correctly masked prop out of hand).
        let initial = initial.or_else(|| {
            if base.kind == Kind::Sid
                && model
                    .source
                    .rf2
                    .to_ascii_lowercase()
                    .starts_with("rf2/actors/")
            {
                clips.iter().find(|r| r.clip.clip_id == 1).map(|r| r.asset)
            } else {
                None
            }
        });
        let add = if track.is_none() && matches!(base.kind, Kind::Sid | Kind::Model) {
            asset_idx
        } else {
            None
        };
        let name = track.as_ref().map(|t| t.name.clone()).unwrap_or_else(|| {
            if base.kind == Kind::Animation {
                model.source.rf2.clone()
            } else {
                base.name.clone()
            }
        });
        let apply = self.actor.is_some()
            && self
                .renderer
                .as_ref()
                .and_then(|r| self.actor.and_then(|i| r.actor_source(i)))
                .is_some_and(|p| p.eq_ignore_ascii_case(&model.source.rf2));
        let count = clips.len();
        if !self.preview_hwnd.is_null() && IsWindow(self.preview_hwnd) != 0 {
            DestroyWindow(self.preview_hwnd);
        }
        self.preview_hwnd = null_mut();
        match preview::open(hwnd, name, model, clips, initial, add, apply, true) {
            Ok(window) => {
                self.preview_hwnd = window;
                self.status =
                    format!("Предпросмотр: {count} совместимых клипов. Проект не изменён.");
            }
            Err(e) => self.status = format!("Предпросмотр: {e}"),
        }
        true
    }
    unsafe fn preview_clip(&mut self, hwnd: HWND) {
        if let Some(i) = self.sel.filter(|i| {
            self.catalog
                .assets
                .get(*i)
                .is_some_and(|a| a.kind == Kind::Animation)
        }) {
            if self.open_resource_preview(hwnd, Some(i), None) {
                return;
            }
        }
        if self.open_resource_preview(hwnd, None, self.actor) {
            return;
        }
        self.status = "Выберите RF2-модель либо клип для предпросмотра.".into();
    }
    unsafe fn sidebar_layout(&mut self) {
        let l = layout(self.width, self.height, self.timeline_large);
        let (lw, _) = size(l.left);
        ShowWindow(
            self.combo,
            if self.project_panel { SW_HIDE } else { SW_SHOW },
        );
        MoveWindow(
            self.combo,
            l.left.left + 8,
            l.left.top + 34,
            lw - 16,
            240,
            1,
        );
        let sy = l.left.top + if self.project_panel { 36 } else { 68 };
        MoveWindow(self.search, l.left.left + 8, sy, lw - 16, 27, 1);
        let y = sy + 36;
        MoveWindow(
            self.list,
            l.left.left + 8,
            y,
            lw - 16,
            (l.left.bottom - y - 30).max(20),
            1,
        );
    }
    unsafe fn set_project_panel(&mut self, project: bool) {
        if self.project_panel != project || self.bone_panel {
            self.bone_panel = false;
            self.bone_selected = None;
            self.populate_sidebar_combo();
            if let Some(g) = self.renderer.as_mut() {
                g.bone_mode = false;
                g.selected_bone = None;
                self.viewport_dirty = true;
            }
            self.project_panel = project;
            self.sel = None;
            self.tree_rows.clear();
            SetWindowTextW(self.search, w("").as_ptr());
            self.sidebar_layout();
            self.refresh();
        }
    }
    unsafe fn set_bone_panel(&mut self) {
        self.project_panel = false;
        self.bone_panel = true;
        self.bone_filter = BoneFilter::Body;
        self.sel = None;
        self.bone_selected = None;
        self.populate_sidebar_combo();
        if let Some(g) = self.renderer.as_mut() {
            g.bone_mode = true;
            g.bone_filter = self.bone_filter;
            g.selected_bone = None;
            self.viewport_dirty = true;
        }
        SetWindowTextW(self.search, w("").as_ptr());
        self.sidebar_layout();
        self.refresh();
        self.status = "Выберите кость в дереве или в 3D. Кольца вращают выбранную кость.".into();
    }
    unsafe fn refresh_bones(&mut self) {
        let n = GetWindowTextLengthW(self.search).max(0);
        let mut buf = vec![0u16; n as usize + 1];
        GetWindowTextW(self.search, buf.as_mut_ptr(), n + 1);
        let q = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        let info = self
            .actor
            .and_then(|id| self.renderer.as_ref().map(|g| g.bones(id)))
            .unwrap_or_default();
        let human = humanoid_skeleton(&info);
        self.bone_rows.clear();
        SendMessageW(self.list, WM_SETREDRAW, 0, 0);
        SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
        for (i, (name, parent)) in info.iter().enumerate() {
            let friendly = friendly_bone(name);
            if q.is_empty() {
                if self.bone_selected != Some(i) && !self.bone_filter.includes(name, human) {
                    continue;
                }
            } else if !name.to_lowercase().contains(&q)
                && !friendly.to_lowercase().contains(&q)
                && !format!("#{i}").contains(&q)
            {
                continue;
            }
            let mut depth = 0;
            let mut p = *parent;
            while let Some(j) = p {
                depth += 1;
                if depth >= 3 {
                    break;
                }
                p = info.get(j).and_then(|b| b.1);
            }
            let has_key = self
                .actor
                .and_then(|id| self.project.tracks.get(id))
                .is_some_and(|t| {
                    t.rig
                        .channels
                        .iter()
                        .any(|c| c.bone == i && !c.keys.is_empty())
                });
            let label = format!(
                "{}{}{}",
                "  ".repeat(depth),
                if has_key { "◆ " } else { "· " },
                if friendly == *name {
                    format!("{name} · #{i}")
                } else {
                    friendly
                }
            );
            self.bone_rows.push(i);
            let text = w(&label);
            SendMessageW(self.list, LB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        if let Some(i) = self
            .bone_selected
            .and_then(|bone| self.bone_rows.iter().position(|v| *v == bone))
        {
            SendMessageW(self.list, LB_SETCURSEL, i, 0);
        }
        SendMessageW(self.list, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.list, null(), 1);
    }
    unsafe fn select_bone(&mut self, bone: usize) {
        let Some(id) = self.actor else { return };
        let Some(g) = self.renderer.as_mut() else {
            return;
        };
        let info = g.bones(id);
        let Some((name, _)) = info.get(bone) else {
            return;
        };
        self.bone_selected = Some(bone);
        let human = humanoid_skeleton(&info);
        if !self.bone_filter.includes(name, human) {
            self.bone_filter = bone_group(name, human);
            g.bone_filter = self.bone_filter;
            let index = BoneFilter::ALL
                .iter()
                .position(|v| *v == self.bone_filter)
                .unwrap_or(0);
            SendMessageW(self.combo, CB_SETCURSEL, index, 0);
        }
        g.selected_bone = Some(bone);
        g.bone_mode = true;
        if let Some(row) = self.bone_rows.iter().position(|i| *i == bone) {
            SendMessageW(self.list, LB_SETCURSEL, row, 0);
        }
        self.viewport_dirty = true;
        self.inspector_dirty = true;
        self.status = format!("Кость {name} • вращение локальных осей");
    }
    fn bone_edit(&self) -> Option<(usize, usize, String, vital_filmmaker::rig::BoneEdit)> {
        let id = self.actor?;
        let bone = self.bone_selected?;
        let info = self.renderer.as_ref()?.bones(id);
        let (name, _) = info.get(bone)?;
        let edit = self.project.tracks.get(id)?.rig.sample(bone, name, self.t);
        Some((id, bone, name.clone(), edit))
    }
    unsafe fn write_bone(
        &mut self,
        id: usize,
        bone: usize,
        name: &str,
        edit: vital_filmmaker::rig::BoneEdit,
        remember: bool,
    ) {
        if remember {
            self.remember();
        }
        let Some(t) = self.project.tracks.get_mut(id) else {
            return;
        };
        let time = self.t.clamp(t.start, t.end);
        if time > t.start + 0.001
            && !t
                .rig
                .channels
                .iter()
                .any(|c| c.bone == bone && c.name == name)
        {
            t.rig.key(
                bone,
                name,
                t.start,
                vital_filmmaker::rig::BoneEdit::default(),
            );
        }
        t.rig.key(bone, name, time, edit);
        if let Some(g) = self.renderer.as_mut() {
            g.set_rig(id, t.rig.clone());
        }
        self.playing = false;
        self.pose_dirty = true;
        self.inspector_dirty = true;
        self.status = format!("Ключ кости {name} • {time:.2} с");
        if remember {
            self.refresh_bones();
        }
    }
    fn character_track(&self, id: usize) -> bool {
        self.renderer
            .as_ref()
            .and_then(|g| g.actor_source(id))
            .is_some_and(|p| {
                let p = p.replace('\\', "/").to_lowercase();
                p.starts_with("rf2/actors/")
                    || p.starts_with("rf2/characters/")
                    || p.starts_with("rf2/animal/")
            })
    }
    fn weapon_track(&self, id: usize) -> bool {
        self.renderer
            .as_ref()
            .and_then(|g| g.actor_source(id))
            .is_some_and(|p| {
                p.replace('\\', "/")
                    .to_lowercase()
                    .starts_with("rf2/weapons/")
            })
    }
    unsafe fn attach_to_hand(&mut self, hwnd: HWND) {
        let Some(child) = self.actor else { return };
        if self.character_track(child) {
            self.status = "Выберите реквизит или оружие, затем «К руке актёра».".into();
            return;
        }
        self.project.ensure_track_ids();
        let mut choices = Vec::new();
        if let Some(g) = self.renderer.as_ref() {
            for (parent, t) in self.project.tracks.iter().enumerate() {
                if !self.character_track(parent) || !self.project.can_bind(child, parent) {
                    continue;
                }
                let info = g.bones(parent);
                for right in [true, false] {
                    if let Some((bone, name)) = vital_filmmaker::rig::hand_socket(&info, right) {
                        choices.push((
                            parent,
                            bone,
                            name.clone(),
                            format!(
                                "{} → {}{}",
                                t.name,
                                if right {
                                    "правая рука"
                                } else {
                                    "левая рука"
                                },
                                if name.eq_ignore_ascii_case("PORT_MGUN1") {
                                    " (родной порт)"
                                } else {
                                    ""
                                }
                            ),
                        ));
                    }
                }
            }
        }
        if choices.is_empty() {
            self.status = "Добавьте актёра с кистями рук на сцену.".into();
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (i, c) in choices.iter().enumerate() {
            let label = w(&c.3);
            AppendMenuW(menu, MF_STRING, i + 1, label.as_ptr());
        }
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        if let Some((parent, bone, name, _)) = (choice > 0)
            .then(|| choices.get(choice as usize - 1))
            .flatten()
        {
            self.bind_pair(child, *parent, *bone, name.clone());
        }
    }
    unsafe fn bind_object(&mut self, hwnd: HWND) {
        let Some((parent, bone, name, _)) = self.bone_edit() else {
            return;
        };
        if self.weapon_track(parent) {
            self.status = "Выбрано оружие, а не актёр. Используйте «К руке актёра» (H).".into();
            return;
        }
        self.project.ensure_track_ids();
        let candidates: Vec<_> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                *i != parent
                    && !self.character_track(*i)
                    && t.actor.is_some()
                    && matches!(t.kind, Kind::Sid | Kind::Model)
                    && t.rig.binding.is_none()
                    && self.project.can_bind(*i, parent)
            })
            .map(|(i, t)| (i, t.name.clone()))
            .collect();
        if candidates.is_empty() {
            self.status = "Сначала добавьте объект, который хотите привязать.".into();
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (j, (_, label)) in candidates.iter().enumerate() {
            let text = w(label);
            AppendMenuW(menu, MF_STRING, j + 1, text.as_ptr());
        }
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        let Some((child, _)) = (choice > 0)
            .then(|| candidates.get(choice as usize - 1))
            .flatten()
        else {
            return;
        };
        let child = *child;
        self.bind_pair(child, parent, bone, name);
    }
    unsafe fn bind_pair(&mut self, child: usize, parent: usize, mut bone: usize, mut name: String) {
        if self.character_track(child) || !self.project.can_bind(child, parent) {
            self.status = "Привязка отклонена: выбирайте предмет, а не самого персонажа.".into();
            return;
        }
        if self.weapon_track(child)
            && self.character_track(parent)
            && name.replace(" ", "").to_lowercase().ends_with("rhand")
        {
            if let Some((b, n)) = self
                .renderer
                .as_ref()
                .and_then(|g| vital_filmmaker::rig::hand_socket(&g.bones(parent), true))
            {
                bone = b;
                name = n;
            }
        }
        let weapon = self.weapon_track(child);
        let grip = if weapon && self.character_track(parent) {
            let clean = name.replace(" ", "").to_lowercase();
            if clean == "port_mgun1" || clean.ends_with("rhand") || clean.ends_with("lhand") {
                self.game.as_ref().and_then(|g| {
                    self.renderer.as_ref().and_then(|r| {
                        r.native_grip_transform(g, child, parent, bone, !clean.ends_with("lhand"))
                    })
                })
            } else {
                None
            }
        } else {
            None
        };
        self.remember();
        let uid = self.project.tracks[parent].rig.uid;
        let parent_name = self.project.tracks[parent].name.clone();
        let old = self.project.tracks[child].actor.clone().unwrap_or_default();
        let fallback = self
            .renderer
            .as_mut()
            .and_then(|g| g.world_actor_transform(child))
            .unwrap_or_else(|| old.clone());
        let target = &mut self.project.tracks[child];
        // Rebase existing independent keys to offsets around the attachment pivot.
        for k in &mut target.actor_keys {
            for i in 0..3 {
                k.transform.position[i] -= old.position[i];
            }
            k.transform.pitch -= old.pitch;
            k.transform.yaw -= old.yaw;
            k.transform.roll -= old.roll;
        }
        let mut local = grip.clone().unwrap_or_default();
        local.scale *= old.scale;
        for k in &mut target.actor_keys {
            for j in 0..3 {
                k.transform.position[j] += local.position[j];
            }
            k.transform.pitch += local.pitch;
            k.transform.yaw += local.yaw;
            k.transform.roll += local.roll;
        }
        target.actor = Some(local);
        target.rig.binding = Some(vital_filmmaker::rig::Binding {
            parent_uid: uid,
            bone,
            bone_name: name.clone(),
            fallback,
        });
        if let Some(g) = self.renderer.as_mut() {
            g.sync_track(child, target);
            let _ = g.set_time(self.t);
        }
        self.viewport_dirty = true;
        self.status = format!(
            "{} → {} / {}{}",
            target.name,
            parent_name,
            name,
            if grip.is_some() {
                " • оригинальный хват"
            } else {
                ""
            }
        );
    }
    unsafe fn restore_attached(&mut self) {
        let Some(id) = self.actor else { return };
        let Some(fallback) = self
            .project
            .tracks
            .get(id)
            .and_then(|t| t.rig.binding.as_ref())
            .map(|b| b.fallback.clone())
        else {
            return;
        };
        self.remember();
        let t = &mut self.project.tracks[id];
        for k in &mut t.actor_keys {
            for j in 0..3 {
                k.transform.position[j] += fallback.position[j];
            }
            k.transform.pitch += fallback.pitch;
            k.transform.yaw += fallback.yaw;
            k.transform.roll += fallback.roll;
        }
        t.actor = Some(fallback);
        t.rig.binding = None;
        if let Some(g) = self.renderer.as_mut() {
            g.sync_track(id, t);
            let _ = g.set_time(self.t);
            self.viewport_dirty = true;
        }
        self.status = "Исходная позиция и поворот восстановлены.".into();
    }
    unsafe fn detach_object(&mut self) {
        let Some(id) = self.actor else { return };
        if self
            .project
            .tracks
            .get(id)
            .is_none_or(|t| t.rig.binding.is_none())
        {
            return;
        }
        let Some(world) = self
            .renderer
            .as_mut()
            .and_then(|g| g.world_actor_transform(id))
        else {
            return;
        };
        self.remember();
        let t = &mut self.project.tracks[id];
        let old = t.actor.clone().unwrap_or_default();
        for k in &mut t.actor_keys {
            for i in 0..3 {
                k.transform.position[i] += world.position[i] - old.position[i];
            }
            k.transform.pitch += world.pitch - old.pitch;
            k.transform.yaw += world.yaw - old.yaw;
            k.transform.roll += world.roll - old.roll;
        }
        t.actor = Some(world);
        t.rig.binding = None;
        if let Some(g) = self.renderer.as_mut() {
            g.sync_track(id, t);
            let _ = g.set_time(self.t);
        }
        self.viewport_dirty = true;
        self.status = "Объект отвязан от кости.".into();
    }
    unsafe fn sync_tree(&mut self) {
        if !self.project_panel {
            return;
        }
        let n = GetWindowTextLengthW(self.search).max(0);
        let mut b = vec![0u16; n as usize + 1];
        GetWindowTextW(self.search, b.as_mut_ptr(), n + 1);
        let q = String::from_utf16_lossy(&b[..n as usize]);
        let rows = scene_tree_rows(&self.project, &q, self.tree_open);
        if rows != self.tree_rows {
            self.tree_rows = rows;
            SendMessageW(self.list, WM_SETREDRAW, 0, 0);
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            for (_, name) in &self.tree_rows {
                let s = w(name);
                SendMessageW(self.list, LB_ADDSTRING, 0, s.as_ptr() as isize);
            }
            SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.list, null(), 1);
        }
        let target = self
            .actor
            .map(SceneNode::Track)
            .or_else(|| self.tl_sel.and_then(|s| s.track()).map(SceneNode::Track));
        if let Some(row) = target.and_then(|n| self.tree_rows.iter().position(|(id, _)| *id == n)) {
            SendMessageW(self.list, LB_SETCURSEL, row, 0);
        }
    }
    unsafe fn pick_tree(&mut self, double: bool) {
        let row = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
        let Some((node, _)) = (row >= 0)
            .then(|| self.tree_rows.get(row as usize))
            .flatten()
            .cloned()
        else {
            return;
        };
        match node {
            SceneNode::Group(i) => {
                if double {
                    self.tree_open[i] = !self.tree_open[i];
                    self.sync_tree();
                }
            }
            SceneNode::Camera => {
                self.actor = None;
                if let Some(r) = self.renderer.as_mut() {
                    r.selected = None;
                    if double {
                        if let Some(k) = self.project.sample(self.t) {
                            r.camera.apply(&k);
                        }
                        let _ = r.draw();
                    }
                }
                self.tl_sel = self
                    .project
                    .camera
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| (a.t - self.t).abs().total_cmp(&(b.t - self.t).abs()))
                    .map(|(i, _)| TLSelection::Camera(i));
                self.status = "Камера проекта".into();
            }
            SceneNode::Track(i) => {
                self.select_scene_track(i, double);
            }
        }
    }
    unsafe fn select_scene_track(&mut self, i: usize, focus: bool) {
        let Some(track) = self.project.tracks.get(i) else {
            return;
        };
        let actor = track.actor.is_some();
        let (start, end, name) = (track.start, track.end, track.name.clone());
        self.tl_sel = Some(TLSelection::Track(i));
        self.inspector_scroll = 0;
        let group = self.track_group(i);
        self.timeline_open[group] = true;
        let visible = self.rows_visible().max(1);
        let row = self
            .timeline_rows()
            .iter()
            .position(|v| *v == TimelineRow::Track(i))
            .unwrap_or(i);
        if row < self.tl_view.scroll {
            self.tl_view.scroll = row;
        } else if row >= self.tl_view.scroll + visible {
            self.tl_view.scroll = row + 1 - visible;
        }
        self.select_actor(actor.then_some(i));
        if focus && actor {
            self.playing = false;
            self.preview_end = None;
            if self.t < start || self.t >= end {
                self.t = start;
                self.apply_time();
            }
            if let Some(r) = self.renderer.as_mut() {
                if self
                    .project
                    .tracks
                    .get(i)
                    .is_some_and(|t| t.actor.is_some())
                {
                    r.focus_actor(i);
                    let _ = r.draw();
                    self.status = format!("Камера → {}", name);
                } else {
                    self.status = format!("{}: объект не загружен", name);
                }
            }
        } else {
            self.status = format!("Выбрано: {}", name);
        }
        self.sync_tree();
    }
    fn track_group(&self, i: usize) -> usize {
        let t = &self.project.tracks[i];
        match t.kind{
            Kind::Cell|Kind::Level=>0,Kind::Particle=>3,Kind::Sound=>{
                if t.audio.as_ref().is_some_and(|a|matches!(&a.path,vital_filmmaker::audio::AudioPath::Game(p) if p.replace('\\',"/").to_lowercase().contains("/voices/"))){4}else{5}
            }
            _=>{
                let source=self.renderer.as_ref().and_then(|g|g.actor_source(i)).map(str::to_ascii_lowercase);
                if source.as_deref().is_some_and(|p|p.contains("/actors/")||p.contains("/animal/"))||!t.rig.channels.is_empty() {1}else{2}
            }
        }
    }
    fn timeline_rows(&self) -> Vec<TimelineRow> {
        let mut rows = Vec::new();
        for group in 0..TRACK_GROUPS.len() {
            let ids: Vec<_> = (0..self.project.tracks.len())
                .filter(|i| self.track_group(*i) == group)
                .collect();
            if ids.is_empty() {
                continue;
            }
            // A single category remains especially compact; with multiple categories headers collapse independently.
            let has_other = self
                .project
                .tracks
                .iter()
                .enumerate()
                .any(|(i, _)| self.track_group(i) != group);
            if has_other {
                rows.push(TimelineRow::Group(group));
            }
            if self.timeline_open[group] || !has_other {
                for i in ids {
                    rows.push(TimelineRow::Track(i));
                    if self.bone_panel && self.actor == Some(i) {
                        for (c, ch) in self.project.tracks[i].rig.channels.iter().enumerate() {
                            if !ch.keys.is_empty() {
                                rows.push(TimelineRow::Bone(i, c));
                            }
                        }
                    }
                }
            }
        }
        rows
    }
    fn timeline_row_at(&self, y: i32) -> Option<TimelineRow> {
        let l = layout(self.width, self.height, self.timeline_large);
        let (_, _, _, _, first) = self.time_rect();
        if y < first || y >= l.timeline.bottom - 26 {
            return None;
        }
        self.timeline_rows()
            .get(self.tl_view.scroll + ((y - first) / 34) as usize)
            .copied()
    }
    fn timeline_track_at(&self, y: i32) -> Option<usize> {
        match self.timeline_row_at(y) {
            Some(TimelineRow::Track(i) | TimelineRow::Bone(i, _)) => Some(i),
            _ => None,
        }
    }
    unsafe fn refresh(&mut self) {
        if self.bone_panel {
            self.refresh_bones();
            return;
        }
        if self.project_panel {
            self.sync_tree();
            return;
        }
        let n = GetWindowTextLengthW(self.search).max(0);
        let mut buf = vec![0u16; n as usize + 1];
        GetWindowTextW(self.search, buf.as_mut_ptr(), n + 1);
        let q = String::from_utf16_lossy(&buf[..n as usize]);
        let groups = self.browser_index.groups(&self.catalog, self.category, &q);
        self.filtered = groups.values().flatten().map(|e| e.asset).collect();
        self.browser_rows.clear();
        let mut labels = Vec::<String>::new();
        if self.category == BrowserCategory::Animation {
            if self.actor.is_some() {
                self.filtered = self
                    .filtered
                    .iter()
                    .copied()
                    .filter(|i| self.compatible(&self.catalog.assets[*i]))
                    .collect();
                self.filtered.sort_by_key(|i| {
                    self.catalog.assets[*i]
                        .clip
                        .as_ref()
                        .map(|c| c.clip_id)
                        .unwrap_or(0)
                });
                for &i in &self.filtered {
                    let a = &self.catalog.assets[i];
                    let label = a
                        .clip
                        .as_ref()
                        .map(|c| {
                            format!(
                                "#{:03} | {}–{} | {:.2} с | {} FPS",
                                c.clip_id,
                                c.first,
                                c.last,
                                c.duration(),
                                c.fps
                            )
                        })
                        .unwrap_or_else(|| a.name.clone());
                    self.browser_rows.push(BrowserRow::Asset(i));
                    labels.push(label);
                }
            } else {
                self.filtered.clear();
                self.status = "Выберите актёра на сцене, чтобы увидеть его анимации.".into();
            }
        } else {
            let mut groups: Vec<_> = groups.into_iter().collect();
            if self.category == BrowserCategory::Locations {
                groups.sort_by_key(|(name, _)| {
                    if name == "Пуэрто-Сомбра" {
                        0
                    } else if name.starts_with("Ландшафт") {
                        2
                    } else {
                        1
                    }
                });
            }
            if self.category == BrowserCategory::Actors {
                groups.sort_by_key(|(name, _)| u8::from(name != "Персонажи"));
            }
            for (group, items) in groups {
                let default_open = match self.category {
                    BrowserCategory::Locations => group == "Пуэрто-Сомбра",
                    BrowserCategory::Actors => group == "Персонажи",
                    BrowserCategory::Weapons => group != "Упрощённые модели",
                    BrowserCategory::Transport => {
                        !matches!(group.as_str(), "Кабины и детали" | "Повреждённые варианты")
                    }
                    BrowserCategory::Scenes => true,
                    _ => items.len() < 12,
                };
                let key = format!("{}\0{}", q.trim().to_lowercase(), group);
                let open = self
                    .browser_group_overrides
                    .get(&(self.category, key))
                    .copied()
                    .unwrap_or(default_open || !q.trim().is_empty());
                self.browser_rows.push(BrowserRow::Group(group.clone()));
                labels.push(format!(
                    "{} {} ({})",
                    if open { "▾" } else { "▸" },
                    group,
                    items.len()
                ));
                if open {
                    for e in items {
                        self.browser_rows.push(BrowserRow::Asset(e.asset));
                        labels.push(format!("    {}", e.label));
                    }
                }
            }
        }
        self.sel = None;
        SendMessageW(self.list, WM_SETREDRAW, 0, 0);
        SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
        for label in labels {
            let s = w(&label);
            SendMessageW(self.list, LB_ADDSTRING, 0, s.as_ptr() as isize);
        }
        SendMessageW(self.list, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.list, null(), 1);
    }
    unsafe fn resize(&mut self, hwnd: HWND) {
        let mut a = zeroed();
        GetClientRect(hwnd, &mut a);
        self.width = a.right.max(1);
        self.height = a.bottom.max(1);
        let l = layout(self.width, self.height, self.timeline_large);
        self.sidebar_layout();
        let (ww, hh) = size(l.preview);
        MoveWindow(self.viewport, l.preview.left, l.preview.top, ww, hh, 1);
        if let Some(g) = self.renderer.as_mut() {
            if let Err(e) = g.resize(ww.max(1) as u32, hh.max(1) as u32) {
                self.status = format!("GPU resize: {e}")
            }
        }
    }
    unsafe fn select(&mut self) {
        let i = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
        self.sel = if i >= 0 {
            match self.browser_rows.get(i as usize) {
                Some(BrowserRow::Asset(i)) => Some(*i),
                Some(BrowserRow::Group(_)) => {
                    self.status = "Двойной щелчок — раскрыть или свернуть группу.".into();
                    None
                }
                _ => None,
            }
        } else {
            None
        };
    }
    unsafe fn open_browser_group(&mut self) -> bool {
        let i = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
        let Some(BrowserRow::Group(group)) = (i >= 0)
            .then(|| self.browser_rows.get(i as usize))
            .flatten()
            .cloned()
        else {
            return false;
        };
        let open = matches!(
            self.browser_rows.get(i as usize + 1),
            Some(BrowserRow::Asset(_))
        );
        let n = GetWindowTextLengthW(self.search).max(0);
        let mut buf = vec![0u16; n as usize + 1];
        GetWindowTextW(self.search, buf.as_mut_ptr(), n + 1);
        let q = String::from_utf16_lossy(&buf[..n as usize]);
        let key = format!("{}\0{}", q.trim().to_lowercase(), group);
        self.browser_group_overrides
            .insert((self.category, key), !open);
        let top = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0);
        self.refresh();
        SendMessageW(self.list, LB_SETTOPINDEX, top.max(0) as usize, 0);
        true
    }
    unsafe fn load(&mut self, a: Asset, reset: bool) {
        let Some(ref g) = self.game else { return };
        let Some(rel) = a.relative.as_deref() else {
            self.status = "У ресурса нет LV2".into();
            return;
        };
        if !matches!(a.kind, Kind::Cell | Kind::Level) {
            self.status = "Для открытия сцены выберите клетку или LV2.".into();
            return;
        }
        let now = Instant::now();
        self.status = format!("Чтение {rel}…");
        let loaded = if a.kind == Kind::Cell {
            a.key
                .strip_prefix("smid:")
                .and_then(|v| v.parse().ok())
                .map(|id| world::load_region(g, &self.catalog.cells, id, 1))
                .unwrap_or_else(|| world::load_level(g, rel))
        } else {
            world::load_level(g, rel)
        };
        match loaded {
            Ok(scene) => {
                let l = layout(self.width, self.height, self.timeline_large);
                let (ww, hh) = size(l.preview);
                match Renderer::new(
                    DxHwnd(self.viewport),
                    ww.max(1) as u32,
                    hh.max(1) as u32,
                    &scene,
                ) {
                    Ok(mut d) => {
                        d.environment = self.project.environment;
                        let sky_error = d.load_sky(g).err();
                        d.load_placed(g, &self.catalog, &scene);
                        if !reset {
                            if let Some(k) = self.project.sample(self.t) {
                                d.camera.apply(&k);
                                let _ = d.draw();
                            }
                        }
                        self.status = format!(
                            "{} | GPU • {} треуг. • {:.2} с",
                            rel,
                            d.triangles,
                            now.elapsed().as_secs_f32()
                        );
                        if let Some(e) = sky_error {
                            self.status = format!("Окружение: {e}");
                        }
                        self.renderer = Some(d);
                        self.actor = None;
                        self.world_asset = Some(a.clone());
                        if reset {
                            self.project
                                .tracks
                                .retain(|t| !matches!(t.kind, Kind::Cell | Kind::Level));
                            self.project.camera.clear();
                            self.project.add(&a, 0.);
                            if let Some(t) = self.project.tracks.last_mut() {
                                t.end = self.project.duration;
                            }
                            self.t = 0.;
                            self.playing = false;
                        }
                        self.restore_actors();
                    }
                    Err(e) => self.status = format!("D3D9: {e}"),
                }
            }
            Err(e) => self.status = format!("LV2: {e}"),
        }
    }
    unsafe fn restore_actors(&mut self) {
        let Some(g) = self.game.as_ref() else { return };
        let Some(r) = self.renderer.as_mut() else {
            return;
        };
        self.project.ensure_track_ids();
        let point = r.spawn_point();
        let mut failed = 0;
        for (i, t) in self.project.tracks.iter_mut().enumerate() {
            if t.kind == Kind::Particle {
                if let (Some(rel), Some(p)) = (t.relative.as_deref(), t.actor.clone()) {
                    if r.add_effect(g, i, rel, p, t.start, Some(t.end)).is_err() {
                        failed += 1
                    }
                }
                continue;
            }
            if !matches!(t.kind, Kind::Sid | Kind::Model) {
                continue;
            }
            let Some(a) = self
                .catalog
                .assets
                .iter()
                .find(|a| a.key == t.key && a.kind == t.kind)
            else {
                failed += 1;
                continue;
            };
            let Some(mut src) = model::source(a) else {
                failed += 1;
                continue;
            };
            if let Some(p) = t.rig.skin_override.clone() {
                src.skin = Some(p)
            }
            match ActorModel::load(g, src).and_then(|mut m| {
                m.apply_rig_materials(g, &t.rig)?;
                Ok(m)
            }) {
                Ok(m) => {
                    let transform = t
                        .actor
                        .get_or_insert_with(|| ActorTransform {
                            position: [point[0] + i as f32 * 1.5, point[1], point[2]],
                            ..Default::default()
                        })
                        .clone();
                    if r.add_actor(i, m, transform, t.start, t.end, t.animation.clone())
                        .is_err()
                    {
                        failed += 1
                    } else {
                        r.sync_track(i, t);
                    }
                }
                Err(_) => failed += 1,
            }
        }
        let _ = r.set_time(self.t);
        let _ = r.draw();
        if failed > 0 {
            self.status = format!(
                "{} объектов восстановлено, {} ресурсов отсутствуют/не поддерживаются",
                r.actor_count(),
                failed
            )
        }
    }
    unsafe fn apply_surface_resource(&mut self, a: &Asset) {
        let Some(id) = self.actor else {
            self.status = "Выберите объект в сцене.".into();
            return;
        };
        let Some(g) = self.game.as_ref() else { return };
        let Some(r) = self.renderer.as_ref() else {
            return;
        };
        let Some(path) = a.relative.as_deref() else {
            return;
        };
        let Some(t) = self.project.tracks.get(id) else {
            return;
        };
        let Some(original) = self
            .catalog
            .assets
            .iter()
            .find(|x| x.key == t.key && x.kind == t.kind)
            .and_then(model::source)
        else {
            return;
        };
        let mut rig = t.rig.clone();
        if a.kind == Kind::Skin {
            match ActorModel::check_skin(g, &original, path) {
                Ok(true) => rig.skin_override = Some(path.to_owned()),
                Ok(false) => {
                    self.status = "Этот SKN не содержит материалов выбранной RF2-модели.".into();
                    return;
                }
                Err(e) => {
                    self.status = e.to_string();
                    return;
                }
            }
        } else {
            let slots = r.actor_materials(id);
            if slots.is_empty() {
                return;
            }
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            for (i, n) in slots.iter().enumerate() {
                let label = w(&format!("{} · {}", i + 1, n));
                AppendMenuW(menu, MF_STRING, i + 1, label.as_ptr());
            }
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                GetParent(self.viewport),
                null(),
            );
            DestroyMenu(menu);
            if choice <= 0 {
                return;
            }
            let batch = choice as usize - 1;
            rig.materials
                .retain(|v| v.batch != batch || v.texture_only != (a.kind == Kind::Texture));
            rig.materials.push(vital_filmmaker::rig::MaterialOverride {
                batch,
                relative: path.to_owned(),
                texture_only: a.kind == Kind::Texture,
            });
        }
        let mut source = original;
        if let Some(p) = rig.skin_override.clone() {
            source.skin = Some(p);
        }
        let model = ActorModel::load(g, source).and_then(|mut m| {
            m.apply_rig_materials(g, &rig)?;
            Ok(m)
        });
        match model {
            Ok(m) => {
                self.remember();
                if let Some(r) = self.renderer.as_mut() {
                    if let Err(e) = r.replace_actor_model(id, m) {
                        self.status = e.to_string();
                        return;
                    }
                    self.project.tracks[id].rig = rig;
                    r.sync_track(id, &self.project.tracks[id]);
                    let _ = r.set_time(self.t);
                    self.viewport_dirty = true;
                    self.status = format!("Применён ресурс: {}", a.name);
                }
            }
            Err(e) => self.status = format!("Материал: {e}"),
        }
    }
    unsafe fn import_cutscene(&mut self, a: &Asset) {
        let Some(g) = self.game.as_ref() else { return };
        let Some(s) = self
            .catalog
            .scenes
            .iter()
            .find(|s| a.key == format!("cutscene:{}", s.name))
            .cloned()
        else {
            return;
        };
        let Some(camera) = s.camera.as_deref() else {
            self.status = "У этой кат-сцены нет отдельной камеры RF2.".into();
            return;
        };
        let data = std::fs::read(g.0.join(camera))
            .and_then(|b| vital_filmmaker::rf2::camera_keys(&b, s.first, s.last, s.fps));
        match data {
            Ok(mut keys) => {
                let start = self.t;
                // Keep native path shape in metres and position its first camera at the current working eye.
                let anchor = self.renderer.as_ref().map(|r| r.camera.position());
                let Some(first) = keys.first().map(|k| k.position.map(|x| x / 100.)) else {
                    return;
                };
                let sound = s
                    .sound
                    .as_deref()
                    .and_then(|p| vital_filmmaker::audio::AudioClip::game(g, p).ok());
                self.remember();
                let end = start + s.duration();
                self.project.include_time(end);
                self.project.camera.retain(|k| k.t < start || k.t > end);
                for k in &mut keys {
                    k.t += start;
                    k.position = k.position.map(|x| x / 100.);
                    if let Some(pos) = anchor {
                        for i in 0..3 {
                            k.position[i] += pos[i] - first[i];
                        }
                    }
                }
                let count = keys.len();
                self.project.camera.extend(keys);
                self.project.camera.sort_by(|a, b| a.t.total_cmp(&b.t));
                if let Some(c) = sound {
                    self.project
                        .add_audio(c, format!("Звук SCENE-{}", s.name), start);
                }
                self.status = format!(
                    "Камера SCENE-{} · {} исходных ключей; скриптовые события не импортированы.",
                    s.name, count
                );
                self.apply_time();
            }
            Err(e) => self.status = format!("Камера кат-сцены: {e}"),
        }
    }
    unsafe fn add_scene_resource(&mut self, a: Asset) {
        if a.kind == Kind::Sound {
            if let (Some(g), Some(rel)) = (self.game.as_ref(), a.relative.as_deref()) {
                match vital_filmmaker::audio::AudioClip::game(g, rel) {
                    Ok(c) => {
                        self.remember();
                        let i = self.project.add_audio(c, a.name.clone(), self.t);
                        self.tl_sel = Some(TLSelection::Track(i));
                        self.status = format!("Звук добавлен: {}", a.name);
                    }
                    Err(e) => self.status = format!("Аудио: {e}"),
                }
            }
            return;
        }
        if a.kind == Kind::Particle {
            let Some(g) = self.game.as_ref() else { return };
            let Some(r) = self.renderer.as_mut() else {
                self.status = "Сначала загрузите локацию.".into();
                return;
            };
            let Some(rel) = a.relative.as_deref() else {
                return;
            };
            let position = r.spawn_point();
            let transform = ActorTransform {
                position,
                ..Default::default()
            };
            let id = self.project.tracks.len();
            let start = self.t;
            match r.add_effect(g, id, rel, transform.clone(), start, None) {
                Ok((duration, warnings)) => {
                    self.tl_history.push(TLSnapshot::take(&self.project));
                    self.project.add_actor(&a, start, transform);
                    self.project.include_time(start + duration);
                    self.project.tracks[id].end = start + duration;
                    r.sync_track(id, &self.project.tracks[id]);
                    self.actor = Some(id);
                    self.tl_sel = Some(TLSelection::Track(id));
                    r.focus_actor(id);
                    let _ = r.set_time(start);
                    let _ = r.draw();
                    self.status = format!(
                        "Эффект {} · {:.2} с · примечаний: {}",
                        a.name, duration, warnings
                    );
                }
                Err(e) => self.status = format!("PPR: {e}"),
            }
            return;
        }
        if matches!(a.kind, Kind::Material | Kind::Texture | Kind::Skin) {
            self.apply_surface_resource(&a);
            return;
        }
        if a.kind == Kind::Cutscene {
            self.import_cutscene(&a);
            return;
        }
        if matches!(a.kind, Kind::Cell | Kind::Level) {
            self.load(a, true);
            return;
        }
        let Some(g) = self.game.as_ref() else { return };
        let Some(r) = self.renderer.as_mut() else {
            self.status = "Сначала откройте карту.".into();
            return;
        };
        if matches!(a.kind, Kind::Sid | Kind::Model) {
            let Some(src) = model::source(&a) else {
                self.status = "У SID нет видимой оригинальной RF2-модели".into();
                return;
            };
            match ActorModel::load(g, src) {
                Ok(m) => {
                    let position = r.spawn_point();
                    let transform = ActorTransform {
                        position,
                        ..Default::default()
                    };
                    let i = self.project.tracks.len();
                    match r.add_actor(i, m, transform.clone(), self.t, self.project.duration, None)
                    {
                        Ok(()) => {
                            self.project.add_actor(&a, self.t, transform);
                            r.sync_track(i, &self.project.tracks[i]);
                            self.actor = Some(i);
                            r.focus_actor(i);
                            let _ = r.set_time(self.t);
                            let _ = r.draw();
                            self.status =
                                format!("{} добавлен в сцену. Выберите ось в свойствах.", a.name)
                        }
                        Err(e) => self.status = format!("GPU model: {e}"),
                    }
                }
                Err(e) => self.status = format!("RF2 {}: {e}", a.name),
            }
            return;
        }
        if a.kind == Kind::Animation {
            let Some(id) = self.actor else {
                self.status = "Сначала выберите актёра.".into();
                return;
            };
            let Some(c) = a.clip.clone() else { return };
            if !r
                .actor_source(id)
                .zip(a.relative.as_deref())
                .is_some_and(|(m, p)| m.eq_ignore_ascii_case(p))
            {
                self.status = "Клип принадлежит другой RF2-модели. Откройте клипы актёра.".into();
                return;
            }
            let start = self.t.max(self.project.tracks[id].start);
            if start >= self.project.tracks[id].end {
                self.status = "Установите курсор внутри дорожки актёра.".into();
                return;
            }
            match r.assign_clip(id, c.clone()) {
                Ok(()) => {
                    self.tl_history.push(TLSnapshot::take(&self.project));
                    let segment = self.project.tracks[id]
                        .insert_clip(c.clone(), start)
                        .unwrap();
                    r.set_actor_segments(id, self.project.tracks[id].segments.clone());
                    self.tl_sel = self.project.tracks[id]
                        .segments
                        .iter()
                        .position(|s| s.start == segment.start && s.clip.clip_id == c.clip_id)
                        .map(|j| TLSelection::Clip(id, j));
                    self.t = start;
                    self.preview_end = Some(segment.end);
                    self.last = Instant::now();
                    self.playing = true;
                    let _ = r.set_time(start);
                    let _ = r.draw();
                    self.status = format!(
                        "Клип #{} • {}–{} • {:.2} сек • предпросмотр",
                        c.clip_id,
                        c.first,
                        c.last,
                        c.duration()
                    );
                }
                Err(e) => self.status = e.to_string(),
            }
            return;
        }
        self.status = "Выберите SID, модель RF2 или родной клип.".into();
    }
    unsafe fn select_actor(&mut self, id: Option<usize>) {
        if self.actor != id {
            self.inspector_scroll = 0;
            self.bone_selected = None;
        }
        self.actor = id.filter(|i| {
            self.project
                .tracks
                .get(*i)
                .is_some_and(|t| t.actor.is_some())
        });
        if let Some(r) = self.renderer.as_mut() {
            r.selected = self.actor;
            r.rotate_gizmo = self.rotate_gizmo;
            r.bone_mode = self.bone_panel;
            r.bone_filter = self.bone_filter;
            r.selected_bone = self.bone_selected;
            let _ = r.draw();
        }
        if self.bone_panel {
            self.refresh_bones();
        } else if self.project_panel {
            self.sync_tree();
        } else if self.category == BrowserCategory::Animation {
            self.refresh();
        }
    }
    unsafe fn edit_actor(&mut self, a: Action) {
        let Some(i) = self.actor else { return };
        let Some(t) = self
            .project
            .tracks
            .get_mut(i)
            .and_then(|t| t.actor.as_mut())
        else {
            return;
        };
        let Some(r) = self.renderer.as_mut() else {
            return;
        };
        match a {
            Action::Move(axis, d) => t.position[axis] += d,
            Action::Rotate(d) => t.yaw = (t.yaw + d).rem_euclid(360.),
            Action::Scale(f) => t.scale = (t.scale * f).clamp(0.05, 20.),
            Action::FocusActor => {
                r.focus_actor(i);
                let _ = r.draw();
                return;
            }
            Action::KeyActor => {
                self.tl_history.push(TLSnapshot::take(&self.project));
                self.project.tracks[i].key_actor(self.t);
                self.status = format!("Ключ объекта • {:.2} с", self.t);
                return;
            }
            Action::DeleteActor => {
                r.delete_actor(i);
                self.project.remove_track(i);
                for (j, t) in self.project.tracks.iter().enumerate() {
                    r.sync_track(j, t);
                }
                let _ = r.set_time(self.t);
                self.actor = None;
                let _ = r.draw();
                return;
            }
            _ => return,
        }
        r.transform_actor(i, t.clone());
        let _ = r.draw();
    }
    unsafe fn end_look(&mut self, restore: bool) {
        self.look = false;
        self.look_anchor = None;
        if let Some(p) = self.look_return.take() {
            if restore {
                SetCursorPos(p.x, p.y);
            }
        }
        SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
    }
    unsafe fn begin_look(&mut self) {
        let mut p: POINT = zeroed();
        let mut bounds: RECT = zeroed();
        if GetCursorPos(&mut p) != 0 && GetClientRect(self.viewport, &mut bounds) != 0 {
            let mut center = POINT {
                x: bounds.right / 2,
                y: bounds.bottom / 2,
            };
            if ClientToScreen(self.viewport, &mut center) != 0
                && SetCursorPos(center.x, center.y) != 0
            {
                self.look_return = Some(p);
                self.look_anchor = Some(center);
                SetCursor(null_mut());
            }
        }
        self.look = true;
    }
    unsafe fn draw_view(&mut self) {
        self.viewport_dirty = false;
        if let Some(g) = self.renderer.as_mut() {
            if let Err(e) = g.draw() {
                self.status = format!("GPU: {e}");
            }
        } else {
            let dc = GetDC(self.viewport);
            let mut q = zeroed();
            GetClientRect(self.viewport, &mut q);
            fill(dc, q, 0x151311);
            txt(
                dc,
                self.bold,
                SOFT,
                22,
                22,
                "Откройте оригинальную клетку Xenus",
            );
            ReleaseDC(self.viewport, dc);
        }
    }
    unsafe fn apply_time(&mut self) {
        self.seek_dirty = false;
        self.pose_dirty = false;
        if let Some(g) = self.renderer.as_mut() {
            if self.playing && self.preview_end.is_none() {
                if let Some(k) = self.project.sample(self.t) {
                    g.camera.apply(&k);
                }
            }
            for (i, t) in self.project.tracks.iter_mut().enumerate() {
                if !t.actor_keys.is_empty() {
                    if let Some(pos) = t.sample_actor(self.t) {
                        t.actor = Some(pos.clone());
                        g.transform_actor(i, pos);
                    }
                }
            }
            if let Err(e) = g.set_time(self.t) {
                self.status = format!("RF2: {e}");
            }
            self.draw_view();
        }
    }
    unsafe fn file_dialog(hwnd: HWND, save: bool) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        if save {
            let n = w("scene.vfs.json");
            buf[..n.len()].copy_from_slice(&n)
        }
        let filter = w("Vital Scene (*.vfs.json)\0*.vfs.json\0Все файлы\0*.*\0");
        let ext = w("vfs.json");
        let mut d: OPENFILENAMEW = zeroed();
        d.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        d.hwndOwner = hwnd;
        d.lpstrFilter = filter.as_ptr();
        d.lpstrFile = buf.as_mut_ptr();
        d.nMaxFile = buf.len() as u32;
        d.lpstrDefExt = ext.as_ptr();
        d.Flags = OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            };
        let ok = if save {
            GetSaveFileNameW(&mut d)
        } else {
            GetOpenFileNameW(&mut d)
        };
        if ok == 0 {
            return None;
        }
        let n = buf.iter().position(|v| *v == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
    unsafe fn import_audio(&mut self, hwnd: HWND) {
        let mut buf = vec![0u16; 32768];
        let filter = w("Аудиофайлы (*.wav;*.ogg;*.mp3)\0*.wav;*.ogg;*.mp3\0Все файлы\0*.*\0");
        let mut d: OPENFILENAMEW = zeroed();
        d.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        d.hwndOwner = hwnd;
        d.lpstrFilter = filter.as_ptr();
        d.lpstrFile = buf.as_mut_ptr();
        d.nMaxFile = buf.len() as u32;
        d.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST;
        if GetOpenFileNameW(&mut d) == 0 {
            return;
        }
        let n = buf.iter().position(|v| *v == 0).unwrap_or(0);
        let file = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        match vital_filmmaker::audio::AudioClip::import(&file) {
            Ok(clip) => {
                self.remember();
                let name = file
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let i = self.project.add_audio(clip, name, self.t);
                self.tl_sel = Some(TLSelection::Track(i));
                self.status = "Локальный звук добавлен в монтаж.".into();
            }
            Err(e) => self.status = format!("Импорт аудио: {e}"),
        }
    }
    fn sync_audio(&mut self) {
        if !self.playing {
            self.audio.stop();
            return;
        }
        let Some(g) = self.game.as_ref() else { return };
        let clips: Vec<_> = self
            .project
            .tracks
            .iter()
            .filter_map(|t| {
                t.audio
                    .as_ref()
                    .map(|a| vital_filmmaker::audio::AudioTrack {
                        clip: a.clone(),
                        start: t.start,
                        end: t.end,
                    })
            })
            .collect();
        self.audio.sync(g, self.t, self.playing, &clips);
        if let Some(e) = self.audio.take_error() {
            self.status = format!("Аудио: {e}");
        }
    }
    unsafe fn set_project_duration(&mut self, seconds: f32) {
        self.remember();
        match self.project.set_duration(seconds) {
            Ok(()) => {
                self.t = self.t.min(self.project.duration);
                self.playing = false;
                self.preview_end = None;
                self.audio.stop();
                self.tl_view.pan(0., self.project.duration);
                self.show_playhead();
                self.seek_dirty = true;
                self.status = format!(
                    "Длительность: {:.2} с. Ключи и клипы за границей сохранены.",
                    self.project.duration
                );
            }
            Err(e) => {
                self.tl_history.pop();
                self.status = e.to_string();
            }
        }
    }
    unsafe fn begin_movie(&mut self, hwnd: HWND) {
        if self.export.is_some() {
            self.cancel_movie(false);
            return;
        }
        if self.renderer.is_none() {
            self.status = "Сначала загрузите карту для экспорта.".into();
            return;
        }
        let Some(game) = self.game.clone() else {
            return;
        };
        let Some(ffmpeg) = movie::find_ffmpeg() else {
            self.status = "FFmpeg не найден. Поместите ffmpeg.exe рядом с Vital Filmmaker.".into();
            return;
        };
        let menu = CreatePopupMenu();
        for (i, p) in movie::PRESETS.iter().enumerate() {
            let label = format!(
                "{}×{} / {} FPS{}",
                p.width,
                p.height,
                p.fps,
                if i == 0 {
                    "  •  быстрый"
                } else if i == 2 {
                    "  •  Full HD"
                } else {
                    ""
                }
            );
            AppendMenuW(menu, MF_STRING, i + 1, w(&label).as_ptr());
        }
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        let Some(preset) = choice
            .checked_sub(1)
            .and_then(|i| movie::PRESETS.get(i as usize))
            .copied()
        else {
            return;
        };
        let mut filename = vec![0u16; 32768];
        let initial = w("Vital-scene.mp4");
        filename[..initial.len()].copy_from_slice(&initial);
        let filter = w("Видео MP4 (*.mp4)\0*.mp4\0\0");
        let ext = w("mp4");
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = filename.as_mut_ptr();
        dialog.nMaxFile = filename.len() as u32;
        dialog.lpstrDefExt = ext.as_ptr();
        dialog.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut dialog) == 0 {
            return;
        }
        let n = filename.iter().position(|v| *v == 0).unwrap_or(0);
        let output = PathBuf::from(String::from_utf16_lossy(&filename[..n]));
        if !output
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case("mp4"))
        {
            self.status = "Для экспорта выберите файл с расширением .mp4.".into();
            return;
        }
        let total = preset.frames(self.project.duration);
        let Some(g) = self.renderer.as_ref() else {
            return;
        };
        let camera = g.camera.clone();
        let target = match g.movie_target(preset.width, preset.height) {
            Ok(v) => v,
            Err(e) => {
                self.status = format!("GPU экспорт: {e}");
                return;
            }
        };
        let worker = match movie::Worker::start(
            ffmpeg,
            game,
            movie::timeline_audio(&self.project),
            preset,
            total,
            output,
        ) {
            Ok(v) => v,
            Err(e) => {
                self.status = format!("Экспорт: {e}");
                return;
            }
        };
        self.playing = false;
        self.preview_end = None;
        self.audio.stop();
        self.keys = 0;
        self.drag = false;
        self.pan = false;
        self.end_look(false);
        if !self.preview_hwnd.is_null() && IsWindow(self.preview_hwnd) != 0 {
            DestroyWindow(self.preview_hwnd);
            self.preview_hwnd = null_mut();
        }
        self.export = Some(ExportState {
            target,
            worker,
            preset,
            total,
            sent: 0,
            pending: None,
            ready: false,
            camera,
            cancelling: false,
            failure: None,
            close_after: false,
        });
        self.status = format!(
            "Подготовка MP4: {}×{} / {} FPS • Escape — отмена",
            preset.width, preset.height, preset.fps
        );
    }
    fn cancel_movie(&mut self, close_after: bool) {
        if let Some(job) = self.export.as_mut() {
            job.cancelling = true;
            job.close_after |= close_after;
            job.worker.cancel();
            job.pending = None;
            self.status = "Отмена экспорта…".into();
        }
    }
    unsafe fn movie_tick(&mut self, hwnd: HWND) {
        let Some(mut job) = self.export.take() else {
            return;
        };
        let mut completed = None;
        loop {
            let event = match job.worker.events.try_recv() {
                Ok(e) => e,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if completed.is_none() {
                        completed = Some("Экспорт прерван: кодировщик завершился.".into());
                    }
                    break;
                }
            };
            match event {
                movie::Event::Ready => {
                    job.ready = true;
                }
                movie::Event::Finished(result) => {
                    completed = Some(match result {
                        Ok(p) => format!("MP4 готов: {}", p.display()),
                        Err(e) => format!("Ошибка экспорта: {e}"),
                    });
                }
                movie::Event::Cancelled => {
                    completed = Some(
                        job.failure
                            .take()
                            .map(|e| format!("Ошибка экспорта: {e}"))
                            .unwrap_or_else(|| "Экспорт отменён. Исходный проект сохранён.".into()),
                    );
                }
            }
        }
        if let Some(message) = completed {
            let camera = job.camera.clone();
            let close = job.close_after;
            drop(job);
            if let Some(g) = self.renderer.as_mut() {
                g.camera = camera;
                for (i, t) in self.project.tracks.iter().enumerate() {
                    if let Some(pos) = t.sample_actor(self.t) {
                        g.transform_actor(i, pos);
                    }
                }
                let _ = g.set_time(self.t);
            }
            self.status = message;
            self.resize(hwnd);
            self.viewport_dirty = true;
            self.last_move = Instant::now();
            InvalidateRect(hwnd, null(), 0);
            if close {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            return;
        }
        if job.ready && !job.cancelling && job.sent < job.total {
            if job.pending.is_none() {
                let time = job.sent as f32 / job.preset.fps as f32;
                let result = self
                    .renderer
                    .as_mut()
                    .ok_or_else(|| std::io::Error::other("Renderer missing"))
                    .and_then(|g| {
                        movie::sample_pose(g, &self.project, time, &job.camera)?;
                        g.movie_frame(&mut job.target)
                            .map_err(std::io::Error::other)
                    });
                match result {
                    Ok(frame) => job.pending = Some(frame),
                    Err(e) => {
                        job.failure = Some(e.to_string());
                        job.cancelling = true;
                        job.worker.cancel();
                    }
                }
            }
            if let Some(frame) = job.pending.take() {
                match job.worker.try_frame(frame) {
                    Ok(()) => job.sent += 1,
                    Err(std::sync::mpsc::TrySendError::Full(frame)) => job.pending = Some(frame),
                    Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                        job.ready = false;
                    }
                }
            }
            if job.sent == job.total {
                self.status = "Финализация MP4 и звуковой дорожки…".into();
            } else if !job.cancelling {
                self.status = format!(
                    "Экспорт MP4: {:.1}% • кадр {}/{} • Escape — отмена",
                    100. * job.sent as f32 / job.total as f32,
                    job.sent,
                    job.total
                );
            }
        }
        let repaint = job.sent % 10 == 0 || job.sent == job.total || job.cancelling;
        self.export = Some(job);
        if repaint {
            let footer = r(0, self.height - 23, self.width, 23);
            InvalidateRect(hwnd, &footer, 0);
        }
    }
    unsafe fn apply_audio_fades(&mut self, change: audio_fades_dialog::FadeChange) {
        let Some(i) = self
            .project
            .tracks
            .iter()
            .position(|t| t.rig.uid == change.uid && t.audio.is_some())
        else {
            self.status = "Звуковая дорожка больше не существует.".into();
            return;
        };
        let t = &self.project.tracks[i];
        let clip = t.audio.as_ref().unwrap();
        let span = (t.end - t.start)
            .min((clip.duration - clip.source_in).max(0.))
            .max(0.);
        if !change.fade_in.is_finite()
            || !change.fade_out.is_finite()
            || change.fade_in < 0.
            || change.fade_out < 0.
            || change.fade_in > span + 0.001
            || change.fade_out > span + 0.001
        {
            self.status = "Длительность дорожки изменилась: откройте обработку заново.".into();
            return;
        }
        self.remember();
        self.project.tracks[i]
            .audio
            .as_mut()
            .unwrap()
            .set_fades(change.fade_in, change.fade_out);
        self.playing = false;
        self.audio.stop();
        self.preview_end = None;
        self.status = format!(
            "Звук: вступление {:.3} с, затухание {:.3} с",
            change.fade_in, change.fade_out
        );
    }
    unsafe fn command_menu(&mut self, hwnd: HWND, items: &[(Action, &str)]) {
        let menu = CreatePopupMenu();
        for (i, (_, label)) in items.iter().enumerate() {
            AppendMenuW(menu, MF_STRING, i + 1, w(label).as_ptr());
        }
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        if choice > 0 {
            if let Some((action, _)) = items.get(choice as usize - 1) {
                self.action(hwnd, *action);
            }
        }
    }
    unsafe fn set_environment(&mut self, setting: vital_filmmaker::environment::Environment) {
        let setting = setting.clean();
        if setting == self.project.environment {
            return;
        }
        let old = self.project.environment;
        if let Some(g) = self.renderer.as_mut() {
            if let Err(e) = g.set_environment(setting) {
                let _ = g.set_environment(old);
                self.status = format!("Окружение: {e}");
                return;
            }
        }
        self.remember();
        self.project.environment = setting;
        self.viewport_dirty = true;
        self.inspector_dirty = true;
        self.status = format!(
            "Окружение: {} • оригинальные небеса, свет и туман",
            setting.clock()
        );
    }
    unsafe fn action(&mut self, hwnd: HWND, a: Action) {
        match a {
            Action::ProjectMenu => self.command_menu(
                hwnd,
                &[
                    (Action::New, "Новый проект"),
                    (Action::Open, "Открыть проект…"),
                    (Action::Save, "Сохранить"),
                    (Action::GameFolder, "Папка игры…"),
                ],
            ),
            Action::MediaMenu => self.command_menu(
                hwnd,
                &[
                    (Action::Add, "Добавить выбранный ресурс"),
                    (Action::ImportAudio, "Импорт аудио…"),
                    (Action::Load, "Загрузить выбранную карту"),
                ],
            ),
            Action::AnimationMenu => self.command_menu(
                hwnd,
                &[
                    (Action::BrowseClips, "Родные клипы актёра"),
                    (Action::PreviewClip, "Предпросмотр клипа / модели"),
                    (Action::ApplyClip, "Применить выбранный клип"),
                ],
            ),
            Action::ViewMenu => self.command_menu(
                hwnd,
                &[
                    (Action::Reset, "Кадрировать мир"),
                    (Action::FocusActor, "К выбранному объекту (F)"),
                    (Action::LightingToggle, "Игровой / нейтральный свет"),
                ],
            ),
            Action::TransformDetails => {
                self.inspector_details = !self.inspector_details;
                self.inspector_scroll = 0;
            }
            Action::EnvironmentSettings => {
                if let Err(e) = environment_dialog::open(hwnd, self.project.environment) {
                    self.status = e;
                }
            }
            Action::ImportAudio => self.import_audio(hwnd),
            Action::TimelineExpand => {
                self.timeline_large = !self.timeline_large;
                self.resize(hwnd);
            }
            Action::AudioFades => {
                self.project.ensure_track_ids();
                if let Some(t) = self
                    .tl_sel
                    .and_then(|s| s.track())
                    .and_then(|i| self.project.tracks.get(i))
                {
                    if let Some(clip) = &t.audio {
                        let span = (t.end - t.start).min((clip.duration - clip.source_in).max(0.));
                        if let Err(e) = audio_fades_dialog::open(
                            hwnd,
                            t.rig.uid,
                            &t.name,
                            span,
                            clip.fade_in,
                            clip.fade_out,
                        ) {
                            self.status = e;
                        }
                    }
                }
            }
            Action::AudioGain(delta) => {
                if let Some(i) = self.tl_sel.and_then(|s| s.track()) {
                    if self
                        .project
                        .tracks
                        .get(i)
                        .is_some_and(|t| t.audio.is_some())
                    {
                        self.remember();
                        let audio = self.project.tracks[i].audio.as_mut().unwrap();
                        audio.gain = (audio.gain + delta).clamp(0., 2.);
                    }
                }
            }
            Action::AudioMute => {
                if let Some(i) = self.tl_sel.and_then(|s| s.track()) {
                    if self
                        .project
                        .tracks
                        .get(i)
                        .is_some_and(|t| t.audio.is_some())
                    {
                        self.remember();
                        let audio = self.project.tracks[i].audio.as_mut().unwrap();
                        audio.gain = if audio.gain > 0. { 0. } else { 1. };
                    }
                }
            }

            Action::BonePanel => self.set_bone_panel(),
            Action::BoneDelta(rotation, axis, delta) => {
                if let Some((id, bone, name, mut edit)) = self.bone_edit() {
                    if rotation {
                        edit.rotation[axis] += delta
                    } else {
                        edit.translation[axis] += delta
                    }
                    self.write_bone(id, bone, &name, edit, true);
                }
            }
            Action::BoneKey => {
                if let Some((id, bone, name, edit)) = self.bone_edit() {
                    self.write_bone(id, bone, &name, edit, true);
                }
            }
            Action::BoneReset => {
                if let Some((id, bone, name, _)) = self.bone_edit() {
                    self.write_bone(id, bone, &name, Default::default(), true);
                }
            }
            Action::BoneRest => {
                if let Some(id) = self.actor {
                    self.remember();
                    let t = &mut self.project.tracks[id];
                    t.rig.rest = !t.rig.rest;
                    if let Some(g) = self.renderer.as_mut() {
                        g.set_rig(id, t.rig.clone());
                    }
                    self.pose_dirty = true;
                    self.status = if t.rig.rest {
                        "Нейтральная поза RF2 + свои ключи"
                    } else {
                        "Игровой клип + свои ключи"
                    }
                    .into();
                }
            }
            Action::BindObject => self.bind_object(hwnd),
            Action::AttachToHand => self.attach_to_hand(hwnd),
            Action::RestoreAttached => self.restore_attached(),
            Action::DetachObject => self.detach_object(),
            Action::ProjectTree => self.set_project_panel(true),
            Action::ResourceBrowser => self.set_project_panel(false),
            Action::Load => {
                if let Some(a) = self.sel.and_then(|i| self.catalog.assets.get(i)).cloned() {
                    self.load(a, true)
                }
            }
            Action::New => {
                audio_fades_dialog::close(hwnd);
                self.tl_history.clear();
                self.tl_view = TimelineView::default();
                self.tl_sel = None;
                self.project = Project::default();
                self.renderer = None;
                self.world_asset = None;
                self.actor = None;
                self.file = None;
                self.t = 0.;
                self.playing = false;
                self.status = "Новая пустая сцена".into();
                self.draw_view()
            }
            Action::Save => {
                if let Some(p) = Self::file_dialog(hwnd, true) {
                    match self.project.save(&p) {
                        Ok(()) => {
                            self.file = Some(p);
                            self.status = "Проект сохранён".into()
                        }
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            Action::Open => {
                if let Some(p) = Self::file_dialog(hwnd, false) {
                    match Project::load(&p) {
                        Ok(proj) => {
                            audio_fades_dialog::close(hwnd);
                            let id = proj
                                .tracks
                                .iter()
                                .find(|t| matches!(t.kind, Kind::Cell | Kind::Level))
                                .map(|t| t.key.clone());
                            self.project = proj;
                            self.file = Some(p);
                            self.t = 0.;
                            self.playing = false;
                            self.renderer = None;
                            self.world_asset = None;
                            if let Some(a) = id
                                .and_then(|id| self.catalog.assets.iter().find(|a| a.key == id))
                                .cloned()
                            {
                                self.load(a, false)
                            } else {
                                self.draw_view();
                                self.status = "Проект открыт. Карта не выбрана.".into()
                            }
                        }
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            Action::Key => {
                self.remember();
                if let Some(g) = &self.renderer {
                    self.project.key(g.camera.key(self.t));
                    self.tl_sel = self
                        .project
                        .camera
                        .iter()
                        .position(|k| (k.t - self.t).abs() < 0.0001)
                        .map(TLSelection::Camera);
                    self.select_actor(None);
                    self.status = format!("Ключ камеры • {:.2} с", self.t)
                }
            }
            Action::GameFolder => {
                if crate::startup::resolve(true).is_some() {
                    self.status =
                        "Папка игры сохранена. Новый путь применяется при следующем запуске."
                            .into();
                }
            }
            Action::TransformMode(rotate) => {
                self.rotate_gizmo = rotate;
                if let Some(g) = self.renderer.as_mut() {
                    g.rotate_gizmo = rotate;
                    self.viewport_dirty = true;
                }
            }
            Action::TimelineZoom(ratio) => {
                let visible = self.tl_view.visible(self.project.duration);
                let f = ((self.t - self.tl_view.offset) / visible).clamp(0., 1.);
                self.tl_view.zoom_at(ratio, f, self.project.duration);
            }
            Action::TimelineJump(forward) => self.jump_key(forward),
            Action::CameraTransition(mode) => {
                if let Some(TLSelection::Camera(i)) = self.tl_sel {
                    if i < self.project.camera.len() {
                        self.remember();
                        self.project.camera[i].interpolation = mode;
                        self.status = format!("Переход от ключа: {}", mode.label());
                        self.apply_time();
                    }
                }
            }
            Action::DeleteKey => {
                self.remember();
                let t = self.t;
                self.project.camera.retain(|k| (k.t - t).abs() > 0.05);
                self.status = "Ключ в текущем времени удалён".into()
            }
            Action::Play => {
                self.preview_end = None;
                if self.project.camera.len() < 2
                    && !self.project.tracks.iter().any(|t| {
                        t.animation.is_some()
                            || t.actor_keys.len() > 1
                            || !t.rig.channels.is_empty()
                            || t.audio.is_some()
                            || t.kind == Kind::Particle
                    })
                {
                    self.status = "Для движения камеры поставьте минимум два ключа.".into()
                } else {
                    self.playing = !self.playing;
                    if self.t >= self.project.duration {
                        self.t = 0.
                    }
                    self.last = Instant::now();
                }
            }
            Action::Reset => {
                if let Some(a) = self.world_asset.clone() {
                    self.load(a, false)
                }
            }
            Action::DurationSettings => {
                if let Err(e) = duration_dialog::open(hwnd, self.project.duration) {
                    self.status = e;
                }
            }
            Action::ExportMovie => self.begin_movie(hwnd),
            Action::SplitTimeline => self.split_timeline(),
            Action::DeleteTimeline => self.delete_timeline(),
            Action::UndoTimeline => self.undo_timeline(),
            Action::LightingToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.use_game_light = !g.use_game_light;
                    let _ = g.draw();
                    self.status = if g.use_game_light {
                        "Игровая LightGrid (оригинальные образцы света)".into()
                    } else {
                        "Рабочий нейтральный свет (только предпросмотр объектов)".into()
                    };
                }
            }
            Action::BrowseClips => self.browse_clips(),
            Action::ApplyClip => {
                if let Some(a) = self
                    .sel
                    .and_then(|i| self.catalog.assets.get(i))
                    .filter(|a| a.kind == Kind::Animation)
                    .cloned()
                {
                    self.add_scene_resource(a)
                } else {
                    self.browse_clips()
                }
            }
            Action::PreviewClip => self.preview_clip(hwnd),
            Action::Add => {
                if let Some(a) = self.sel.and_then(|i| self.catalog.assets.get(i)).cloned() {
                    self.add_scene_resource(a);
                }
            }
            a @ (Action::Move(..)
            | Action::Rotate(..)
            | Action::Scale(..)
            | Action::FocusActor
            | Action::DeleteActor
            | Action::KeyActor) => self.edit_actor(a),
        }
        self.sync_tree();
        InvalidateRect(hwnd, null(), 0);
    }
    fn remember(&mut self) {
        self.push_history(TLSnapshot::take(&self.project));
    }
    fn push_history(&mut self, s: TLSnapshot) {
        self.tl_history.push(s);
        if self.tl_history.len() > 24 {
            self.tl_history.remove(0);
        }
    }
    fn time_rect(&self) -> (i32, i32, i32, i32, i32) {
        let l = layout(self.width, self.height, self.timeline_large);
        let left = l.timeline.left + 156;
        let right = l.timeline.right - 12;
        let y = l.timeline.top + 76;
        let camera = y + 23;
        let first = camera + 26;
        (left, right, y, camera, first)
    }
    fn rows_visible(&self) -> usize {
        let l = layout(self.width, self.height, self.timeline_large);
        let (_, _, _, _, first) = self.time_rect();
        ((l.timeline.bottom - first - 28) / 34).max(1) as usize
    }
    fn scroll_rect(&self) -> (RECT, RECT) {
        let l = layout(self.width, self.height, self.timeline_large);
        let (x, right, _, _, _) = self.time_rect();
        let bar = r(x, l.timeline.bottom - 23, (right - x).max(1), 19);
        let (p, w) = self
            .tl_view
            .thumb((right - x).max(1) as f32, self.project.duration);
        (
            bar,
            r(x + p.round() as i32, bar.top + 3, w.round() as i32, 13),
        )
    }
    fn show_playhead(&mut self) {
        let v = self.tl_view.visible(self.project.duration);
        if self.t < self.tl_view.offset {
            self.tl_view.offset = self.t;
        } else if self.t > self.tl_view.offset + v {
            self.tl_view.offset = self.t - v;
        }
        self.tl_view.offset = self
            .tl_view
            .offset
            .clamp(0., (self.project.duration - v).max(0.));
    }
    unsafe fn seek(&mut self, t: f32) {
        self.t = t.clamp(0., self.project.duration);
        self.playing = false;
        self.audio.stop();
        self.preview_end = None;
        self.show_playhead();
        self.seek_dirty = true;
    }
    unsafe fn jump_key(&mut self, forward: bool) {
        let mut keys: Vec<f32> = self.project.camera.iter().map(|k| k.t).collect();
        if let Some(track) = self.actor.and_then(|i| self.project.tracks.get(i)) {
            keys.extend(track.actor_keys.iter().map(|k| k.t));
            keys.extend(
                track
                    .rig
                    .channels
                    .iter()
                    .flat_map(|c| c.keys.iter().map(|k| k.t)),
            );
            keys.extend(track.segments.iter().flat_map(|s| [s.start, s.end]));
        }
        let t = if forward {
            keys.into_iter()
                .filter(|t| *t > self.t + 0.001)
                .min_by(f32::total_cmp)
                .unwrap_or(self.project.duration)
        } else {
            keys.into_iter()
                .filter(|t| *t < self.t - 0.001)
                .max_by(f32::total_cmp)
                .unwrap_or(0.)
        };
        self.seek(t);
    }
    fn time_at(&self, x: i32) -> f32 {
        let (left, right, _, _, _) = self.time_rect();
        self.tl_view.at(
            x as f32,
            left as f32,
            (right - left) as f32,
            self.project.duration,
        )
    }
    fn time_x(&self, t: f32) -> i32 {
        let (left, right, _, _, _) = self.time_rect();
        self.tl_view
            .x(t, left as f32, (right - left) as f32, self.project.duration)
            .round() as i32
    }
    fn hit_timeline(&self, x: i32, y: i32) -> Option<(TLSelection, TLMode)> {
        let (left, right, _, cam, first) = self.time_rect();
        if x < left
            || x > right
            || y >= layout(self.width, self.height, self.timeline_large)
                .timeline
                .bottom
                - 26
        {
            return None;
        }
        if y >= cam && y < first {
            for (i, k) in self.project.camera.iter().enumerate() {
                if (self.time_x(k.t) - x).abs() <= 8 {
                    return Some((TLSelection::Camera(i), TLMode::Move));
                }
            }
            return None;
        }
        if y < first {
            return None;
        }
        let row = ((y - first) / 34) as usize;
        if row >= self.rows_visible() {
            return None;
        }
        let row_data = self
            .timeline_rows()
            .get(row + self.tl_view.scroll)
            .copied()?;
        let yy = first + row as i32 * 34;
        let i = match row_data {
            TimelineRow::Group(_) => return None,
            TimelineRow::Bone(i, c) => {
                let ch = self.project.tracks.get(i)?.rig.channels.get(c)?;
                for (j, k) in ch.keys.iter().enumerate() {
                    if (self.time_x(k.t) - x).abs() <= 8 {
                        return Some((TLSelection::BoneKey(i, c, j), TLMode::Move));
                    }
                }
                return None;
            }
            TimelineRow::Track(i) => i,
        };
        let t = self.project.tracks.get(i)?;
        let mode = |a: i32, b: i32| {
            if b - a >= 14 && x - a <= 6 {
                TLMode::TrimIn
            } else if b - a >= 14 && b - x <= 6 {
                TLMode::TrimOut
            } else {
                TLMode::Move
            }
        };
        if y < yy + 13 {
            for (c, ch) in t.rig.channels.iter().enumerate() {
                if self.bone_panel && self.bone_selected != Some(ch.bone) {
                    continue;
                }
                for (j, k) in ch.keys.iter().enumerate() {
                    if (self.time_x(k.t) - x).abs() <= 7 && y >= yy + 6 {
                        return Some((TLSelection::BoneKey(i, c, j), TLMode::Move));
                    }
                }
            }
            for (j, k) in t.actor_keys.iter().enumerate() {
                if (self.time_x(k.t) - x).abs() <= 7 {
                    return Some((TLSelection::ActorKey(i, j), TLMode::Move));
                }
            }
        } else {
            for (j, s) in t.segments.iter().enumerate().rev() {
                if s.end < t.start || s.start > t.end {
                    continue;
                }
                let a = self.time_x(s.start.max(t.start));
                let b = self.time_x(s.end.min(t.end)).max(a + 3);
                if x >= a - 2 && x <= b + 2 {
                    return Some((TLSelection::Clip(i, j), mode(a, b)));
                }
            }
        }
        if matches!(t.kind, Kind::Cell | Kind::Level) {
            return None;
        }
        let a = self.time_x(t.start);
        let b = self.time_x(t.end);
        if x >= a - 2 && x <= b + 2 {
            return Some((TLSelection::Track(i), mode(a, b)));
        }
        None
    }
    unsafe fn begin_timeline(&mut self, hwnd: HWND, x: i32, y: i32) {
        let (left, right, ruler, _, first) = self.time_rect();
        self.playing = false;
        self.preview_end = None;
        SetFocus(hwnd);
        let (bar, thumb) = self.scroll_rect();
        if hit(bar, x, y) {
            if !hit(thumb, x, y) {
                self.tl_view.move_thumb(
                    (x - bar.left - (thumb.right - thumb.left) / 2) as f32,
                    (bar.right - bar.left) as f32,
                    self.project.duration,
                );
            }
            self.timeline_pan = Some((
                x,
                self.tl_view
                    .thumb((bar.right - bar.left) as f32, self.project.duration)
                    .0,
                true,
            ));
            SetCapture(hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if let Some(TimelineRow::Group(group)) = self.timeline_row_at(y) {
            self.timeline_open[group] = !self.timeline_open[group];
            self.tl_view.scroll = self.tl_view.scroll.min(
                self.timeline_rows()
                    .len()
                    .saturating_sub(self.rows_visible()),
            );
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if let Some((sel, mut mode)) = self.hit_timeline(x, y) {
            if matches!(sel, TLSelection::Clip(..))
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0
            {
                mode = match mode {
                    TLMode::TrimIn => TLMode::StretchIn,
                    TLMode::TrimOut => TLMode::StretchOut,
                    m => m,
                };
            }
            self.tl_sel = Some(sel);
            if let TLSelection::BoneKey(i, c, j) = sel {
                let b = self.project.tracks[i].rig.channels[c].bone;
                let at = self.project.tracks[i].rig.channels[c].keys[j].t;
                self.select_actor(Some(i));
                if !self.bone_panel {
                    self.set_bone_panel();
                }
                self.select_bone(b);
                self.t = at;
                self.apply_time();
            } else if let Some(i) = sel.track() {
                self.select_actor(Some(i));
            } else if let TLSelection::Camera(i) = sel {
                self.select_actor(None);
                self.t = self.project.camera[i].t;
                self.apply_time();
            }
            self.tl_drag = Some(TLDrag::new(&self.project, sel, mode, self.time_at(x)));
            SetCapture(hwnd);
            self.status = match mode {
                TLMode::Move => "Перемещение • зафиксируйте отпусканием мыши",
                TLMode::TrimIn => "Левый край • исходное время сдвигается",
                TLMode::TrimOut => "Правый край • продление повторяет исходный клип",
                TLMode::StretchIn | TLMode::StretchOut => {
                    "Shift: изменение скорости клипа без повтора"
                }
            }
            .into();
        } else if x < left && y >= first {
            if let Some(row) = self.timeline_row_at(y) {
                match row {
                    TimelineRow::Track(i) => {
                        self.tl_sel = Some(TLSelection::Track(i));
                        self.select_actor(Some(i));
                    }
                    TimelineRow::Bone(i, c) => {
                        let b = self.project.tracks[i].rig.channels[c].bone;
                        self.select_actor(Some(i));
                        self.select_bone(b);
                    }
                    _ => {}
                }
            }
        } else if x >= left && x <= right && y >= ruler {
            self.tl_sel = None;
            self.scrub = true;
            SetCapture(hwnd);
            self.timeline_point(hwnd, x);
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn drag_timeline(&mut self, hwnd: HWND, x: i32) {
        let t = self.time_at(x);
        if let Some(d) = self.tl_drag.as_mut() {
            d.apply(&mut self.project, t);
            InvalidateRect(hwnd, null(), 0);
        }
    }
    unsafe fn finish_timeline(&mut self, hwnd: HWND) {
        if let Some(d) = self.tl_drag.take() {
            let changed = d.changed;
            let before = d.before.clone();
            let sel = d.finish(&mut self.project);
            self.tl_sel = Some(sel);
            if changed {
                self.push_history(before);
                if let Some(i) = sel.track() {
                    self.sync_timeline_track(i);
                }
                self.status = "Монтаж изменён • Ctrl+Z отменяет".into();
                self.apply_time();
            }
            ReleaseCapture();
            InvalidateRect(hwnd, null(), 0);
        }
    }
    unsafe fn sync_timeline_track(&mut self, i: usize) {
        if let (Some(t), Some(g)) = (self.project.tracks.get(i), self.renderer.as_mut()) {
            g.sync_track(i, t);
        }
    }
    unsafe fn delete_timeline(&mut self) {
        let Some(sel) = self.tl_sel else {
            self.status = "Выделите клип, ключ или дорожку.".into();
            return;
        };
        let before = TLSnapshot::take(&self.project);
        if timeline::delete(&mut self.project, sel) {
            self.push_history(before);
            if let TLSelection::Track(i) = sel {
                if let Some(g) = self.renderer.as_mut() {
                    g.delete_actor(i);
                    for (j, t) in self.project.tracks.iter().enumerate() {
                        g.sync_track(j, t);
                    }
                }
                self.actor = None;
            } else if let Some(i) = sel.track() {
                self.sync_timeline_track(i);
            }
            self.tl_sel = None;
            self.apply_time();
            self.sync_tree();
            self.status = "Удалено • Ctrl+Z отменяет".into();
        } else {
            self.status = "Элемент не найден или карта закреплена.".into();
        }
    }
    unsafe fn split_timeline(&mut self) {
        let Some(sel) = self.tl_sel.or(self.actor.map(TLSelection::Track)) else {
            self.status = "Выделите клип и установите курсор внутри.".into();
            return;
        };
        let before = TLSnapshot::take(&self.project);
        if let Some(next) = timeline::split(&mut self.project, sel, self.t) {
            self.push_history(before);
            self.tl_sel = Some(next);
            if let Some(i) = next.track() {
                self.sync_timeline_track(i);
            }
            self.apply_time();
            self.status = "Клип разрезан без изменения исходной анимации".into();
        } else {
            self.status = "Курсор должен находиться внутри выбранного клипа.".into();
        }
    }
    unsafe fn undo_timeline(&mut self) {
        if let Some(s) = self.tl_history.pop() {
            s.restore(&mut self.project);
            if let Some(g) = self.renderer.as_mut() {
                if g.environment != self.project.environment {
                    let _ = g.set_environment(self.project.environment);
                }
            }
            self.tl_sel = None;
            self.actor = None;
            if let Some(g) = self.renderer.as_mut() {
                g.clear_actors();
            }
            self.restore_actors();
            self.apply_time();
            self.sync_tree();
            self.status = "Монтажное действие отменено".into();
        } else {
            self.status = "Нет действий для отмены".into();
        }
    }
    unsafe fn timeline_point(&mut self, hwnd: HWND, x: i32) {
        self.seek(self.time_at(x));
        let l = layout(self.width, self.height, self.timeline_large);
        InvalidateRect(hwnd, &l.timeline, 0);
    }
    unsafe fn paint_timeline(&self, dc: HDC) {
        let l = layout(self.width, self.height, self.timeline_large);
        let (x, right, y, cam, first) = self.time_rect();
        let tw = right - x;
        let visible = self.tl_view.visible(self.project.duration);
        fill(dc, r(x, y, tw, l.timeline.bottom - y - 26), LIST_BG);
        let state = SaveDC(dc);
        IntersectClipRect(dc, x, y, right, l.timeline.bottom - 26);
        let step = [
            0.1, 0.2, 0.5, 1., 2., 3., 5., 10., 20., 30., 60., 120., 300., 600.,
        ]
        .into_iter()
        .find(|s| *s >= visible / 12.)
        .unwrap_or(600.);
        let mut t = (self.tl_view.offset / step).floor() * step;
        while t <= self.tl_view.offset + visible + step {
            let p = self.time_x(t);
            fill(dc, r(p, y + 20, 1, l.timeline.bottom - y - 24), LINE);
            txt(
                dc,
                self.small,
                SOFT,
                p + 3,
                y,
                &if step < 1. {
                    format!("{t:.1}")
                } else {
                    format!("{t:.0}")
                },
            );
            t += step;
        }
        fill(dc, r(x, cam, tw, 23), rgb(51, 48, 76));
        for pair in self.project.camera.windows(2) {
            let a = self.time_x(pair[0].t).max(x);
            let b = self.time_x(pair[1].t).min(x + tw);
            if b > a {
                let col = match pair[0].interpolation {
                    CameraInterpolation::Smooth => 0x4e6f4a,
                    CameraInterpolation::Ease => 0x775c3c,
                    CameraInterpolation::Linear => 0x745d50,
                    CameraInterpolation::Cut => 0x4e3a73,
                };
                fill(dc, r(a, cam + 2, b - a, 19), col);
                if b - a > 90 {
                    txt(
                        dc,
                        self.small,
                        FG,
                        a + 7,
                        cam + 4,
                        pair[0].interpolation.label(),
                    );
                }
            }
        }
        for (i, k) in self.project.camera.iter().enumerate() {
            let p = self.time_x(k.t);
            fill(
                dc,
                r(p - 4, cam + 4, 9, 15),
                if self.tl_sel == Some(TLSelection::Camera(i)) {
                    GOLD
                } else {
                    ACC
                },
            );
        }
        let rows = self.timeline_rows();
        for (row, item) in rows
            .iter()
            .skip(self.tl_view.scroll)
            .take(self.rows_visible())
            .enumerate()
        {
            let yy = first + row as i32 * 34;
            let i = match *item {
                TimelineRow::Group(group) => {
                    fill(dc, r(x, yy + 1, tw, 31), rgb(33, 45, 58));
                    txt(dc, self.small, SOFT, x + 8, yy + 9, TRACK_GROUPS[group]);
                    continue;
                }
                TimelineRow::Bone(i, c) => {
                    let t = &self.project.tracks[i];
                    let ch = &t.rig.channels[c];
                    let a = self.time_x(t.start);
                    let b = self.time_x(t.end).max(a + 1);
                    fill(dc, r(a, yy + 1, b - a, 31), rgb(60, 47, 82));
                    for (j, k) in ch.keys.iter().enumerate() {
                        let p = self.time_x(k.t);
                        fill(
                            dc,
                            r(p - 4, yy + 10, 9, 13),
                            if self.tl_sel == Some(TLSelection::BoneKey(i, c, j)) {
                                GOLD
                            } else {
                                rgb(221, 156, 244)
                            },
                        );
                    }
                    continue;
                }
                TimelineRow::Track(i) => i,
            };
            let t = &self.project.tracks[i];
            let a = self.time_x(t.start);
            let b = self.time_x(t.end).max(a + 1);
            let active = matches!(self.tl_sel,Some(TLSelection::Track(j)) if j==i);
            let base = if active {
                rgb(47, 103, 103)
            } else if t.kind == Kind::Particle {
                rgb(111, 65, 112)
            } else if t.audio.is_some() {
                rgb(57, 111, 93)
            } else if matches!(t.kind, Kind::Level | Kind::Cell) {
                rgb(44, 79, 80)
            } else {
                rgb(51, 60, 79)
            };
            fill(dc, r(a, yy + 1, b - a, 31), base);
            if t.actor.is_some() {
                fill(
                    dc,
                    r(a, yy + 1, b - a, 10),
                    if active {
                        rgb(75, 164, 145)
                    } else {
                        rgb(53, 115, 108)
                    },
                );
                fill(dc, r(a, yy + 1, 3, 10), SOFT);
                fill(dc, r(b - 3, yy + 1, 3, 10), SOFT);
            } else {
                clipped(
                    dc,
                    self.small,
                    FG,
                    r(a + 4, yy + 3, (b - a - 8).max(1), 26),
                    &t.name,
                );
            }
            if let Some(clip) = &t.audio {
                let end = t
                    .end
                    .min(t.start + (clip.duration - clip.source_in).max(0.));
                let span = (end - t.start).max(0.);
                let sum = clip.fade_in.max(0.) + clip.fade_out.max(0.);
                let k = if sum > span && sum > 0. {
                    span / sum
                } else {
                    1.
                };
                let fi = clip.fade_in.max(0.) * k;
                let fo = clip.fade_out.max(0.) * k;
                let pen = CreatePen(PS_SOLID, 2, ACC);
                let previous = SelectObject(dc, pen as HGDIOBJ);
                if fi > 0. {
                    MoveToEx(dc, a, yy + 29, null_mut());
                    LineTo(dc, self.time_x(t.start + fi), yy + 4);
                }
                if fo > 0. {
                    MoveToEx(dc, self.time_x(end - fo), yy + 4, null_mut());
                    LineTo(dc, self.time_x(end), yy + 29);
                }
                SelectObject(dc, previous);
                DeleteObject(pen as HGDIOBJ);
            }
            for (j, seg) in t.segments.iter().enumerate() {
                if seg.end < t.start || seg.start > t.end {
                    continue;
                }
                let sx = self.time_x(seg.start.max(t.start));
                let ex = self.time_x(seg.end.min(t.end)).max(sx + 4);
                let picked = self.tl_sel == Some(TLSelection::Clip(i, j));
                fill(
                    dc,
                    r(sx, yy + 13, ex - sx, 18),
                    if picked {
                        rgb(76, 174, 208)
                    } else {
                        rgb(55, 109, 155)
                    },
                );
                fill(
                    dc,
                    r(sx, yy + 13, 3, 18),
                    if picked { FG } else { 0xb9a797 },
                );
                fill(
                    dc,
                    r(ex - 3, yy + 13, 3, 18),
                    if picked { FG } else { 0xb9a797 },
                );
                clipped(
                    dc,
                    self.small,
                    if picked { 0x17120f } else { FG },
                    r(sx + 5, yy + 13, (ex - sx - 10).max(1), 18),
                    &format!(
                        "#{}{}{}",
                        seg.clip.clip_id,
                        if seg.repeat { " ↻" } else { "" },
                        if (seg.rate - 1.).abs() > 0.001 {
                            format!(" {:.2}×", seg.rate)
                        } else {
                            String::new()
                        }
                    ),
                );
            }
            for (c, ch) in t.rig.channels.iter().enumerate() {
                if self.bone_panel && self.bone_selected != Some(ch.bone) {
                    continue;
                }
                for (j, k) in ch.keys.iter().enumerate() {
                    let p = self.time_x(k.t);
                    fill(
                        dc,
                        r(p - 3, yy + 7, 7, 6),
                        if self.tl_sel == Some(TLSelection::BoneKey(i, c, j)) {
                            GOLD
                        } else {
                            rgb(221, 156, 244)
                        },
                    );
                }
            }
            for (j, k) in t.actor_keys.iter().enumerate() {
                let p = self.time_x(k.t);
                fill(
                    dc,
                    r(p - 4, yy + 1, 8, 11),
                    if self.tl_sel == Some(TLSelection::ActorKey(i, j)) {
                        GOLD
                    } else {
                        ACC
                    },
                );
            }
        }
        let p = self.time_x(self.t);
        fill(dc, r(p, y, 2, l.timeline.bottom - y - 26), GOLD);
        RestoreDC(dc, state);
        let (bar, thumb) = self.scroll_rect();
        rounded(dc, bar, LIST_BG, LINE, 8);
        rounded(dc, thumb, rgb(78, 109, 132), rgb(93, 126, 150), 8);
        let marker = bar.left
            + ((self.t / self.project.duration).clamp(0., 1.) * (bar.right - bar.left) as f32)
                as i32;
        fill(
            dc,
            r(
                marker.clamp(bar.left, bar.right - 2),
                bar.top,
                2,
                bar.bottom - bar.top,
            ),
            GOLD,
        );

        txt(dc, self.regular, FG, l.timeline.left + 8, cam + 3, "Камера");
        for (row, item) in rows
            .iter()
            .skip(self.tl_view.scroll)
            .take(self.rows_visible())
            .enumerate()
        {
            let yy = first + row as i32 * 34;
            let (i, label) = match *item {
                TimelineRow::Group(g) => {
                    fill(dc, r(l.timeline.left + 4, yy + 1, 147, 31), CARD);
                    let label = format!(
                        "{} {}",
                        if self.timeline_open[g] { "▾" } else { "▸" },
                        TRACK_GROUPS[g]
                    );
                    clipped(
                        dc,
                        self.bold,
                        ACC,
                        r(l.timeline.left + 8, yy + 2, 141, 27),
                        &label,
                    );
                    continue;
                }
                TimelineRow::Bone(i, c) => (
                    i,
                    format!("  ◆ {}", self.project.tracks[i].rig.channels[c].name),
                ),
                TimelineRow::Track(i) => (i, self.project.tracks[i].name.clone()),
            };
            let active = self.tl_sel.and_then(|s| s.track()) == Some(i);
            if active {
                fill(dc, r(l.timeline.left + 4, yy, 147, 32), CARD);
            }
            clipped(
                dc,
                self.regular,
                if active { ACC } else { SOFT },
                r(l.timeline.left + 8, yy + 2, 141, 27),
                &label,
            );
        }
        clipped(
            dc,
            self.small,
            SOFT,
            r(
                l.timeline.left + 235,
                l.timeline.top + 4,
                (l.timeline.right - l.timeline.left - 646).max(0),
                25,
            ),
            &format!(
                "Перемещение: мышь • края: обрезка • Del • Ctrl+K • Ctrl+Z • Ctrl+колесо {:.1}×",
                self.tl_view.zoom
            ),
        );
    }
    fn inspector_audio(&self) -> bool {
        !self.bone_panel
            && self
                .tl_sel
                .and_then(|s| s.track())
                .and_then(|i| self.project.tracks.get(i))
                .is_some_and(|t| t.audio.is_some())
    }
    fn inspector_camera(&self) -> bool {
        !self.bone_panel
            && matches!(self.tl_sel, Some(TLSelection::Camera(i)) if self.project.camera.get(i).is_some())
    }
    fn inspector_actor(&self) -> bool {
        !self.bone_panel
            && !self.inspector_audio()
            && !self.inspector_camera()
            && self
                .actor
                .and_then(|i| self.project.tracks.get(i))
                .is_some_and(|t| t.actor.is_some())
    }
    fn inspector_height(&self) -> i32 {
        if self.bone_panel {
            if self.bone_edit().is_some() {
                350
            } else {
                78
            }
        } else if self.inspector_audio() {
            267
        } else if self.inspector_camera() {
            226
        } else if self.inspector_actor() {
            if self
                .actor
                .and_then(|i| self.project.tracks.get(i))
                .is_some_and(|t| t.rig.binding.is_some())
            {
                if self.inspector_details {
                    502
                } else {
                    394
                }
            } else if self.actor.is_some_and(|i| {
                !self.character_track(i)
                    && self
                        .project
                        .tracks
                        .get(i)
                        .is_some_and(|t| matches!(t.kind, Kind::Sid | Kind::Model))
            }) {
                if self.inspector_details {
                    472
                } else {
                    364
                }
            } else {
                if self.inspector_details {
                    416
                } else {
                    302
                }
            }
        } else if self.renderer.is_some() {
            575
        } else {
            240
        }
    }
    fn inspector_max_scroll(&self, right: RECT) -> i32 {
        (self.inspector_height() - (right.bottom - right.top - 6)).max(0)
    }
    fn inspector_offset(&self, right: RECT) -> i32 {
        self.inspector_scroll
            .clamp(0, self.inspector_max_scroll(right))
    }
    // Painting, hover and clicking share these exact rectangles.
    fn ui_layout(&self) -> Layout {
        let mut l = layout(self.width, self.height, self.timeline_large);
        let offset = self.inspector_offset(l.right);
        let controls = l.buttons.split_off(l.inspector_start);
        for (mut b, act, label) in controls {
            if !self.button_visible(act, b) {
                continue;
            }
            if self.inspector_actor() && !self.inspector_details {
                let top = match act {
                    Action::Move(..) | Action::Rotate(..) | Action::Scale(..) => continue,
                    Action::FocusActor | Action::DeleteActor => Some(190),
                    Action::KeyActor | Action::BrowseClips => Some(215),
                    Action::AttachToHand | Action::DetachObject => Some(328),
                    Action::RestoreAttached => Some(358),
                    _ => None,
                };
                if let Some(top) = top {
                    let height = b.bottom - b.top;
                    b.top = l.right.top + top;
                    b.bottom = b.top + height;
                }
            }
            b.top -= offset;
            b.bottom -= offset;
            if b.top >= l.right.top + 36 && b.bottom <= l.right.bottom - 5 {
                l.buttons.push((b, act, label));
            }
        }
        l
    }
    fn button_visible(&self, act: Action, a: RECT) -> bool {
        if matches!(act, Action::AttachToHand) {
            return self.inspector_actor()
                && self.actor.is_some_and(|id| {
                    !self.character_track(id)
                        && self.project.tracks.get(id).is_some_and(|t| {
                            matches!(t.kind, Kind::Sid | Kind::Model) && t.rig.binding.is_none()
                        })
                });
        }
        if matches!(act, Action::RestoreAttached) {
            return self.inspector_actor()
                && self
                    .actor
                    .and_then(|id| self.project.tracks.get(id))
                    .is_some_and(|t| t.rig.binding.is_some());
        }

        if matches!(
            act,
            Action::AudioGain(..) | Action::AudioMute | Action::AudioFades
        ) {
            return !self.bone_panel
                && self
                    .tl_sel
                    .and_then(|s| s.track())
                    .and_then(|i| self.project.tracks.get(i))
                    .is_some_and(|t| t.audio.is_some());
        }

        let bones = matches!(
            act,
            Action::BoneDelta(..)
                | Action::BoneKey
                | Action::BoneReset
                | Action::BoneRest
                | Action::BindObject
        );
        if bones {
            return self.bone_panel && self.actor.is_some() && self.bone_selected.is_some();
        }
        if matches!(act, Action::DetachObject) {
            return self.inspector_actor()
                && self
                    .actor
                    .and_then(|i| self.project.tracks.get(i))
                    .is_some_and(|t| t.rig.binding.is_some());
        }
        if matches!(act, Action::TransformDetails) {
            return self.inspector_actor();
        }
        let transform = matches!(
            act,
            Action::Move(..)
                | Action::Rotate(..)
                | Action::Scale(..)
                | Action::TransformMode(_)
                | Action::FocusActor
                | Action::DeleteActor
                | Action::KeyActor
        ) || (matches!(act, Action::BrowseClips) && a.top > 90);
        if transform {
            return self.inspector_actor();
        }
        if matches!(act, Action::CameraTransition(_)) {
            return self.inspector_camera();
        }
        true
    }
    unsafe fn paint(&self, dc: HDC) {
        let l = self.ui_layout();
        fill(dc, r(0, 0, self.width, self.height), BG);
        fill(dc, r(0, 0, self.width, 90), HEADER);
        fill(dc, r(0, 89, self.width, 1), LINE);
        if !self.icon.is_null() {
            DrawIconEx(dc, 10, 5, self.icon, 38, 38, 0, null_mut(), DI_NORMAL);
        }
        txt(dc, self.brand, FG, 57, 3, "VITAL");
        txt(dc, self.brand, ACC, 130, 3, "FILMMAKER");
        txt(
            dc,
            self.small,
            SOFT,
            58,
            29,
            "CINEMATIC WORKSPACE  /  XENUS",
        );
        if self.width > 1050 {
            rounded(
                dc,
                r(self.width - 242, 9, 230, 30),
                rgb(27, 42, 55),
                LINE,
                13,
            );
            fill(dc, r(self.width - 229, 20, 7, 7), ACC);
            txt(
                dc,
                self.small,
                FG,
                self.width - 214,
                17,
                "NATIVE GPU  •  ORIGINAL ASSETS",
            );
        }
        for a in [l.left, l.view, l.right, l.timeline] {
            rounded(dc, a, PANEL, LINE, 13);
        }
        fill(
            dc,
            r(
                l.view.left + 2,
                l.view.top + 35,
                l.view.right - l.view.left - 4,
                2,
            ),
            LINE,
        );
        fill(
            dc,
            r(
                l.right.left + 8,
                l.right.top + 33,
                l.right.right - l.right.left - 16,
                1,
            ),
            LINE,
        );
        let cam_sel = match self.tl_sel {
            Some(TLSelection::Camera(i)) => self.project.camera.get(i),
            _ => None,
        };
        for (i, (a, act, s)) in l.buttons.iter().enumerate() {
            if !self.button_visible(*act, *a) {
                continue;
            }
            if matches!(act, Action::TransformMode(_)) && self.actor.is_none() {
                continue;
            }
            if matches!(act, Action::CameraTransition(_)) && cam_sel.is_none() {
                continue;
            }
            if matches!(act, Action::BrowseClips) && a.top > 80 && self.actor.is_none() {
                continue;
            }
            if matches!(
                act,
                Action::Move(..)
                    | Action::Rotate(..)
                    | Action::Scale(..)
                    | Action::FocusActor
                    | Action::DeleteActor
                    | Action::KeyActor
            ) && self.actor.is_none()
            {
                continue;
            }
            let active = (matches!(act, Action::ProjectTree) && self.project_panel)
                || (matches!(act, Action::ResourceBrowser)
                    && !self.project_panel
                    && !self.bone_panel)
                || (matches!(act, Action::BonePanel) && self.bone_panel)
                || matches!(act,Action::CameraTransition(mode) if cam_sel.is_some_and(|k|k.interpolation==*mode))
                || matches!(act,Action::TransformMode(mode) if self.rotate_gizmo==*mode);
            let primary = matches!(act, Action::Load | Action::Key);
            let hot = self.hovered == Some(i);
            let (bg, line, fg) = if primary {
                (if hot { rgb(153, 249, 230) } else { ACC }, ACC, INK)
            } else if active {
                (SELECTED, ACC, ACC)
            } else if hot {
                (HOVER, rgb(80, 113, 139), FG)
            } else {
                (CARD, LINE, FG)
            };
            rounded(dc, *a, bg, line, 8);
            let label = if matches!(act, Action::Play) {
                if self.playing {
                    "Ⅱ Пауза"
                } else {
                    "▶ Пуск"
                }
            } else if matches!(act, Action::TransformDetails) && self.inspector_details {
                "Точные настройки ▴"
            } else if matches!(act, Action::ExportMovie) && self.export.is_some() {
                "Отмена MP4"
            } else {
                *s
            };
            centered(dc, self.regular, fg, *a, label);
        }
        txt(
            dc,
            self.small,
            SOFT,
            l.left.left + 8,
            l.left.bottom - 24,
            &if self.bone_panel {
                format!("{} костей • F / 2×: к кости", self.bone_rows.len())
            } else if self.project_panel {
                format!(
                    "{} объектов · 2× к объекту",
                    self.project
                        .tracks
                        .iter()
                        .filter(|t| t.actor.is_some())
                        .count()
                )
            } else {
                format!(
                    "{} / {} ресурсов",
                    self.filtered.len(),
                    self.catalog.assets.len()
                )
            },
        );
        fill(dc, r(l.view.left + 10, l.view.top + 13, 7, 7), ACC);
        txt(
            dc,
            self.bold,
            FG,
            l.view.left + 24,
            l.view.top + 8,
            if self.playing && self.preview_end.is_none() {
                "Камера монтажа"
            } else {
                "Свободная камера"
            },
        );
        if l.view.right - l.view.left > 320 {
            let tag = format!(
                "{:.1} м/с • {}",
                self.camera_speed,
                if self.rotate_gizmo { "ROTATE" } else { "MOVE" }
            );
            rounded(
                dc,
                r(l.view.right - 151, l.view.top + 5, 141, 25),
                LIST_BG,
                LINE,
                8,
            );
            centered(
                dc,
                self.small,
                ACC,
                r(l.view.right - 151, l.view.top + 5, 141, 25),
                &tag,
            );
        }
        if l.view.right - l.view.left > 560 {
            let at = self.project.environment;
            clipped(
                dc,
                self.small,
                SOFT,
                r(
                    l.view.left + 196,
                    l.view.top + 5,
                    (l.view.right - l.view.left - 360).max(0),
                    25,
                ),
                &format!(
                    "{}  •  {}",
                    at.clock(),
                    if let Some(s) = at.sky {
                        format!("Sky{s:02}")
                    } else {
                        "Небо авто".into()
                    }
                ),
            );
        }
        txt(
            dc,
            self.small,
            SOFT,
            l.view.left + 9,
            l.view.bottom - 19,
            "ПКМ + WASD/QE: полёт • Shift/Ctrl: скорость • Alt+ЛКМ: орбита • СКМ: панорама • F: к объекту",
        );
        txt(
            dc,
            self.bold,
            FG,
            l.right.left + 8,
            l.right.top + 8,
            "Сцена / свойства",
        );
        let origin = l.right.top - self.inspector_offset(l.right);
        let mut y = origin + 39;
        let saved = SaveDC(dc);
        IntersectClipRect(
            dc,
            l.right.left + 5,
            l.right.top + 35,
            l.right.right - 12,
            l.right.bottom - 5,
        );
        let section = |dc, offset, label: &str| {
            let xx = l.right.left + 8;
            let ww = l.right.right - xx - 16;
            fill(dc, r(xx, origin + offset, ww, 1), LINE);
            clipped(
                dc,
                self.small,
                ACC,
                r(xx, origin + offset + 3, ww, 18),
                label,
            );
        };
        if self.bone_panel {
            if let Some((id, bone, name, edit)) = self.bone_edit() {
                let t = &self.project.tracks[id];
                clipped(
                    dc,
                    self.bold,
                    ACC,
                    r(l.right.left + 8, y, l.right.right - l.right.left - 16, 22),
                    &format!("{} · #{}", friendly_bone(&name), bone),
                );
                txt(
                    dc,
                    self.small,
                    SOFT,
                    l.right.left + 8,
                    y + 24,
                    &format!(
                        "RX {:.0}°  RY {:.0}°  RZ {:.0}°",
                        edit.rotation[0], edit.rotation[1], edit.rotation[2]
                    ),
                );
                txt(
                    dc,
                    self.small,
                    SOFT,
                    l.right.left + 8,
                    y + 43,
                    &format!(
                        "X {:.2}  Y {:.2}  Z {:.2}",
                        edit.translation[0], edit.translation[1], edit.translation[2]
                    ),
                );
                txt(
                    dc,
                    self.small,
                    ACC,
                    l.right.left + 8,
                    y + 56,
                    if t.rig.rest {
                        "База: нейтральная поза"
                    } else {
                        "База: игровой клип"
                    },
                );
                section(dc, 111, "ЛОКАЛЬНАЯ ПОЗА");
            } else {
                txt(
                    dc,
                    self.small,
                    SOFT,
                    l.right.left + 8,
                    y,
                    "Выберите кость актёра",
                );
            }
        } else if let Some(t) = self
            .tl_sel
            .and_then(|s| s.track())
            .and_then(|i| self.project.tracks.get(i))
            .filter(|t| t.audio.is_some())
        {
            let a = t.audio.as_ref().unwrap();
            clipped(
                dc,
                self.bold,
                ACC,
                r(l.right.left + 8, y, l.right.right - l.right.left - 16, 22),
                &t.name,
            );
            txt(
                dc,
                self.small,
                SOFT,
                l.right.left + 8,
                y + 26,
                &format!(
                    "Длительность {:.2} с • вход {:.2} с",
                    t.end - t.start,
                    a.source_in
                ),
            );
            txt(
                dc,
                self.small,
                ACC,
                l.right.left + 8,
                y + 48,
                &format!("Громкость {:.0}%", a.gain * 100.),
            );
            section(dc, 181, "ОБРАБОТКА ЗВУКА");
            clipped(
                dc,
                self.small,
                SOFT,
                r(
                    l.right.left + 8,
                    origin + 203,
                    l.right.right - l.right.left - 24,
                    20,
                ),
                &format!("Вход {:.3} с  •  Выход {:.3} с", a.fade_in, a.fade_out),
            );
        } else if let Some(k) = cam_sel {
            txt(
                dc,
                self.bold,
                ACC,
                l.right.left + 8,
                y,
                &format!("Ключ камеры • {:.2} с", k.t),
            );
            txt(
                dc,
                self.small,
                SOFT,
                l.right.left + 8,
                y + 28,
                "Переход к следующему ключу",
            );
        } else if let Some(t) = self
            .actor
            .and_then(|i| self.project.tracks.get(i))
            .filter(|t| t.actor.is_some())
        {
            let pos = t.actor.as_ref().unwrap();
            let xx = l.right.left + 8;
            let ww = l.right.right - xx - 16;
            clipped(dc, self.bold, ACC, r(xx, y, ww, 23), &t.name);
            clipped(
                dc,
                self.small,
                SOFT,
                r(xx, y + 25, ww, 19),
                &format!(
                    "X {:.2}   Y {:.2}   Z {:.2}",
                    pos.position[0], pos.position[1], pos.position[2]
                ),
            );
            clipped(
                dc,
                self.small,
                SOFT,
                r(xx, y + 44, ww, 19),
                &format!(
                    "RX {:.0}°  RY {:.0}°  RZ {:.0}°  ×{:.2}",
                    pos.pitch, pos.yaw, pos.roll, pos.scale
                ),
            );
            section(dc, 105, "ТРАНСФОРМАЦИЯ");
            let anim_y = if self.inspector_details { 370 } else { 253 };
            section(dc, anim_y, "АНИМАЦИЯ");
            let info = if let Some(c) = &t.animation {
                format!("QRC {}–{}  /  {} FPS", c.first, c.last, c.fps)
            } else {
                "Клип не выбран".into()
            };
            clipped(
                dc,
                self.small,
                SOFT,
                r(xx, origin + anim_y + 22, ww, 20),
                &info,
            );
            if t.rig.binding.is_some()
                || self.actor.is_some_and(|i| {
                    !self.character_track(i) && matches!(t.kind, Kind::Sid | Kind::Model)
                })
            {
                section(
                    dc,
                    if self.inspector_details { 415 } else { 307 },
                    "ПРИВЯЗКА К КОСТИ",
                );
            }
        } else {
            if let Some(g) = &self.renderer {
                clipped(
                    dc,
                    self.bold,
                    ACC,
                    r(l.right.left + 9, y, l.right.right - l.right.left - 18, 24),
                    &g.name,
                );
                y += 32;
                for s in [
                    format!("Вершины     {}", g.vertices),
                    format!("Треугольники     {}", g.triangles),
                    format!("Текстуры     {}", g.textures),
                    format!("Lightmaps     {}", g.lightmaps),
                    format!("LightGrid     {}", g.lightgrid_count),
                    format!(
                        "Отражения воды     {}",
                        if g.reflection_active { "GPU" } else { "—" }
                    ),
                    format!("Клетки мира     {}", g.cells),
                    format!("Актёры     {}", g.actor_count()),
                    format!("Декорации     {}", g.placed_count),
                    format!("Игровые скрыты     {}", g.hidden_gameplay),
                    format!("Не разрешены     {}", g.placed_missing),
                    format!("Не прочитано     {}", g.missing),
                    format!("Дистанция     {:.1} м", g.camera.distance),
                ] {
                    txt(dc, self.regular, FG, l.right.left + 9, y, &s);
                    y += 24;
                }
            } else {
                txt(
                    dc,
                    self.regular,
                    SOFT,
                    l.right.left + 9,
                    y,
                    "Мир не загружен",
                );
                y += 25;
            }
            fill(
                dc,
                r(
                    l.right.left + 8,
                    y + 5,
                    l.right.right - l.right.left - 16,
                    1,
                ),
                LINE,
            );
            y += 17;
            txt(dc, self.bold, FG, l.right.left + 9, y, "Выбранный ресурс");
            y += 25;
            if let Some(a) = self.sel.and_then(|i| self.catalog.assets.get(i)) {
                clipped(
                    dc,
                    self.regular,
                    GOLD,
                    r(l.right.left + 9, y, l.right.right - l.right.left - 18, 23),
                    &a.name,
                );
                y += 25;
                for q in a.details.iter().take(5) {
                    clipped(
                        dc,
                        self.small,
                        SOFT,
                        r(l.right.left + 9, y, l.right.right - l.right.left - 18, 18),
                        q,
                    );
                    y += 20;
                }
            }
        }
        RestoreDC(dc, saved);
        let max_scroll = self.inspector_max_scroll(l.right);
        if max_scroll > 0 {
            let top = l.right.top + 40;
            let height = (l.right.bottom - top - 8).max(1);
            let thumb = (height * height / (height + max_scroll))
                .max(16)
                .min(height);
            let pos = top + (height - thumb) * self.inspector_offset(l.right) / max_scroll;
            rounded(
                dc,
                r(l.right.right - 10, top, 5, height),
                LIST_BG,
                LIST_BG,
                5,
            );
            rounded(dc, r(l.right.right - 10, pos, 5, thumb), SOFT, SOFT, 5);
        }
        txt(
            dc,
            self.bold,
            FG,
            l.timeline.left + 8,
            l.timeline.top + 7,
            "Монтаж / ключевые кадры",
        );
        txt(
            dc,
            self.bold,
            ACC,
            l.timeline.right - 150,
            l.timeline.top + 8,
            &format!("{:05.2} / {:.2}s", self.t, self.project.duration),
        );
        self.paint_timeline(dc);
        fill(dc, r(0, self.height - 23, self.width, 23), HEADER);
        if let Some(job) = &self.export {
            let w = (self.width as f64 * job.sent as f64 / job.total.max(1) as f64) as i32;
            fill(dc, r(0, self.height - 3, w, 3), ACC);
        }
        clipped(
            dc,
            self.small,
            SOFT,
            r(10, self.height - 23, self.width - 20, 23),
            &self.status,
        );
    }
}
unsafe fn app(hwnd: HWND) -> Option<&'static mut App> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App).as_mut()
}
unsafe extern "system" fn viewport(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut p: PAINTSTRUCT = zeroed();
            BeginPaint(hwnd, &mut p);
            EndPaint(hwnd, &p);
            PostMessageW(GetParent(hwnd), REDRAW, 0, 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDBLCLK => {
            SetFocus(GetParent(hwnd));
            ReleaseCapture();
            PostMessageW(GetParent(hwnd), INPUT, msg as usize, lp);
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            SetFocus(GetParent(hwnd));
            SetCapture(hwnd);
            SendMessageW(GetParent(hwnd), INPUT, msg as usize, lp);
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            SendMessageW(GetParent(hwnd), INPUT, msg as usize, lp);
            ReleaseCapture();
            0
        }
        WM_CAPTURECHANGED => {
            PostMessageW(GetParent(hwnd), INPUT, msg as usize, 0);
            0
        }
        WM_SETCURSOR
            if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x02) < 0
                && GetCapture() == hwnd =>
        {
            SetCursor(null_mut());
            1
        }
        WM_MOUSEMOVE => {
            if wp & 0x13 != 0 {
                SendMessageW(GetParent(hwnd), INPUT, msg as usize, lp);
            }
            0
        }
        WM_MOUSEWHEEL => {
            PostMessageW(
                GetParent(hwnd),
                INPUT,
                msg as usize,
                ((wp >> 16) as i16) as isize,
            );
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        if let Some(a) = app(hwnd) {
            if !a.preview_hwnd.is_null() && IsWindow(a.preview_hwnd) != 0 {
                DestroyWindow(a.preview_hwnd);
            }
        }
        PostQuitMessage(0);
        return 0;
    }
    let Some(a) = app(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    if a.export.is_some() {
        if msg == audio_fades_dialog::AUDIO_FADES_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut audio_fades_dialog::FadeChange));
            }
            return 0;
        }
        if msg == environment_dialog::ENVIRONMENT_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(
                    lp as *mut vital_filmmaker::environment::Environment,
                ));
            }
            return 0;
        }
        match msg {
            WM_CLOSE => {
                a.cancel_movie(true);
                return 0;
            }
            WM_KEYDOWN if wp == 0x1b => {
                a.cancel_movie(false);
                return 0;
            }
            WM_TIMER => {
                a.movie_tick(hwnd);
                return 0;
            }
            WM_LBUTTONDOWN => {
                let x = lp as i16 as i32;
                let y = (lp >> 16) as i16 as i32;
                if a.ui_layout()
                    .buttons
                    .iter()
                    .any(|(b, act, _)| matches!(act, Action::ExportMovie) && hit(*b, x, y))
                {
                    a.cancel_movie(false);
                }
                return 0;
            }
            WM_COMMAND
            | INPUT
            | WM_KEYDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_MOUSEWHEEL
            | WM_MOUSEMOVE
            | WM_SIZE
            | preview::PREVIEW_ACTION
            | duration_dialog::DURATION_CHANGED => return 0,
            _ => {}
        }
    }
    match msg {
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            info.ptMinTrackSize.x = 1010;
            info.ptMinTrackSize.y = 635;
            0
        }
        WM_SIZE => {
            if !a.viewport.is_null() {
                a.resize(hwnd)
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let bc = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, a.width, a.height);
            let old = SelectObject(bc, bmp as HGDIOBJ);
            a.paint(bc);
            BitBlt(dc, 0, 0, a.width, a.height, bc, 0, 0, SRCCOPY);
            SelectObject(bc, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(bc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DRAWITEM => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            if item.CtlID as usize == LIST || item.CtlID as usize == CAT {
                let box_ = item.rcItem;
                let selected = item.itemState & ODS_SELECTED != 0;
                fill(item.hDC, box_, LIST_BG);
                if selected {
                    rounded(
                        item.hDC,
                        r(
                            box_.left + 2,
                            box_.top + 1,
                            box_.right - box_.left - 4,
                            box_.bottom - box_.top - 2,
                        ),
                        SELECTED,
                        SELECTED,
                        7,
                    );
                    fill(
                        item.hDC,
                        r(
                            box_.left + 3,
                            box_.top + 3,
                            2,
                            (box_.bottom - box_.top - 6).max(1),
                        ),
                        ACC,
                    );
                }
                if item.itemID != u32::MAX {
                    let is_list = item.CtlID as usize == LIST;
                    let len = SendMessageW(
                        item.hwndItem,
                        if is_list {
                            LB_GETTEXTLEN
                        } else {
                            CB_GETLBTEXTLEN
                        },
                        item.itemID as usize,
                        0,
                    );
                    if (0..4096).contains(&len) {
                        let mut buf = vec![0u16; len as usize + 1];
                        SendMessageW(
                            item.hwndItem,
                            if is_list { LB_GETTEXT } else { CB_GETLBTEXT },
                            item.itemID as usize,
                            buf.as_mut_ptr() as isize,
                        );
                        let text = String::from_utf16_lossy(&buf[..len as usize]);
                        clipped(
                            item.hDC,
                            if text.starts_with('▸') || text.starts_with('▾') {
                                a.bold
                            } else {
                                a.regular
                            },
                            if selected || text.starts_with('▸') || text.starts_with('▾') {
                                ACC
                            } else {
                                FG
                            },
                            r(
                                box_.left + 9,
                                box_.top,
                                box_.right - box_.left - 14,
                                box_.bottom - box_.top,
                            ),
                            &text,
                        );
                    }
                }
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            SetTextColor(dc, FG);
            SetBkColor(dc, LIST_BG);
            a.brush as isize
        }
        audio_fades_dialog::AUDIO_FADES_CHANGED => {
            if lp != 0 {
                let change = *Box::from_raw(lp as *mut audio_fades_dialog::FadeChange);
                a.apply_audio_fades(change);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        environment_dialog::ENVIRONMENT_CHANGED => {
            if lp != 0 {
                let setting = *Box::from_raw(lp as *mut vital_filmmaker::environment::Environment);
                a.set_environment(setting);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        duration_dialog::DURATION_CHANGED => {
            a.set_project_duration(f32::from_bits(lp as u32));
            InvalidateRect(hwnd, null(), 0);
            0
        }
        preview::PREVIEW_CLOSED => {
            if a.preview_hwnd == lp as HWND {
                a.preview_hwnd = null_mut();
            }
            0
        }
        preview::PREVIEW_ACTION => {
            if let Some(asset) = a.catalog.assets.get(lp as usize).cloned() {
                let mut accepted = false;
                if wp == 0 && matches!(asset.kind, Kind::Sid | Kind::Model) {
                    let before = a.project.tracks.len();
                    a.add_scene_resource(asset);
                    accepted = a.project.tracks.len() > before;
                } else if wp == 1 && asset.kind == Kind::Animation {
                    if a.actor.is_some() && a.compatible(&asset) {
                        a.add_scene_resource(asset);
                        accepted = a.status.starts_with("Клип #");
                    } else {
                        a.status =
                            "Выберите совместимый объект в основной сцене, затем примените клип."
                                .into();
                    }
                }
                if !a.preview_hwnd.is_null() && IsWindow(a.preview_hwnd) != 0 {
                    if accepted {
                        DestroyWindow(a.preview_hwnd);
                        a.preview_hwnd = null_mut();
                        SetForegroundWindow(hwnd);
                    } else {
                        preview::report(a.preview_hwnd, &a.status);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        REDRAW => {
            a.viewport_dirty = true;
            0
        }
        INPUT => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            match wp as u32 {
                WM_LBUTTONDBLCLK => {
                    if a.bone_panel {
                        if let Some(b) = a
                            .renderer
                            .as_ref()
                            .and_then(|g| g.pick_bone(x as f32, y as f32))
                        {
                            a.select_bone(b);
                            if let (Some(id), Some(g)) = (a.actor, a.renderer.as_mut()) {
                                g.focus_bone(id, b);
                                a.viewport_dirty = true;
                            }
                            InvalidateRect(hwnd, null(), 0);
                            return 0;
                        }
                    }
                    a.drag = false;
                    a.drag_axis = None;
                    a.look = false;
                    a.pan = false;
                    if let Some(id) = a
                        .renderer
                        .as_ref()
                        .and_then(|r| r.pick_actor(x as f32, y as f32))
                    {
                        a.select_scene_track(id, false);
                        if !a.open_resource_preview(hwnd, None, Some(id)) {
                            a.select_scene_track(id, true);
                        }
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                    let alt =
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0;
                    if wp as u32 == WM_LBUTTONDOWN && !alt {
                        if a.bone_panel {
                            if let Some(b) = a
                                .renderer
                                .as_ref()
                                .and_then(|g| g.pick_bone_joint(x as f32, y as f32, 6.5))
                                .filter(|b| Some(*b) != a.bone_selected)
                            {
                                a.select_bone(b);
                                InvalidateRect(hwnd, null(), 0);
                                return 0;
                            }
                        }
                        if let Some(r) = a.renderer.as_ref() {
                            a.drag_axis = r.pick_gizmo(x as f32, y as f32);
                        }
                        if a.drag_axis.is_some() {
                            a.remember();
                            a.drag = true;
                            a.mouse = (x, y);
                            return 0;
                        }
                        if a.bone_panel {
                            if let Some(b) = a
                                .renderer
                                .as_ref()
                                .and_then(|g| g.pick_bone(x as f32, y as f32))
                            {
                                a.select_bone(b);
                                InvalidateRect(hwnd, null(), 0);
                                return 0;
                            }
                            if let Some(id) = a
                                .renderer
                                .as_ref()
                                .and_then(|g| g.pick_actor(x as f32, y as f32))
                            {
                                a.select_actor(Some(id));
                                InvalidateRect(hwnd, null(), 0);
                            }
                            return 0;
                        }
                        if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 {
                            if let (Some(i), Some(g)) = (a.actor, a.renderer.as_mut()) {
                                if let Some(p) = g.point_at(x as f32, y as f32) {
                                    if let Some(t) =
                                        a.project.tracks.get_mut(i).and_then(|t| t.actor.as_mut())
                                    {
                                        t.position = p;
                                        g.transform_actor(i, t.clone());
                                        let _ = g.draw();
                                        InvalidateRect(hwnd, null(), 0);
                                    }
                                }
                            }
                            return 0;
                        }
                    }
                    if wp as u32 == WM_LBUTTONDOWN && !alt {
                        if let Some(r) = a.renderer.as_ref() {
                            let id = r.pick_actor(x as f32, y as f32);
                            if id.is_some() {
                                a.select_actor(id);
                                InvalidateRect(hwnd, null(), 0);
                            }
                        }
                        return 0;
                    }
                    a.drag = true;
                    a.pan = wp as u32 == WM_MBUTTONDOWN;
                    if wp as u32 == WM_RBUTTONDOWN {
                        a.begin_look();
                    }
                    a.mouse = (x, y);
                    a.playing = false;
                }
                WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                    a.drag = false;
                    a.drag_axis = None;
                    if a.look {
                        a.end_look(true);
                    }
                    a.pan = false;
                }
                WM_CAPTURECHANGED => {
                    if GetCapture() != a.viewport {
                        a.drag = false;
                        a.drag_axis = None;
                        a.pan = false;
                        if a.look {
                            a.end_look(false);
                        }
                    }
                }
                WM_MOUSEMOVE if a.drag => {
                    if a.look_anchor.is_some() {
                        return 0;
                    }
                    if a.bone_panel {
                        if let Some(handle) = a.drag_axis {
                            if let Some((id, bone, name, mut edit)) = a.bone_edit() {
                                let delta =
                                    handle.movement((x - a.mouse.0) as f32, (y - a.mouse.1) as f32);
                                for k in 0..3 {
                                    edit.rotation[k] += delta[k];
                                }
                                a.write_bone(id, bone, &name, edit, false);
                                a.mouse = (x, y);
                                return 0;
                            }
                        }
                    }
                    if let Some(g) = &mut a.renderer {
                        let dx = (x - a.mouse.0) as f32;
                        let dy = (y - a.mouse.1) as f32;
                        if let Some(handle) = a.drag_axis {
                            if let Some(i) = a.actor {
                                if let Some(t) =
                                    a.project.tracks.get_mut(i).and_then(|t| t.actor.as_mut())
                                {
                                    let delta = handle.movement(dx, dy);
                                    if matches!(handle, GizmoHandle::Rotation(..)) {
                                        t.pitch = (t.pitch + delta[0]).rem_euclid(360.);
                                        t.yaw = (t.yaw + delta[1]).rem_euclid(360.);
                                        t.roll = (t.roll + delta[2]).rem_euclid(360.);
                                    } else {
                                        for k in 0..3 {
                                            t.position[k] += delta[k];
                                        }
                                    }
                                    g.transform_actor(i, t.clone());
                                    a.inspector_dirty = true;
                                }
                            }
                        } else if a.look {
                            g.camera.look(dx, dy);
                        } else if a.pan {
                            g.camera.pan(dx, dy)
                        } else {
                            g.camera.orbit(dx, dy)
                        }
                        a.mouse = (x, y);
                        a.viewport_dirty = true;
                    }
                }
                WM_MOUSEWHEEL => {
                    if a.look {
                        a.camera_speed =
                            (a.camera_speed * (lp as f32 / 120. * 0.18).exp()).clamp(0.5, 160.);
                        a.inspector_dirty = true;
                    } else if let Some(g) = &mut a.renderer {
                        let alt =
                            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0;
                        if alt {
                            g.camera.zoom(lp as f32);
                        } else {
                            g.fly_camera(
                                0.,
                                0.,
                                lp as f32 / 120. * (g.camera.distance * 0.08).clamp(0.5, 25.),
                            );
                        }
                        a.viewport_dirty = true;
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            let dt = a.last_move.elapsed().as_secs_f32().min(0.1);
            a.last_move = Instant::now();
            if let Some(anchor) = a.look_anchor {
                if GetCapture() == a.viewport {
                    let mut p: POINT = zeroed();
                    if GetCursorPos(&mut p) != 0 && (p.x != anchor.x || p.y != anchor.y) {
                        if let Some(g) = a.renderer.as_mut() {
                            g.camera
                                .look((p.x - anchor.x) as f32, (p.y - anchor.y) as f32);
                            a.viewport_dirty = true;
                        }
                        SetCursorPos(anchor.x, anchor.y);
                    }
                } else {
                    a.end_look(false);
                }
            }
            if a.keys != 0 {
                if let Some(g) = a.renderer.as_mut() {
                    let v = if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10)
                        < 0
                    {
                        a.camera_speed * 3.75
                    } else if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                    {
                        a.camera_speed * 0.2
                    } else {
                        a.camera_speed
                    };
                    let x = if a.keys & 8 != 0 { 1. } else { 0. }
                        - if a.keys & 2 != 0 { 1. } else { 0. };
                    let z = if a.keys & 1 != 0 { 1. } else { 0. }
                        - if a.keys & 4 != 0 { 1. } else { 0. };
                    let y = if a.keys & 32 != 0 { 1. } else { 0. }
                        - if a.keys & 16 != 0 { 1. } else { 0. };
                    let norm = (x * x + y * y + z * z as f32).sqrt().max(1.);
                    g.fly_camera(x * v * dt / norm, y * v * dt / norm, z * v * dt / norm);
                    a.viewport_dirty = true;
                }
            }
            if a.playing {
                let dt = a.last.elapsed().as_secs_f32().min(0.1);
                a.last = Instant::now();
                let end = a.preview_end.unwrap_or(a.project.duration);
                a.t = (a.t + dt).min(end);
                a.show_playhead();
                a.apply_time();
                if a.t >= end {
                    a.playing = false;
                }
                if !a.playing {
                    a.preview_end = None;
                }
                let l = layout(a.width, a.height, a.timeline_large);
                InvalidateRect(hwnd, &l.timeline, 0);
            } else if a.seek_dirty {
                a.apply_time();
            } else if a.pose_dirty {
                a.pose_dirty = false;
                if let Some(g) = a.renderer.as_mut() {
                    let _ = g.set_time(a.t);
                }
                a.draw_view();
            } else if a.viewport_dirty {
                a.draw_view();
            }
            a.sync_audio();
            if a.inspector_dirty {
                a.inspector_dirty = false;
                let l = layout(a.width, a.height, a.timeline_large);
                if a.bone_panel {
                    InvalidateRect(hwnd, &l.timeline, 0);
                }
                InvalidateRect(hwnd, &l.right, 0);
                let header = r(l.view.left, l.view.top, l.view.right - l.view.left, 30);
                InvalidateRect(hwnd, &header, 0);
            }
            0
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let code = (wp >> 16) & 0xffff;
            if id == CAT && code == CBN_SELCHANGE as usize {
                let i = SendMessageW(a.combo, CB_GETCURSEL, 0, 0);
                if i >= 0 {
                    if a.bone_panel {
                        if let Some(k) = BoneFilter::ALL.get(i as usize) {
                            a.bone_filter = *k;
                            a.bone_selected = None;
                            if let Some(g) = a.renderer.as_mut() {
                                g.bone_filter = *k;
                                g.selected_bone = None;
                                a.viewport_dirty = true;
                            }
                            a.refresh_bones();
                        }
                    } else if let Some(k) = BrowserCategory::ALL.get(i as usize) {
                        a.category = *k;
                        a.refresh();
                    }
                }
            } else if id == SEARCH && code == EN_CHANGE as usize {
                a.refresh()
            } else if id == LIST {
                if a.bone_panel {
                    let row = SendMessageW(a.list, LB_GETCURSEL, 0, 0);
                    if row >= 0 {
                        if let Some(b) = a.bone_rows.get(row as usize).copied() {
                            a.select_bone(b);
                            if code == LBN_DBLCLK as usize {
                                if let (Some(id), Some(g)) = (a.actor, a.renderer.as_mut()) {
                                    g.focus_bone(id, b);
                                    a.viewport_dirty = true;
                                }
                            }
                        }
                    }
                } else if a.project_panel {
                    if matches!(code,c if c==LBN_SELCHANGE as usize || c==LBN_DBLCLK as usize) {
                        a.pick_tree(code == LBN_DBLCLK as usize);
                    }
                } else {
                    a.select();
                    if code == LBN_DBLCLK as usize && !a.open_browser_group() {
                        if !a.open_resource_preview(hwnd, a.sel, None) {
                            a.action(hwnd, Action::Add);
                        }
                    }
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let y = (lp >> 16) as i16 as i32;
            if let Some(i) = a.timeline_track_at(y) {
                a.tl_drag = None;
                a.scrub = false;
                ReleaseCapture();
                a.select_scene_track(i, true);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let l = a.ui_layout();
            if x >= l.right.right - 13 && hit(l.right, x, y) && y >= l.right.top + 36 {
                let max = a.inspector_max_scroll(l.right);
                if max > 0 {
                    let frac = ((y - l.right.top - 40) as f32
                        / (l.right.bottom - l.right.top - 48).max(1) as f32)
                        .clamp(0., 1.);
                    a.inspector_scroll = (frac * max as f32).round() as i32;
                    a.hovered = None;
                    InvalidateRect(hwnd, &l.right, 0);
                    return 0;
                }
            }
            for (b, act, _) in l.buttons {
                if !a.button_visible(act, b) {
                    continue;
                }
                if matches!(
                    act,
                    Action::TransformMode(_)
                        | Action::Move(..)
                        | Action::Rotate(..)
                        | Action::Scale(..)
                        | Action::FocusActor
                        | Action::DeleteActor
                        | Action::KeyActor
                ) && a.actor.is_none()
                {
                    continue;
                }
                if matches!(act, Action::CameraTransition(_))
                    && !matches!(a.tl_sel, Some(TLSelection::Camera(_)))
                {
                    continue;
                }
                if hit(b, x, y) {
                    a.action(hwnd, act);
                    return 0;
                }
            }
            if hit(l.timeline, x, y) {
                a.begin_timeline(hwnd, x, y);
            }
            0
        }
        WM_MBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if hit(layout(a.width, a.height, a.timeline_large).timeline, x, y) {
                a.timeline_pan = Some((x, a.tl_view.offset, false));
                SetCapture(hwnd);
            }
            0
        }
        WM_MBUTTONUP => {
            if a.timeline_pan.is_some() {
                a.timeline_pan = None;
                ReleaseCapture();
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let l = a.ui_layout();
            let hover = l
                .buttons
                .iter()
                .enumerate()
                .find(|(_, (b, act, _))| {
                    hit(*b, x, y)
                        && a.button_visible(*act, *b)
                        && (!matches!(act, Action::CameraTransition(_))
                            || matches!(a.tl_sel, Some(TLSelection::Camera(_))))
                        && (!matches!(act, Action::TransformMode(_)) || a.actor.is_some())
                })
                .map(|(i, _)| i);
            if hover != a.hovered {
                if let Some(i) = a.hovered {
                    if let Some((b, _, _)) = l.buttons.get(i) {
                        InvalidateRect(hwnd, b, 0);
                    }
                }
                if let Some(i) = hover {
                    InvalidateRect(hwnd, &l.buttons[i].0, 0);
                }
                a.hovered = hover;
            }
            if hover.is_some() {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            }
            if let Some((start, offset, thumb)) = a.timeline_pan {
                let (bar, _) = a.scroll_rect();
                let width = (bar.right - bar.left).max(1) as f32;
                if thumb {
                    a.tl_view
                        .move_thumb(offset + (x - start) as f32, width, a.project.duration);
                } else {
                    a.tl_view.offset = offset;
                    a.tl_view.pan(
                        -(x - start) as f32 / width * a.tl_view.visible(a.project.duration),
                        a.project.duration,
                    );
                }
                InvalidateRect(
                    hwnd,
                    &layout(a.width, a.height, a.timeline_large).timeline,
                    0,
                );
            } else if a.tl_drag.is_some() {
                a.drag_timeline(hwnd, x)
            } else if a.scrub {
                a.timeline_point(hwnd, x)
            } else if let Some((_, mode)) = a.hit_timeline(x, y) {
                SetCursor(LoadCursorW(
                    null_mut(),
                    if mode == TLMode::Move {
                        IDC_SIZEALL
                    } else {
                        IDC_SIZEWE
                    },
                ));
            }
            0
        }
        WM_LBUTTONUP => {
            if a.timeline_pan.is_some() {
                a.timeline_pan = None;
                ReleaseCapture();
            }
            if a.tl_drag.is_some() {
                a.finish_timeline(hwnd);
            }
            if a.scrub {
                a.scrub = false;
                ReleaseCapture();
            }
            0
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut p);
            let l = layout(a.width, a.height, a.timeline_large);
            if hit(l.right, p.x, p.y) {
                let delta = (wp >> 16) as i16 as i32;
                a.inspector_scroll = (a.inspector_offset(l.right) - delta.signum() * 26)
                    .clamp(0, a.inspector_max_scroll(l.right));
                a.hovered = None;
                InvalidateRect(hwnd, &l.right, 0);
            } else if hit(l.timeline, p.x, p.y) {
                let d = (wp >> 16) as i16;
                let (x, right, _, _, _) = a.time_rect();
                if wp & 8 != 0 {
                    let f = ((p.x - x) as f32 / (right - x).max(1) as f32).clamp(0., 1.);
                    a.tl_view
                        .zoom_at(if d > 0 { 1.4 } else { 1. / 1.4 }, f, a.project.duration);
                } else if wp & 4 != 0 {
                    let v = a.tl_view.visible(a.project.duration);
                    a.tl_view.offset = (a.tl_view.offset - d.signum() as f32 * v * 0.12)
                        .clamp(0., (a.project.duration - v).max(0.));
                } else {
                    let max = a.timeline_rows().len().saturating_sub(a.rows_visible());
                    a.tl_view.scroll = if d > 0 {
                        a.tl_view.scroll.saturating_sub(1)
                    } else {
                        (a.tl_view.scroll + 1).min(max)
                    };
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN if matches!(wp, 0x25 | 0x27 | 0x24 | 0x23 | 0x21 | 0x22) && !a.look => {
            let frame = 1. / a.project.fps.max(1) as f32;
            match wp {
                0x25 => a.seek(a.t - frame),
                0x27 => a.seek(a.t + frame),
                0x24 => a.seek(0.),
                0x23 => a.seek(a.project.duration),
                0x21 => a.jump_key(false),
                _ => a.jump_key(true),
            }
            InvalidateRect(
                hwnd,
                &layout(a.width, a.height, a.timeline_large).timeline,
                0,
            );
            0
        }
        WM_KEYDOWN if wp == 0x2e => {
            a.delete_timeline();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN
            if wp == 0x5a
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 =>
        {
            a.undo_timeline();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN
            if wp == 0x4b
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 =>
        {
            a.split_timeline();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN | WM_KEYUP if matches!(wp, 0x57 | 0x41 | 0x53 | 0x44 | 0x51 | 0x45) => {
            let bit = match wp {
                0x57 => 1,
                0x41 => 2,
                0x53 => 4,
                0x44 => 8,
                0x51 => 16,
                _ => 32,
            };
            if msg == WM_KEYDOWN {
                a.keys |= bit;
                a.playing = false;
            } else {
                a.keys &= !bit;
            }
            0
        }
        WM_KILLFOCUS => {
            a.keys = 0;
            a.timeline_pan = None;
            a.drag = false;
            a.drag_axis = None;
            if a.look {
                a.end_look(false);
            }
            0
        }
        WM_KEYDOWN if wp == 0x52 && !a.look && a.actor.is_some() => {
            a.action(hwnd, Action::TransformMode(!a.rotate_gizmo));
            0
        }
        WM_KEYDOWN if wp == 0x46 => {
            if a.bone_panel {
                if let (Some(id), Some(bone), Some(g)) =
                    (a.actor, a.bone_selected, a.renderer.as_mut())
                {
                    g.focus_bone(id, bone);
                    a.viewport_dirty = true;
                }
            } else if let Some(id) = a.actor {
                a.select_scene_track(id, true);
            }
            0
        }
        WM_KEYDOWN if wp == 0x48 && !a.look => {
            a.action(hwnd, Action::AttachToHand);
            0
        }
        WM_KEYDOWN if wp == 0x79 => {
            a.action(hwnd, Action::TimelineExpand);
            0
        }
        WM_KEYDOWN if wp == VK_SPACE as usize => {
            a.action(hwnd, Action::Play);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub fn run(game: std::io::Result<GameRoot>) {
    unsafe {
        SetProcessDPIAware();
        let ins = GetModuleHandleW(null());
        for (cls, p) in [
            (
                "VitalStandalone",
                proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            ),
            (
                "VitalViewport",
                viewport as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
            ),
        ] {
            let c = w(cls);
            RegisterClassW(&WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(p),
                hInstance: ins,
                lpszClassName: c.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hIcon: app_icon(32),
                ..zeroed()
            });
        }
        let mut a = Box::new(App::new(game));
        let hwnd = CreateWindowExW(
            0,
            w("VitalStandalone").as_ptr(),
            w("Vital Filmmaker 0.7.5 | Cinematic Workspace").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1360,
            840,
            null_mut(),
            null_mut(),
            ins,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *a) as *mut App as isize);
        let dark: i32 = 1;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, app_icon(48) as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, app_icon(16) as isize);
        a.widgets(hwnd);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        SetTimer(hwnd, 1, 16, None);
        if let Some(b) = a
            .catalog
            .assets
            .iter()
            .find(|a| {
                a.kind == Kind::Cell
                    && a.relative.as_deref().is_some_and(|s| {
                        s.eq_ignore_ascii_case("lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2")
                    })
            })
            .cloned()
        {
            a.load(b, true);
            InvalidateRect(hwnd, null(), 0);
        }
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for f in [a.regular, a.small, a.bold, a.brand] {
            DeleteObject(f as HGDIOBJ);
        }
        DeleteObject(a.brush as HGDIOBJ);
    }
}

#[cfg(test)]
mod timeline_ui_tests {
    use super::*;
    use vital_filmmaker::{
        asset::ClipInfo,
        project::{AnimationSegment, CameraKey, Track},
    };
    #[test]
    fn project_tree_groups_and_search_keep_unique_track_ids() {
        let mut p = Project::default();
        for (i, name) in [
            "Puerto Sombra",
            "Агент Робинсон",
            "Агент Робинсон",
            "Автобус",
        ]
        .into_iter()
        .enumerate()
        {
            p.tracks.push(Track {
                name: name.into(),
                kind: if i == 0 { Kind::Cell } else { Kind::Sid },
                key: format!("sid:{i}"),
                relative: None,
                start: 0.,
                end: 30.,
                actor: (i > 0).then(ActorTransform::default),
                animation: None,
                actor_keys: vec![],
                audio: None,
                rig: Default::default(),
                segments: vec![],
            });
        }
        let rows = scene_tree_rows(&p, "робинсон", [false; 4]);
        let tracks: Vec<_> = rows
            .iter()
            .filter_map(|(n, _)| {
                if let SceneNode::Track(i) = n {
                    Some(*i)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(tracks, vec![1, 2]);
        assert!(scene_tree_rows(&p, "", [false; 4])
            .iter()
            .all(|(n, _)| matches!(n, SceneNode::Group(_))));
        assert!(scene_tree_rows(&p, "SID:3", [true; 4])
            .iter()
            .any(|(n, _)| *n == SceneNode::Track(3)));
    }
    #[test]
    fn visible_hit_regions_match_clip_edges_and_keys() {
        unsafe {
            let mut a = App::new(Err(std::io::Error::other("QA")));
            a.width = 1200;
            a.height = 800;
            a.project.camera.push(CameraKey {
                t: 3.,
                ..Default::default()
            });
            a.project.tracks.push(Track {
                name: "Actor".into(),
                kind: Kind::Sid,
                key: "sid:1".into(),
                relative: None,
                start: 0.,
                end: 30.,
                actor: Some(ActorTransform::default()),
                animation: None,
                actor_keys: vec![],
                audio: None,
                rig: Default::default(),
                segments: vec![AnimationSegment {
                    start: 5.,
                    end: 9.,
                    clip: ClipInfo {
                        model_id: 1,
                        clip_id: 10,
                        first: 0,
                        last: 119,
                        fps: 30,
                        class: 0,
                        parts: 0,
                        sound: 0,
                    },
                    source_in: 0.,
                    rate: 1.,
                    repeat: false,
                }],
            });
            let (_, _, _, cam, row) = a.time_rect();
            assert_eq!(a.timeline_track_at(row + 20), Some(0));
            assert_eq!(
                a.hit_timeline(a.time_x(3.), cam + 10),
                Some((TLSelection::Camera(0), TLMode::Move))
            );
            assert_eq!(
                a.hit_timeline(a.time_x(5.) + 1, row + 20),
                Some((TLSelection::Clip(0, 0), TLMode::TrimIn))
            );
            assert_eq!(
                a.hit_timeline(a.time_x(7.), row + 20),
                Some((TLSelection::Clip(0, 0), TLMode::Move))
            );
            assert_eq!(
                a.hit_timeline(a.time_x(9.) - 1, row + 20),
                Some((TLSelection::Clip(0, 0), TLMode::TrimOut))
            );
            for f in [a.regular, a.small, a.bold, a.brand] {
                DeleteObject(f as HGDIOBJ);
            }
            DeleteObject(a.brush as HGDIOBJ);
        }
    }
}
#[cfg(test)]
mod brand_ui_qa {
    use super::*;
    use vital_filmmaker::project::{CameraKey, Track};
    #[test]
    fn inspector_controls_are_disjoint_and_scroll_reaches_binding() {
        unsafe {
            let mut a = App::new(Err(std::io::Error::other("QA layout")));
            a.project.tracks.push(Track {
                name: "Реквизит".into(),
                kind: Kind::Sid,
                key: "sid:1".into(),
                relative: None,
                start: 0.,
                end: 30.,
                actor: Some(ActorTransform::default()),
                animation: None,
                actor_keys: vec![],
                audio: None,
                rig: Default::default(),
                segments: vec![],
            });
            a.actor = Some(0);
            let validate = |a: &App| {
                let l = a.ui_layout();
                let buttons = &l.buttons[l.inspector_start..];
                for (i, (b, _, _)) in buttons.iter().enumerate() {
                    assert!(b.top >= l.right.top + 36 && b.bottom <= l.right.bottom - 5);
                    for (other, _, _) in buttons.iter().skip(i + 1) {
                        assert!(
                            b.right <= other.left
                                || other.right <= b.left
                                || b.bottom <= other.top
                                || other.bottom <= b.top
                        );
                    }
                }
            };
            for (w, h) in [(1540, 850), (1280, 720), (1024, 600)] {
                a.width = w;
                a.height = h;
                a.inspector_scroll = 0;
                for large in [false, true] {
                    a.timeline_large = large;
                    for details in [false, true] {
                        a.inspector_details = details;
                        a.inspector_scroll = 0;
                        validate(&a);
                        a.inspector_scroll = i32::MAX;
                        validate(&a);
                        let l = a.ui_layout();
                        assert!(l.buttons[l.inspector_start..]
                            .iter()
                            .any(|(_, act, _)| matches!(act, Action::AttachToHand)));
                    }
                }
            }
            a.width = 1540;
            a.height = 850;
            a.timeline_large = false;
            a.project.tracks[0].rig.binding = Some(vital_filmmaker::rig::Binding {
                parent_uid: 2,
                bone: 1,
                bone_name: "test".into(),
                fallback: ActorTransform::default(),
            });
            a.inspector_scroll = i32::MAX;
            validate(&a);
            let l = a.ui_layout();
            assert!(l.buttons[l.inspector_start..]
                .iter()
                .any(|(_, act, _)| matches!(act, Action::RestoreAttached)));
            a.project.key(CameraKey {
                t: 0.,
                position: [0.; 3],
                forward: [0., 0., 1.],
                hfov_deg: 75.,
                ..Default::default()
            });
            a.tl_sel = Some(TLSelection::Camera(0));
            validate(&a);
            let l = a.ui_layout();
            assert_eq!(l.buttons[l.inspector_start..].len(), 4);
        }
    }
    #[test]
    fn manual_audio_fades_use_stable_track_id_and_undo() {
        unsafe {
            let mut a = App::new(Err(std::io::Error::other("QA layout")));
            let clip = vital_filmmaker::audio::AudioClip {
                path: vital_filmmaker::audio::AudioPath::Game("sounds/test.wav".into()),
                duration: 2.,
                source_in: 0.,
                gain: 1.,
                fade_in: 0.,
                fade_out: 0.,
            };
            let first = a.project.add_audio(clip.clone(), "A".into(), 0.);
            let other = a.project.add_audio(clip, "B".into(), 2.);
            a.tl_sel = Some(TLSelection::Track(other));
            let uid = a.project.tracks[first].rig.uid;
            a.apply_audio_fades(audio_fades_dialog::FadeChange {
                uid,
                fade_in: 0.1,
                fade_out: 0.25,
            });
            assert_eq!(a.project.tracks[first].audio.as_ref().unwrap().fade_in, 0.1);
            assert_eq!(
                a.project.tracks[first].audio.as_ref().unwrap().fade_out,
                0.25
            );
            assert_eq!(a.project.tracks[other].audio.as_ref().unwrap().fade_in, 0.);
            let snapshot = a.tl_history.pop().unwrap();
            snapshot.restore(&mut a.project);
            assert_eq!(a.project.tracks[first].audio.as_ref().unwrap().fade_in, 0.);
        }
    }
    #[test]
    #[ignore = "D3D9 hidden window required"]
    fn paused_camera_is_free_and_playback_follows_keys() {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                w("Free camera QA").as_ptr(),
                WS_POPUP,
                0,
                0,
                320,
                180,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!hwnd.is_null());
            let scene = world::MeshScene {
                name: "Camera QA".into(),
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
            };
            let mut a = App::new(Err(std::io::Error::other("QA layout")));
            let g = Renderer::new(DxHwnd(hwnd), 320, 180, &scene).unwrap();
            a.renderer = Some(g);
            for (t, x) in [(0., 1.), (10., 10.)] {
                a.project.key(CameraKey {
                    t,
                    position: [x, 3., 5.],
                    forward: [0., 0., 1.],
                    hfov_deg: 75.,
                    ..Default::default()
                });
            }
            a.t = 4.;
            a.renderer.as_mut().unwrap().camera.orbit(35., 20.);
            let free = a.renderer.as_ref().unwrap().camera.clone();
            a.apply_time();
            assert_eq!(
                a.renderer.as_ref().unwrap().camera.position(),
                free.position()
            );
            a.playing = true;
            a.apply_time();
            let wanted = a.project.sample(a.t).unwrap();
            let pos = a.renderer.as_ref().unwrap().camera.position();
            assert!(pos
                .iter()
                .zip(wanted.position)
                .all(|(p, q)| (*p - q).abs() < 0.001));
            a.playing = false;
            a.renderer.as_mut().unwrap().camera.orbit(52., 15.);
            let paused = a.renderer.as_ref().unwrap().camera.clone();
            a.t = 8.;
            a.apply_time();
            assert_eq!(
                a.renderer.as_ref().unwrap().camera.position(),
                paused.position()
            );
            drop(a);
            DestroyWindow(hwnd);
        }
    }
    #[test]
    #[ignore = "offscreen UI screenshot; run explicitly"]
    fn brand_native_layout() {
        unsafe {
            let module = GetModuleHandleW(null());
            let cls = w("VitalBrandQA");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module,
                lpszClassName: cls.as_ptr(),
                ..zeroed()
            });
            let view = w("VitalViewport");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(viewport),
                hInstance: module,
                lpszClassName: view.as_ptr(),
                ..zeroed()
            });
            let hwnd = CreateWindowExW(
                0,
                cls.as_ptr(),
                w("Hidden theme QA").as_ptr(),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                1540,
                850,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            assert!(!hwnd.is_null());
            let mut a = Box::new(App::new(Err(std::io::Error::other("QA layout"))));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *a) as *mut App as isize);
            a.widgets(hwnd);
            a.project.name = "Puerto Sombra / Scene 01".into();
            for (i, t) in [0., 3., 5., 8.].into_iter().enumerate() {
                a.project.key(CameraKey {
                    t,
                    position: [i as f32, 0., 0.],
                    forward: [0., 0., 1.],
                    hfov_deg: 75.,
                    ..Default::default()
                });
            }
            for (i, name) in ["Puerto Sombra", "Агент Робинсон", "Агент Томпсон"]
                .into_iter()
                .enumerate()
            {
                a.project.tracks.push(Track {
                    name: name.into(),
                    kind: if i == 0 { Kind::Cell } else { Kind::Sid },
                    key: format!("sid:{i}"),
                    relative: None,
                    start: 0.,
                    end: 30.,
                    actor: (i > 0).then(ActorTransform::default),
                    animation: None,
                    actor_keys: vec![],
                    audio: None,
                    rig: Default::default(),
                    segments: vec![],
                });
            }
            let c = vital_filmmaker::asset::ClipInfo {
                model_id: 1,
                clip_id: 18,
                first: 0,
                last: 149,
                fps: 30,
                class: 0,
                parts: 0,
                sound: 0,
            };
            a.project.tracks[1].insert_clip(c, 1.);
            a.actor = Some(1);
            a.t = 5.75;
            a.tl_sel = Some(TLSelection::Track(1));
            a.rotate_gizmo = true;
            a.project_panel = true;
            a.tree_open = [true; 4];
            a.sync_tree();
            a.sidebar_layout();
            a.status = "Контрольный интерфейс • Native Rust / GPU • 0.7.5".into();
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = 40;
            info.bmiHeader.biWidth = a.width;
            info.bmiHeader.biHeight = -a.height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut data = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            assert!(!bmp.is_null() && !data.is_null());
            let old = SelectObject(dc, bmp as HGDIOBJ);
            a.paint(dc);
            let l = layout(a.width, a.height, a.timeline_large);
            // The public repository intentionally omits original-game screenshots.
            // Use a clean neutral viewport for the layout-only regression proof.
            fill(dc, l.preview, LIST_BG);
            for child in [a.search, a.list] {
                let mut qr: RECT = zeroed();
                GetWindowRect(child, &mut qr);
                let mut top = POINT {
                    x: qr.left,
                    y: qr.top,
                };
                ScreenToClient(hwnd, &mut top);
                let saved = SaveDC(dc);
                SetViewportOrgEx(dc, top.x, top.y, null_mut());
                SendMessageW(
                    child,
                    WM_PRINTCLIENT,
                    dc as usize,
                    (PRF_CLIENT | PRF_ERASEBKGND) as isize,
                );
                RestoreDC(dc, saved);
            }
            GdiFlush();
            let n = (a.width * a.height * 4) as usize;
            let mut out = Vec::with_capacity(n + 54);
            out.extend(b"BM");
            out.extend((n as u32 + 54).to_le_bytes());
            out.extend([0; 4]);
            out.extend(54u32.to_le_bytes());
            out.extend(40u32.to_le_bytes());
            out.extend(a.width.to_le_bytes());
            out.extend((-a.height).to_le_bytes());
            out.extend(1u16.to_le_bytes());
            out.extend(32u16.to_le_bytes());
            out.extend([0; 4]);
            out.extend((n as u32).to_le_bytes());
            out.extend([0; 16]);
            out.extend(std::slice::from_raw_parts(data as *const u8, n));
            std::fs::write("qa/vital-075-ui.bmp", out).unwrap();
            SelectObject(dc, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(dc);
            DestroyWindow(hwnd);
            for f in [a.regular, a.small, a.bold, a.brand] {
                DeleteObject(f as HGDIOBJ);
            }
            DeleteObject(a.brush as HGDIOBJ);
        }
    }
}
#[cfg(test)]
mod native_catalog_qa {
    use super::*;
    #[test]
    #[ignore = "installed game required, hidden native window"]
    fn grouped_browser_selects_and_searches_original_assets() {
        unsafe {
            let module = GetModuleHandleW(null());
            let cls = w("VitalCatalogQA");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module,
                lpszClassName: cls.as_ptr(),
                ..zeroed()
            });
            let view = w("VitalViewport");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(viewport),
                hInstance: module,
                lpszClassName: view.as_ptr(),
                ..zeroed()
            });
            let hwnd = CreateWindowExW(
                0,
                cls.as_ptr(),
                w("Hidden resource catalog QA").as_ptr(),
                WS_POPUP,
                0,
                0,
                1200,
                800,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            assert!(!hwnd.is_null());
            let mut a = Box::new(App::new(GameRoot::detect()));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *a) as *mut App as isize);
            a.widgets(hwnd);
            assert_eq!(a.catalog.cells.len(), 2908);
            assert_eq!(
                SendMessageW(a.combo, CB_GETCOUNT, 0, 0),
                BrowserCategory::ALL.len() as isize
            );
            a.category = BrowserCategory::Transport;
            a.refresh();
            let r = a
                .browser_rows
                .iter()
                .position(|v| matches!(v,BrowserRow::Group(g) if g=="Наземный транспорт"))
                .unwrap();
            SendMessageW(a.list, LB_SETCURSEL, r, 0);
            assert!(a.open_browser_group());
            assert!(matches!(
                a.browser_rows.get(r + 1),
                Some(BrowserRow::Group(_))
            ));
            SendMessageW(a.list, LB_SETCURSEL, r, 0);
            assert!(a.open_browser_group());
            assert!(matches!(
                a.browser_rows.get(r + 1),
                Some(BrowserRow::Asset(_))
            ));
            a.category = BrowserCategory::Actors;
            SetWindowTextW(a.search, w("Томпсон").as_ptr());
            a.refresh();
            assert!(!a.filtered.is_empty());
            let row = a
                .browser_rows
                .iter()
                .position(|r| matches!(r, BrowserRow::Asset(_)))
                .unwrap();
            SendMessageW(a.list, LB_SETCURSEL, row, 0);
            a.select();
            assert!(a
                .sel
                .is_some_and(|i| a.catalog.assets[i].name.contains("Томпсон")));
            a.category = BrowserCategory::Voices;
            SetWindowTextW(a.search, w("DLG00063").as_ptr());
            a.refresh();
            assert!(!a.filtered.is_empty());
            assert!(a
                .filtered
                .iter()
                .all(|i| a.catalog.assets[*i].kind == Kind::Sound));
            DestroyWindow(hwnd);
            for f in [a.regular, a.small, a.bold, a.brand] {
                DeleteObject(f as HGDIOBJ);
            }
            DeleteObject(a.brush as HGDIOBJ);
        }
    }
}
