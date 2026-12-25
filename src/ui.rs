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
#[path = "dock_layout.rs"]
mod dock_layout;
use dock_layout::{Divider, DockDimensions, DockPreferences, PreviewAspect};
#[path = "audio_fades_dialog.rs"]
mod audio_fades_dialog;
#[path = "camera_dialog.rs"]
mod camera_dialog;
#[path = "curve_dialog.rs"]
mod curve_dialog;
#[path = "cutscene_dialog.rs"]
mod cutscene_dialog;
#[path = "dialogue_dialog.rs"]
mod dialogue_dialog;
#[path = "duration_dialog.rs"]
mod duration_dialog;
#[path = "environment_dialog.rs"]
mod environment_dialog;
#[path = "mixer_dialog.rs"]
mod mixer_dialog;
#[path = "preview.rs"]
mod preview;
#[cfg(test)]
#[path = "studio_workflow_tests.rs"]
mod studio_workflow_tests;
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
    ChangeLog,
    ImportAudio,
    RelinkAudio,
    TimelineExpand,
    ResetDockLayout,
    ToggleClassicToolbar,
    PreviewSettings,
    PreviewAspect(PreviewAspect),
    SubtitleScale(u16),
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
    PreviewEffects,
    WaterViewToggle,
    StreamToggle,
    DetailViewToggle,
    ShadowToggle,
    BloomToggle,
    FlareToggle,
    SplitTimeline,
    DeleteTimeline,
    UndoTimeline,
    RedoTimeline,
    CopyKeys,
    CamerasMenu,
    Workspace(u8),
    NativeImport,
    NativeNew,
    NativeExport,
    Mixer,
    SpatialAudio,
    ClearSpatialAudio,
    QueueAdd,
    QueueStart,
    QueueManage,
    ImportSrt,
    SubtitleEditor,
    NativeSubtitlesMenu,
    RestoreNativeSubtitles,
    ExportSrt,
    ToggleSubtitles,
    LipSync,
    LookAtActor,
    CurveEditor,
    CameraFocus,
    CameraDof(f32),
    LookAtPoint,
    PinIk,
    IkMenu,
    ClearAllIk,
    ClearLook,
    IkWeight(f32),
    IkPoint,
    ClearConstraints,
    NewCamera,
    ChooseCamera,
    CameraFree,
    CameraProgram,
    CameraSettings,
    CameraCut,
    DeleteCameraCut,
    DeleteCamera,
    CameraFov(f32),
    PasteKeys,
    DurationSettings,
    EnvironmentSettings,
    ProjectMenu,
    AnimationMenu,
    MediaMenu,
    ViewMenu,
    TransformDetails,
    ExportMovie,
    ExportAvi,
    ProjectTree,
    ResourceBrowser,
    CameraTransition(CameraInterpolation),
    TimelineZoom(f32),
    TimelineJump(bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneNode {
    Group(usize),
    Camera(u32),
    Track(usize),
}
fn scene_tree_rows(p: &Project, query: &str, open: [bool; 4]) -> Vec<(SceneNode, String)> {
    let q = query.trim().to_lowercase();
    let mut result = vec![];
    let names = ["Камеры", "Мир", "Объекты сцены", "Прочие дорожки"];
    for (group, title) in names.into_iter().enumerate() {
        let mut children = vec![];
        if group == 0 {
            for id in std::iter::once(0).chain(p.director.cameras.iter().map(|c| c.id)) {
                let name = p.director.name(id).unwrap_or("Камера");
                if q.is_empty() || name.to_lowercase().contains(&q) || "камера camera".contains(&q)
                {
                    children.push((
                        SceneNode::Camera(id),
                        format!(
                            "    {}  •  {} ключей",
                            name,
                            p.camera_keys(id).map_or(0, Vec::len)
                        ),
                    ));
                }
            }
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
struct DockDrag {
    divider: Divider,
    origin: (i32, i32),
    prefs: DockPreferences,
    dimensions: DockDimensions,
    last_resize: Instant,
}
fn divider_rect(l: &Layout, divider: Divider) -> RECT {
    match divider {
        Divider::Left => r(
            l.left.right,
            l.view.top,
            l.view.left - l.left.right,
            l.view.bottom - l.view.top,
        ),
        Divider::Right => r(
            l.view.right,
            l.view.top,
            l.right.left - l.view.right,
            l.view.bottom - l.view.top,
        ),
        Divider::Bottom => r(
            l.timeline.left,
            l.view.bottom,
            l.timeline.right - l.timeline.left,
            l.timeline.top - l.view.bottom,
        ),
    }
}
fn divider_at(l: &Layout, x: i32, y: i32) -> Option<Divider> {
    [Divider::Left, Divider::Right, Divider::Bottom]
        .into_iter()
        .find(|d| hit(divider_rect(l, *d), x, y))
}
// Shared geometry for drawing, hit-testing, and native child window placement.
#[derive(Clone, Copy)]
struct ToolbarGeometry {
    main_y: i32,
    context_y: i32,
    button_h: i32,
    main_bottom: i32,
    context_bottom: i32,
    panel_top: i32,
}
fn toolbar_geometry(classic: bool) -> ToolbarGeometry {
    if classic {
        ToolbarGeometry {
            main_y: 52,
            context_y: 96,
            button_h: 32,
            main_bottom: 90,
            context_bottom: 132,
            panel_top: 138,
        }
    } else {
        ToolbarGeometry {
            main_y: 4,
            context_y: 38,
            button_h: 28,
            main_bottom: 35,
            context_bottom: 68,
            panel_top: 74,
        }
    }
}
fn layout(w: i32, h: i32, large: bool, dock: DockPreferences) -> Layout {
    let DockDimensions {
        left,
        right,
        timeline: bottom,
    } = dock.resolve(w, h, large);
    let mid = (w - left - right - 24).max(100);
    let toolbar = toolbar_geometry(dock.classic_toolbar);
    let bh = (h - bottom - toolbar.panel_top - 35).max(100);
    let l = r(8, toolbar.panel_top, left, bh);
    let v = r(l.right + 6, toolbar.panel_top, mid, bh);
    let p = r(v.left + 2, v.top + 38, mid - 4, bh - 62);
    let ri = r(v.right + 6, toolbar.panel_top, right, bh);
    let tl = r(8, h - bottom - 24, w - 16, bottom);
    let mut buttons = vec![];
    let main = [
        (Action::Load, "Открыть карту", 124),
        (Action::ProjectMenu, "Проект ▾", 90),
        (Action::Save, "Сохранить", 96),
        (Action::Workspace(0), "◈ Сцена", 93),
        (Action::Workspace(1), "◉ Камеры", 98),
        (Action::Workspace(2), "▰ Анимация", 115),
        (Action::Workspace(3), "♫ Звук / речь", 116),
        (Action::Workspace(4), "▸ Монтаж", 105),
        (Action::Workspace(5), "▣ Экспорт", 103),
        (Action::Workspace(6), "◆ Кат-сцены", 116),
        (Action::ExportMovie, "Экспорт MP4", 125),
    ];
    let total: i32 = main.iter().map(|(_, _, n)| *n + 6).sum();
    let ratio = ((w - 18) as f32 / total as f32).min(1.);
    let mut x = 9;
    for (action, label, n) in main {
        let width = ((n + 6) as f32 * ratio).floor() as i32;
        buttons.push((
            r(x, toolbar.main_y, width - 5, toolbar.button_h),
            action,
            label,
        ));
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
        (Action::PreviewEffects, "Эффекты: вкл"),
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
        let bw = ((tl.right - tl.left - 18) / 8).clamp(64, 132);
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CameraView {
    #[default]
    Free,
    Edit,
    Program,
}

// Camera keys store horizontal FOV. A camera preview must therefore render to
// its intended aspect, not stretch the same projection across the whole panel.
// Keep whole integer ratio units (no cropped edge, no distorted projection).
fn fit_aspect(bounds: RECT, ratio: Option<(i32,i32)>) -> RECT {
    let Some((mut aw,mut ah)) = ratio.filter(|(w,h)|*w>0 && *h>0) else {return bounds;};
    let (bw,bh)=size(bounds);
    // Reduce e.g. 1920:1080 to 16:9. Unusual monitor sizes can have a
    // large coprime ratio; use the precise fractional fit in that case.
    let(mut a,mut b)=(aw,ah);while b!=0{let r=a%b;a=b;b=r;}
    aw/=a; ah/=a;
    let scale=(bw/aw).min(bh/ah);
    let (fw,fh)=if scale>0 {(aw*scale,ah*scale)} else {
        let s=(bw as f64/aw as f64).min(bh as f64/ah as f64);
        (((aw as f64*s).round() as i32).clamp(1,bw.max(1)),((ah as f64*s).round() as i32).clamp(1,bh.max(1)))
    };
    r(bounds.left+(bw-fw)/2,bounds.top+(bh-fh)/2,fw,fh)
}
fn preview_frame(bounds: RECT, view: CameraView, native_scene: bool) -> RECT {
    fit_aspect(bounds, if view == CameraView::Free {None} else {PreviewAspect::Auto.ratio(native_scene,None)})
}
fn monitor_size(hwnd: HWND) -> Option<(i32,i32)> {
    if hwnd.is_null(){return None;}
    unsafe {
        let monitor=MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST);
        let mut info:MONITORINFO=zeroed();info.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor,&mut info)==0{return None;}
        let rc=info.rcMonitor;Some((rc.right-rc.left,rc.bottom-rc.top))
    }
}
fn same_frame(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}
struct CutDrag {
    original_index: usize,
    origin: f32,
    old_time: f32,
    before: TLSnapshot,
    changed: bool,
}
struct QueueBackup {
    project: Project,
    time: f32,
    camera: vital_filmmaker::renderer::Camera,
    camera_edit: u32,
    camera_lens: vital_filmmaker::camera_shots::CameraLens,
    camera_view: CameraView,
    camera_active: Option<u32>,
    region: Option<vital_filmmaker::world_stream::RegionPlan>,
    actor: Option<usize>,
}
struct ExportState {
    queue_id: Option<u64>,
    target: vital_filmmaker::renderer::FrameTarget,
    subtitles: vital_filmmaker::dialogue::SubtitlePainter,
    worker: movie::Worker,
    preset: movie::Preset,
    total: u32,
    sent: u32,
    pending: Option<Vec<u8>>,
    ready: bool,
    camera: vital_filmmaker::renderer::Camera,
    camera_lens: vital_filmmaker::camera_shots::CameraLens,
    camera_view: CameraView,
    camera_active: Option<u32>,
    region: Option<vital_filmmaker::world_stream::RegionPlan>,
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
    // Last placed child-window rectangle in parent client coordinates. The
    // renderer and mouse coordinates always refer to this actual child frame.
    viewport_rect: Option<RECT>,
    preview_hwnd: HWND,
    export: Option<ExportState>,
    render_queue: movie::RenderQueue,
    queue_backup: Option<QueueBackup>,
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
    preview_effects: bool,
    last: Instant,
    drag: bool,
    pan: bool,
    mouse: (i32, i32),
    scrub: bool,
    world_asset: Option<Asset>,
    world_stream: Option<vital_filmmaker::world_stream::WorldStream>,
    loaded_region: Option<vital_filmmaker::world_stream::RegionPlan>,
    loaded_complete: bool,
    stream_eye: Option<([f32; 3], Instant)>,
    stream_enabled: bool,
    actor: Option<usize>,
    drag_axis: Option<GizmoHandle>,
    rotate_gizmo: bool,
    tl_view: TimelineView,
    timeline_open: [bool; 6],
    timeline_large: bool,
    dock: DockPreferences,
    dock_drag: Option<DockDrag>,
    dock_hover: Option<Divider>,
    tl_sel: Option<TLSelection>,
    tl_drag: Option<TLDrag>,
    timeline_pan: Option<(i32, f32, bool)>,
    seek_dirty: bool,
    tl_history: Vec<TLSnapshot>,
    tl_redo: Vec<TLSnapshot>,
    tl_multi: Vec<TLSelection>,
    camera_edit: u32,
    camera_view: CameraView,
    camera_active: Option<u32>,
    cut_sel: Option<usize>,
    cut_drag: Option<CutDrag>,
    dirty_since_save: bool,
    saved_project_digest: Option<u64>,
    workspace: u8,
    key_clipboard: vital_filmmaker::editing::KeyClipboard,
    autosave_dirty: bool,
    autosave_at: Instant,
    audio_cache_dirty: bool,
    audio_clip_cache: Vec<vital_filmmaker::audio::AudioTrack>,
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
    ik_pick: Option<(usize, usize)>,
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
            viewport_rect: None,
            preview_hwnd: null_mut(),
            export: None,
            render_queue: Default::default(),
            queue_backup: None,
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
            preview_effects: true,
            last: Instant::now(),
            drag: false,
            pan: false,
            mouse: (0, 0),
            scrub: false,
            world_asset: None,
            world_stream: None,
            loaded_region: None,
            loaded_complete: false,
            stream_eye: None,
            stream_enabled: true,
            actor: None,
            drag_axis: None,
            rotate_gizmo: false,
            tl_view: TimelineView::default(),
            timeline_open: [false, true, true, true, true, true],
            timeline_large: false,
            dock: DockPreferences::load(),
            dock_drag: None,
            dock_hover: None,
            tl_sel: None,
            tl_drag: None,
            timeline_pan: None,
            seek_dirty: false,
            tl_history: vec![],
            tl_redo: vec![],
            tl_multi: vec![],
            camera_edit: 0,
            camera_view: CameraView::Free,
            camera_active: None,
            cut_sel: None,
            cut_drag: None,
            dirty_since_save: false,
            saved_project_digest: None,
            workspace: 0,
            key_clipboard: Default::default(),
            autosave_dirty: false,
            autosave_at: Instant::now(),
            audio_cache_dirty: true,
            audio_clip_cache: vec![],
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
            ik_pick: None,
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
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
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
            .or_else(|| self.tl_sel.and_then(|s| s.track()).map(SceneNode::Track))
            .or_else(|| {
                matches!(self.tl_sel, Some(TLSelection::Camera(_)))
                    .then_some(SceneNode::Camera(self.camera_edit))
            });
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
            SceneNode::Camera(id) => {
                self.choose_camera(id);
                self.tl_sel = self
                    .camera_keys()
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| (a.t - self.t).abs().total_cmp(&(b.t - self.t).abs()))
                    .map(|(i, _)| TLSelection::Camera(i));
                self.viewport_dirty = true;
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
        self.cut_sel = None;
        self.tl_multi.clear();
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
                    self.viewport_dirty = true;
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
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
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
        self.sidebar_layout();
        self.sync_preview_viewport();
    }
    unsafe fn relayout_dock(&mut self, hwnd: HWND) {
        self.hovered = None;
        self.sidebar_layout();
        self.sync_preview_viewport();
        self.tl_view.scroll = self.tl_view.scroll.min(
            self.timeline_rows()
                .len()
                .saturating_sub(self.rows_visible()),
        );
        self.inspector_scroll = self.inspector_scroll.min(self.inspector_max_scroll(
            layout(self.width, self.height, self.timeline_large, self.dock).right,
        ));
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn finish_dock_layout(&mut self, hwnd: HWND) {
        self.relayout_dock(hwnd);
        self.status = match self.dock.save() {
            Ok(()) => "Размеры панелей сохранены · двойной щелчок по разделителю — сброс".into(),
            Err(e) => format!("Размеры изменены; не удалось сохранить: {e}"),
        };
    }
    unsafe fn start_dock_drag(&mut self, hwnd: HWND, divider: Divider, x: i32, y: i32) {
        self.dock_hover = Some(divider);
        self.dock_drag = Some(DockDrag {
            divider,
            origin: (x, y),
            prefs: self.dock,
            dimensions: self
                .dock
                .resolve(self.width, self.height, self.timeline_large),
            last_resize: Instant::now() - std::time::Duration::from_millis(100),
        });
        SetCapture(hwnd);
        SetCursor(LoadCursorW(
            null_mut(),
            if divider == Divider::Bottom {
                IDC_SIZENS
            } else {
                IDC_SIZEWE
            },
        ));
    }
    unsafe fn drag_dock(&mut self, hwnd: HWND, x: i32, y: i32, force: bool) {
        let Some(drag) = self.dock_drag.as_mut() else {
            return;
        };
        if !force && drag.last_resize.elapsed().as_millis() < 45 {
            return;
        }
        drag.last_resize = Instant::now();
        let delta = if drag.divider == Divider::Bottom {
            y - drag.origin.1
        } else {
            x - drag.origin.0
        };
        let next = drag.prefs.with_drag(
            drag.dimensions,
            drag.divider,
            delta,
            self.width,
            self.height,
        );
        let divider = drag.divider;
        if next != self.dock || (divider == Divider::Bottom && self.timeline_large) {
            if divider == Divider::Bottom {
                self.timeline_large = false;
            }
            self.dock = next;
            self.relayout_dock(hwnd);
        }
    }
    fn preview_frame_rect(&self, bounds: RECT) -> RECT {
        if self.dock.preview_aspect == PreviewAspect::Auto {
            return preview_frame(bounds,self.camera_view,self.project.native_scene.is_some());
        }
        fit_aspect(bounds,self.dock.preview_aspect.ratio(self.project.native_scene.is_some(),monitor_size(self.viewport)))
    }
    unsafe fn sync_preview_viewport(&mut self) {
        if self.viewport.is_null() {
            return;
        }
        let parent = GetParent(self.viewport);
        // Some isolated renderer QA fixtures supply a standalone HWND.
        // Never reposition those external/test windows as UI children.
        if parent.is_null() {
            return;
        }
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
        let desired = self.preview_frame_rect(l.preview);
        let (ww, hh) = size(desired);
        let changed = self
            .viewport_rect
            .is_none_or(|old| !same_frame(old, desired));
        if changed {
            if MoveWindow(self.viewport, desired.left, desired.top, ww, hh, 1) == 0 {
                return;
            }
            if self.drag {
                if let Some(old) = self.viewport_rect {
                    // Program -> free camera on orbit/pan/look can expand the
                    // viewport mid-drag. Express the previous mouse position
                    // in the new child coordinates to prevent a camera jump.
                    self.mouse.0 += old.left - desired.left;
                    self.mouse.1 += old.top - desired.top;
                }
            }
            self.viewport_rect = Some(desired);
            InvalidateRect(parent, &l.preview, 0);
            self.viewport_dirty = true;
        }
        if let Some(g) = self.renderer.as_mut() {
            let (ww, hh) = (ww.max(1) as u32, hh.max(1) as u32);
            if (g.width, g.height) != (ww, hh) {
                if let Err(e) = g.resize_backbuffer(ww, hh) {
                    self.status = format!("GPU resize: {e}");
                } else {
                    self.viewport_dirty = true;
                }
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
    unsafe fn load(&mut self, a: Asset, reset: bool) -> bool {
        let replacing = reset
            && (self.world_asset.is_some()
                || !self.project.camera.is_empty()
                || !self.project.director.cameras.is_empty()
                || self.project.native_scene.is_some());
        if replacing {
            let owner = GetParent(self.viewport);
            if !self.confirm_project_change(
                owner,
                "Смена карты сбрасывает постановочные камеры и склейки текущей сцены.",
            ) {
                return false;
            }
            if MessageBoxW(owner,w("Заменить мир и сбросить постановочные камеры? Это отдельная операция, отменить её на таймлайне нельзя.").as_ptr(),w("Смена карты").as_ptr(),MB_YESNO|MB_ICONWARNING)!=IDYES{return false;}
        }
        let Some(ref g) = self.game else { return false };
        let Some(rel) = a.relative.as_deref() else {
            self.status = "У ресурса нет LV2".into();
            return false;
        };
        if !matches!(a.kind, Kind::Cell | Kind::Level) {
            self.status = "Для открытия сцены выберите клетку или LV2.".into();
            return false;
        }
        let now = Instant::now();
        self.status = format!("Чтение {rel}…");
        let loaded = if a.kind == Kind::Cell {
            a.key
                .strip_prefix("smid:")
                .and_then(|v| v.parse().ok())
                .map(|id| {
                    world::load_region_with_layout(g, &self.catalog.cells, id, 1)
                        .map(|(s, l)| (s, Some(l)))
                })
                .unwrap_or_else(|| world::load_level(g, rel).map(|s| (s, None)))
        } else {
            world::load_level(g, rel).map(|s| (s, None))
        };
        match loaded {
            Ok((scene, provenance)) => {
                let l = layout(self.width, self.height, self.timeline_large, self.dock);
                // Map reset always returns to the full-frame working camera.
                // Otherwise allocate the intended composition from the start.
                let frame = if reset {
                    l.preview
                } else {
                    self.preview_frame_rect(l.preview)
                };
                let (ww, hh) = size(frame);
                match Renderer::new(
                    DxHwnd(self.viewport),
                    ww.max(1) as u32,
                    hh.max(1) as u32,
                    &scene,
                ) {
                    Ok(mut d) => {
                        d.environment = self.project.environment;
                        let sky_error = d.load_sky(g).err();
                        d.preview_effects = self.preview_effects;
                        if !reset {
                            if let Some(source) = self
                                .project
                                .native_scene
                                .as_ref()
                                .and_then(|n| n.source_name.as_deref())
                                .and_then(|name| {
                                    self.catalog
                                        .scenes
                                        .iter()
                                        .find(|spec| spec.name.eq_ignore_ascii_case(name))
                                })
                            {
                                d.set_native_hidden_pids(&source.hidden);
                            }
                        }
                        d.load_placed(g, &self.catalog, &scene);
                        let complete = provenance.as_ref().is_none_or(|l| l.complete());
                        if let Some(layout) = provenance {
                            let _ = d.seed_region_layout(g, &scene, layout);
                        }
                        if reset {
                            d.set_camera_lens(Default::default());
                        } else {
                            match self.camera_view {
                                CameraView::Program => {
                                    if let Some(sample) = self.project.directed_sample(self.t) {
                                        d.camera.apply(&sample.pose);
                                        d.set_camera_lens(sample.lens);
                                        self.camera_active = Some(sample.camera_id);
                                    } else {
                                        d.set_camera_lens(
                                            self.project.director.lens(0).unwrap_or_default(),
                                        );
                                        self.camera_active = None;
                                    }
                                }
                                CameraView::Edit => {
                                    if let Some(k) =
                                        self.project.sample_camera(self.camera_edit, self.t)
                                    {
                                        d.camera.apply(&k);
                                        self.camera_active = Some(self.camera_edit);
                                    } else {
                                        self.camera_view = CameraView::Free;
                                        self.camera_active = None;
                                    }
                                    d.set_camera_lens(
                                        self.project
                                            .director
                                            .lens(self.camera_edit)
                                            .unwrap_or_default(),
                                    );
                                }
                                CameraView::Free => {
                                    if let Some(old) = self.renderer.as_ref() {
                                        d.camera = old.camera.clone();
                                        d.set_camera_lens(old.camera_lens);
                                    } else {
                                        d.set_camera_lens(
                                            self.project
                                                .director
                                                .lens(self.camera_edit)
                                                .unwrap_or_default(),
                                        );
                                    }
                                }
                            }
                            self.viewport_dirty = true;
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
                        self.world_stream = None;
                        self.loaded_region = None;
                        self.loaded_complete = complete;
                        self.stream_eye = None;
                        if let Some(id) = a
                            .key
                            .strip_prefix("smid:")
                            .and_then(|v| v.parse::<u16>().ok())
                        {
                            if let Ok(index) = vital_filmmaker::world_stream::WorldIndex::new(
                                &self.catalog.cells,
                                id,
                            ) {
                                if let Ok(plan) = index.plan_focus(id) {
                                    if let Ok(mut stream) =
                                        vital_filmmaker::world_stream::WorldStream::new(
                                            g.clone(),
                                            index,
                                        )
                                    {
                                        let _ = stream.mark_loaded(plan.clone());
                                        self.loaded_region = Some(plan);
                                        self.world_stream = Some(stream);
                                    }
                                }
                            }
                        }
                        if reset {
                            self.project
                                .tracks
                                .retain(|t| !matches!(t.kind, Kind::Cell | Kind::Level));
                            self.project.camera.clear();
                            self.project.director = Default::default();
                            self.project.native_scene = None;
                            self.camera_edit = 0;
                            self.camera_view = CameraView::Free;
                            self.camera_active = None;
                            self.tl_history.clear();
                            self.tl_redo.clear();
                            self.tl_sel = None;
                            self.tl_multi.clear();
                            self.cut_sel = None;
                            self.key_clipboard = Default::default();
                            self.dirty_since_save = true;
                            self.autosave_dirty = true;
                            self.project.add(&a, 0.);
                            if let Some(t) = self.project.tracks.last_mut() {
                                t.end = self.project.duration;
                            }
                            self.t = 0.;
                            self.playing = false;
                        }
                        self.sync_preview_viewport();
                        self.restore_actors();
                        self.sync_tree();
                        self.viewport_dirty = true;
                        true
                    }
                    Err(e) => {
                        self.status = format!("D3D9: {e}");
                        false
                    }
                }
            }
            Err(e) => {
                self.status = format!("LV2: {e}");
                false
            }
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
        self.viewport_dirty = true;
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
    fn scene_smid(&self) -> Option<u16> {
        self.world_asset
            .as_ref()?
            .key
            .strip_prefix("smid:")?
            .parse()
            .ok()
    }
    unsafe fn open_native_scene(&mut self, hwnd: HWND) {
        let Some(g) = self.game.as_ref() else {
            return;
        };
        let locator = vital_filmmaker::cutscene_smid::SceneLocator::new(g);
        let menu = CreatePopupMenu();
        for (i, scene) in self.catalog.scenes.iter().enumerate() {
            let location = locator
                .locate(scene, &self.catalog.cells)
                .map(|l| format!("SMID {}", l.smid))
                .unwrap_or_else(|_| "клетка не установлена".into());
            AppendMenuW(
                menu,
                MF_STRING,
                i + 1,
                w(&format!(
                    "SCENE-{} · {} · {:.1} с · {} актёров",
                    scene.name,
                    location,
                    scene.duration(),
                    scene.actors.len()
                ))
                .as_ptr(),
            );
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
        let Some(spec) = choice
            .checked_sub(1)
            .and_then(|i| self.catalog.scenes.get(i as usize))
            .cloned()
        else {
            return;
        };
        self.open_native_spec(hwnd, spec);
    }
    unsafe fn open_native_spec(&mut self, hwnd: HWND, spec: vital_filmmaker::cutscene::SceneSpec) {
        use vital_filmmaker::{
            asset::ClipInfo,
            cutscene,
            project::{
                actor_fingerprint, AnimationSegment, NativeSceneInfo, OriginalSceneActor,
                TransformKey,
            },
        };
        let Some(g) = self.game.clone() else {
            return;
        };
        let loc = match vital_filmmaker::cutscene_smid::SceneLocator::new(&g)
            .locate(&spec, &self.catalog.cells)
        {
            Ok(l) => l,
            Err(e) => {
                self.status = format!("SCENE-{}: {e}", spec.name);
                return;
            }
        };
        let smid = loc.smid;
        let Some(cell) = self.catalog.cells.iter().find(|c| c.smid == smid) else {
            self.status = format!("SCENE-{}: клетка SMID {smid} отсутствует", spec.name);
            return;
        };
        let Some(world_asset) = self
            .catalog
            .assets
            .iter()
            .find(|a| a.kind == Kind::Cell && a.key == format!("smid:{smid}"))
            .cloned()
        else {
            self.status = format!("SCENE-{}: ресурс SMID {smid} отсутствует", spec.name);
            return;
        };
        let anchor = cutscene::SceneAnchor::for_cell(cell, cell);
        let location_label = loc.evidence.label();
        let keys = match cutscene::import_native_camera(&g, &spec, anchor) {
            Ok(k) => k,
            Err(e) => {
                self.status = format!("RF2-камера: {e}");
                return;
            }
        };
        let mut p = Project::default();
        p.name = format!("SCENE-{}", spec.name);
        p.fps = spec.fps;
        p.duration = spec.duration().max(1. / spec.fps.max(1) as f32);
        p.duration_locked = true;
        p.add(&world_asset, 0.);
        if let Some(t) = p.tracks.last_mut() {
            t.end = p.duration;
        }
        p.camera = keys;
        let subtitle_error = match cutscene::read_native_subtitles(&g, &spec) {
            Ok(track) => {
                p.burn_subtitles = !track.cues.is_empty();
                p.subtitles = track;
                None
            }
            Err(e) => Some(e.to_string()),
        };
        if let Some(clip) = spec
            .sound
            .as_deref()
            .and_then(|rel| vital_filmmaker::audio::AudioClip::game(&g, rel).ok())
        {
            p.add_audio(clip, format!("Саундтрек SCENE-{}", spec.name), 0.);
        }
        let mut originals = vec![];
        let mut unsupported = vec![];
        for rel in &spec.actors {
            let Some(asset) = self
                .catalog
                .assets
                .iter()
                .find(|a| {
                    a.kind == Kind::Model
                        && a.relative
                            .as_deref()
                            .is_some_and(|x| x.eq_ignore_ascii_case(rel))
                })
                .cloned()
            else {
                unsupported.push(rel.clone());
                continue;
            };
            let tape = std::fs::read(g.0.join(rel))
                .and_then(|b| vital_filmmaker::rf2::PoseTape::read(&b))
                .ok()
                .filter(|t| t.frames() > 0);
            let yaw = anchor.rotation as f32 * 90.;
            let mut tr = ActorTransform {
                position: anchor.offset,
                yaw,
                ..Default::default()
            };
            let mut actor_keys = vec![];
            if let Some(tape) = tape.as_ref() {
                if let Some(index) = tape
                    .bone_info()
                    .iter()
                    .position(|(n, _)| n.eq_ignore_ascii_case("PORT_ZERO"))
                {
                    for f in spec.first..=spec.last {
                        let clamped = f.min(tape.frames() - 1);
                        if let Ok((_, bones)) = tape.evaluate(clamped, false, &[]) {
                            let z = bones[index][3];
                            let (sn, cs) = yaw.to_radians().sin_cos();
                            let position = [
                                anchor.offset[0] - z[0] * cs - z[2] * sn,
                                anchor.offset[1] - z[1],
                                anchor.offset[2] + z[0] * sn - z[2] * cs,
                            ];
                            actor_keys.push(TransformKey {
                                t: (f - spec.first) as f32 / spec.fps as f32,
                                transform: ActorTransform {
                                    position,
                                    yaw,
                                    ..Default::default()
                                },
                            });
                        }
                    }
                    if let Some(k) = actor_keys.first() {
                        tr = k.transform.clone();
                    }
                }
            }
            let id = p.add_actor(&asset, 0., tr);
            p.tracks[id].actor_keys = actor_keys;
            if let Some(tape) = tape {
                let clip = ClipInfo {
                    model_id: 0,
                    clip_id: 0,
                    first: spec.first.min(tape.frames() - 1),
                    last: spec.last.min(tape.frames() - 1),
                    fps: spec.fps as u16,
                    class: 0,
                    parts: 0,
                    sound: 0,
                };
                p.tracks[id].animation = Some(clip.clone());
                p.tracks[id].segments = vec![AnimationSegment {
                    start: 0.,
                    end: p.duration,
                    clip,
                    source_in: 0.,
                    rate: 1.,
                    repeat: false,
                }];
            }
            originals.push(OriginalSceneActor {
                uid: p.tracks[id].rig.uid,
                relative: rel.clone(),
                fingerprint: actor_fingerprint(&p.tracks[id]),
            });
        }
        if !unsupported.is_empty() {
            self.status = format!(
                "Нативная сцена содержит {} неподдерживаемых RF2; импорт не изменил текущий проект",
                unsupported.len()
            );
            return;
        }
        let mut original_particles = vec![];
        let particle_cues = cutscene::read_native_particle_cues(&g, &spec).unwrap_or_default();
        let library = vital_filmmaker::particle::ParticleLibrary::new(&g.0).ok();
        for imported in particle_cues {
            let cue = imported.cue;
            let Some(asset) = self
                .catalog
                .assets
                .iter()
                .find(|a| {
                    a.kind == Kind::Particle
                        && a.relative
                            .as_deref()
                            .is_some_and(|r| r.eq_ignore_ascii_case(&imported.relative))
                })
                .cloned()
            else {
                continue;
            };
            // Native event basis is row-vector right/up/forward. Convert to scene basis, then Euler Rx*Ry*Rz.
            let k = anchor.to_editor(vital_filmmaker::project::CameraKey {
                t: 0.,
                position: cue.position_cm,
                forward: cue.forward,
                up: Some(cue.up),
                hfov_deg: 60.,
                ..Default::default()
            });
            let f = k.forward;
            let u = k.up.unwrap();
            let x = [
                u[1] * f[2] - u[2] * f[1],
                u[2] * f[0] - u[0] * f[2],
                u[0] * f[1] - u[1] * f[0],
            ];
            let yaw = (-x[2]).clamp(-1., 1.).asin().to_degrees();
            let roll = x[1].atan2(x[0]).to_degrees();
            let pitch = u[2].atan2(f[2]).to_degrees();
            let start = (cue.frame.saturating_sub(spec.first)) as f32 / spec.fps.max(1) as f32;
            let id = p.add_actor(
                &asset,
                start,
                ActorTransform {
                    position: k.position,
                    yaw,
                    pitch,
                    roll,
                    ..Default::default()
                },
            );
            let duration = library
                .as_ref()
                .and_then(|l| l.load(&imported.relative).ok())
                .map(|e| e.duration)
                .unwrap_or((p.duration - start).max(0.01));
            p.tracks[id].end = (start + duration).min(p.duration);
            original_particles.push(vital_filmmaker::project::OriginalSceneParticle {
                uid: p.tracks[id].rig.uid,
                id: cue.id,
                fingerprint: actor_fingerprint(&p.tracks[id]),
            });
        }
        p.native_scene = Some(NativeSceneInfo {
            source_name: Some(spec.name.clone()),
            smid,
            first: spec.first,
            fps: spec.fps,
            original_actors: originals,
            original_particles,
        });
        if !self.confirm_project_change(
            hwnd,
            &format!(
                "Открыть SCENE-{} в отдельном проекте? Клетка SMID {} ({})",
                spec.name, smid, location_label
            ),
        ) {
            return;
        }
        let old_project = std::mem::replace(&mut self.project, p);
        let old_view = (
            self.camera_edit,
            self.camera_view,
            self.camera_active,
            self.t,
        );
        self.t = 0.;
        self.stop_playback();
        self.camera_edit = 0;
        self.camera_view = CameraView::Program;
        self.camera_active = None;
        // load constructs the new renderer first. If map creation fails,
        // leave the previous scene/project and file selection intact.
        if !self.load(world_asset, false) {
            self.project = old_project;
            (
                self.camera_edit,
                self.camera_view,
                self.camera_active,
                self.t,
            ) = old_view;
            self.status = format!("{} · текущий проект сохранён", self.status);
            return;
        }
        self.file = None;
        self.tl_history.clear();
        self.tl_redo.clear();
        self.tl_multi.clear();
        self.tl_sel = None;
        self.cut_sel = None;
        self.cut_drag = None;
        self.key_clipboard = Default::default();
        self.autosave_at = Instant::now();
        self.autosave_dirty = true;
        self.dirty_since_save = true;
        self.saved_project_digest = None;
        self.workspace = 6;
        self.seek_dirty = true;
        self.apply_time();
        let missing = self
            .renderer
            .as_ref()
            .map(|r| {
                self.project
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| t.actor.is_some() && !r.has_scene_object(*i))
                    .count()
            })
            .unwrap_or(0);
        self.status = format!(
            "SCENE-{} · SMID {} ({}) · {} RF2 · отсутствуют объекты: {}",
            spec.name,
            smid,
            location_label,
            spec.actors.len(),
            missing
        );
        if let Some(e) = subtitle_error {
            self.status.push_str(&format!(" · Ошибка субтитров: {e}"));
        } else {
            self.status.push_str(&format!(" · Субтитры: {}", self.project.subtitles.cues.len()));
        }
        self.sync_tree();
    }
    unsafe fn open_native_export(&mut self, hwnd: HWND) {
        let Some(smid) = self.scene_smid() else {
            self.status = "Выберите клетку для нативной кат-сцены".into();
            return;
        };
        let (id, source) = if let Some(meta) = self.project.native_scene.as_ref() {
            (
                meta.source_name
                    .as_ref()
                    .map(|n| format!("{n}_EDIT"))
                    .unwrap_or("CUSTOM".into()),
                meta.source_name
                    .as_ref()
                    .map(|n| format!("Оригинал SCENE-{n}: события и совместимые ресурсы сохранены"))
                    .unwrap_or("Новая сцена".into()),
            )
        } else {
            (
                "CUSTOM".into(),
                "Новая сцена на основе текущего проекта".into(),
            )
        };
        if let Err(e) = cutscene_dialog::open(hwnd, &id, smid, self.project.fps, &source) {
            self.status = e;
        }
    }
    unsafe fn export_native_scene(&mut self, hwnd: HWND, request: cutscene_dialog::ExportRequest) {
        use vital_filmmaker::{cutscene, cutscene_actor, project::actor_fingerprint};
        let saved_lens = self
            .renderer
            .as_ref()
            .map(|g| g.camera_lens)
            .unwrap_or_default();
        let (Some(game), Some(origin), Some(saved_camera)) = (
            self.game.clone(),
            self.scene_smid(),
            self.renderer.as_ref().map(|g| g.camera.clone()),
        ) else {
            self.status = "Требуется исходная игровая клетка".into();
            return;
        };
        let p = self.project.clone();
        let source = p
            .native_scene
            .as_ref()
            .and_then(|m| m.source_name.as_ref())
            .and_then(|name| self.catalog.scenes.iter().find(|s| &s.name == name))
            .cloned();
        let Some(center) = self.catalog.cells.iter().find(|c| c.smid == origin) else {
            return;
        };
        let Some(target) = self.catalog.cells.iter().find(|c| c.smid == request.smid) else {
            self.status = "SMID отсутствует в оригинальном WORLD.MAP".into();
            return;
        };
        let anchor = cutscene::SceneAnchor::for_cell(target, center);
        let custom_subtitles = p.burn_subtitles && !p.subtitles.cues.is_empty()
            && !source.as_ref().and_then(|s| cutscene::read_native_subtitles(&game, s).ok())
                .is_some_and(|track| track == p.subtitles);
        if custom_subtitles
            || p.director.main_lens.dof_strength > 0.
            || p.director.cameras.iter().any(|c| c.lens.dof_strength > 0.)
        {
            if MessageBoxW(hwnd,w("DOF и изменённые субтитры относятся к FilmMaker/MP4 и не записываются в RF2. Оригинальные события субтитров сохраняются. Продолжить экспорт?").as_ptr(),w("Нативная кат-сцена").as_ptr(),MB_YESNO|MB_ICONINFORMATION)!=IDYES{return}
        }
        let mut settings = match source.as_ref() {
            Some(s) => match cutscene::NativeSceneSettings::from_spec(&game, s) {
                Ok(v) => v,
                Err(e) => {
                    self.status = format!("CUTSCENE.TXT: {e}");
                    return;
                }
            },
            None => cutscene::NativeSceneSettings::default(),
        };
        settings.fps = request.fps;
        settings.first = p.native_scene.as_ref().map(|m| m.first).unwrap_or(1);
        let intervals = (p.duration * request.fps as f32).round().max(1.);
        if !intervals.is_finite()
            || intervals > 4094.
            || settings.first as u32 + intervals as u32 + 1 > 4095
        {
            self.status = "RF2: максимум 4095 кадров. Сократите длительность или FPS.".into();
            return;
        }
        let count = intervals as usize + 1;
        let total_frames = settings.first as u16 + count as u16;
        let last = total_frames - 1;
        let same_original = p
            .native_scene
            .as_ref()
            .is_some_and(|m| m.smid == request.smid && m.fps == request.fps)
            && source
                .as_ref()
                .is_some_and(|s| (s.duration() - p.duration).abs() < 0.0001);
        let mut replaced_ids = vec![];
        let mut particle_cues = vec![];
        if let Some(meta) = p.native_scene.as_ref() {
            for o in &meta.original_particles {
                if !p
                    .tracks
                    .iter()
                    .any(|t| t.rig.uid == o.uid && t.kind == Kind::Particle)
                {
                    replaced_ids.push(o.id);
                    settings.event_definitions.remove(&o.id);
                }
            }
        }
        let mut next_event = settings
            .event_definitions
            .keys()
            .copied()
            .max()
            .unwrap_or(9999)
            .max(9999)
            .saturating_add(1);
        for t in p.tracks.iter().filter(|t| t.kind == Kind::Particle) {
            let original = p
                .native_scene
                .as_ref()
                .and_then(|m| m.original_particles.iter().find(|o| o.uid == t.rig.uid));
            if same_original && original.is_some_and(|o| o.fingerprint == actor_fingerprint(t)) {
                continue;
            }
            if !t.actor_keys.is_empty() || t.rig.binding.is_some() {
                self.status=format!("{}: нативный PPR активируется один раз в фиксированной точке. Анимация эмиттера не поддерживается.",t.name);
                return;
            }
            let Some(tr) = t.actor.as_ref() else {
                self.status = format!("{}: нет координат PPR", t.name);
                return;
            };
            let Some(rel) = t
                .relative
                .as_deref()
                .filter(|v| vital_filmmaker::asset::safe_relative(v))
            else {
                self.status = "Не указан оригинальный PPR".into();
                return;
            };
            let normalized = rel.replace('\\', "/");
            let lower = normalized.to_ascii_lowercase();
            if !lower.starts_with("particles/")
                || !lower.ends_with(".ppr")
                || normalized.contains([';', '\r', '\n'])
            {
                self.status = format!("Неверный игровой PPR: {rel}");
                return;
            }
            let frame =
                settings.first as u32 + (t.start * request.fps as f32).round().max(0.) as u32;
            if frame <= settings.first as u32 || frame > last as u32 {
                self.status = format!(
                    "{}: событие PPR должно начинаться после первого кадра и до конца сцены",
                    t.name
                );
                return;
            }
            let eid = if let Some(o) = original {
                replaced_ids.push(o.id);
                o.id
            } else {
                let v = next_event;
                next_event = next_event.saturating_add(1);
                v
            };
            settings.event_definitions.insert(
                eid,
                format!(
                    "PARTICLES;{}",
                    normalized[10..normalized.len() - 4].replace('/', "\\")
                ),
            );
            let forward = vital_filmmaker::renderer::transform_direction(tr, [0., 0., 1.]);
            let up = vital_filmmaker::renderer::transform_direction(tr, [0., 1., 0.]);
            particle_cues.push(cutscene::NativeParticleCue {
                id: eid,
                frame: frame as u16,
                position_cm: anchor.native_point(tr.position),
                forward: anchor.native_direction(forward),
                up: anchor.native_direction(up),
            });
        }
        let events = if !particle_cues.is_empty() || !replaced_ids.is_empty() {
            match cutscene::write_native_events_edit(
                &game,
                source.as_ref(),
                last,
                &particle_cues,
                &replaced_ids,
            ) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.status = format!("EVENTS.RF2: {e}");
                    return;
                }
            }
        } else {
            None
        };
        struct Bake {
            id: usize,
            name: String,
            source: Vec<u8>,
            skin: std::collections::BTreeMap<String, String>,
            bones: usize,
            poses: Vec<Vec<cutscene_actor::BoneMatrix>>,
        }
        let mut ready = Vec::<cutscene::NativeActorFile>::new();
        let mut bakes = Vec::<Bake>::new();
        let mut sample_bytes = 0usize;
        let mut prepare_error = None;
        for (i, t) in p
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.actor.is_some() && matches!(t.kind, Kind::Sid | Kind::Model))
        {
            let original = p
                .native_scene
                .as_ref()
                .and_then(|m| m.original_actors.iter().find(|a| a.uid == t.rig.uid));
            let keep = original.is_some_and(|o| {
                o.fingerprint == actor_fingerprint(t)
                    && vital_filmmaker::asset::safe_relative(&o.relative)
                    && source.as_ref().is_some_and(|s| {
                        s.actors.iter().any(|a| a.eq_ignore_ascii_case(&o.relative))
                    })
            }) && p
                .native_scene
                .as_ref()
                .is_some_and(|m| m.smid == request.smid && m.fps == request.fps)
                && source
                    .as_ref()
                    .is_some_and(|s| (s.duration() - p.duration).abs() < 0.0001);
            let name = original
                .and_then(|o| {
                    std::path::Path::new(&o.relative)
                        .file_name()
                        .map(|v| v.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| format!("ACTOR_{}.RF2", t.rig.uid));
            if keep {
                match std::fs::read(game.0.join(&original.unwrap().relative)) {
                    Ok(data) => ready.push(cutscene::NativeActorFile { name, data }),
                    Err(e) => {
                        prepare_error = Some(format!("{}: {e}", t.name));
                        break;
                    }
                }
                continue;
            }
            let info = self
                .renderer
                .as_ref()
                .unwrap()
                .native_actor_bake_info(i, t, p.duration);
            let (model, bones) = match info {
                Ok(v) => v,
                Err(e) => {
                    prepare_error = Some(e.to_string());
                    break;
                }
            };
            sample_bytes =
                sample_bytes.saturating_add(count.saturating_mul(bones).saturating_mul(64));
            if sample_bytes > 128 * 1024 * 1024 {
                prepare_error=Some("Слишком много кадров костей для одного нативного экспорта (128 МиБ). Сократите сцену.".into());
                break;
            }
            let data = match std::fs::read(game.0.join(&model.rf2)) {
                Ok(v) => v,
                Err(e) => {
                    prepare_error = Some(e.to_string());
                    break;
                }
            };
            let skin = match cutscene_actor::read_skin_map(&game, model.skin.as_deref()) {
                Ok(v) => v,
                Err(e) => {
                    prepare_error = Some(e.to_string());
                    break;
                }
            };
            bakes.push(Bake {
                id: i,
                name,
                source: data,
                skin,
                bones,
                poses: Vec::with_capacity(count),
            });
        }
        if let Some(e) = prepare_error {
            self.status = format!("Нативный экспорт: {e}");
            return;
        }
        self.playing = false;
        self.audio.stop();
        self.preview_end = None;
        SetCursor(LoadCursorW(null_mut(), IDC_WAIT));
        let mut camera_samples = Vec::with_capacity(count);
        let result = (|| -> std::io::Result<cutscene::NativePackage> {
            for i in 0..count {
                let time = (i as f32 / request.fps as f32).min(p.duration);
                let mut key = p.sample(time).unwrap_or_else(|| saved_camera.key(time));
                key.t = i as f32 / request.fps as f32;
                camera_samples.push(key);
                if !bakes.is_empty() {
                    let g = self.renderer.as_mut().unwrap();
                    movie::sample_pose(g, &p, time, &saved_camera)?;
                    for actor in &mut bakes {
                        let mut pose = Vec::with_capacity(actor.bones);
                        for bone in 0..actor.bones {
                            let m = g.bone_matrix(actor.id, bone).ok_or_else(|| {
                                std::io::Error::other(format!(
                                    "{}: кость {} отсутствует в кадре {}",
                                    actor.name, bone, i
                                ))
                            })?;
                            pose.push(cutscene_actor::native_bone_matrix(&anchor, m));
                        }
                        actor.poses.push(pose);
                    }
                }
                if i % 48 == 0 {
                    self.status = format!("Нативная кат-сцена: запись поз {}/{}", i + 1, count);
                    InvalidateRect(hwnd, null(), 0);
                    UpdateWindow(hwnd);
                }
            }
            for actor in bakes {
                ready.push(cutscene_actor::bake_actor(
                    &actor.name,
                    &actor.source,
                    settings.first,
                    total_frames,
                    &actor.poses,
                    &actor.skin,
                )?);
            }
            let audio = movie::timeline_audio_with_fallback(&p, Some(&saved_camera.key(0.)));
            let wav = if audio.is_empty() {
                None
            } else {
                Some(vital_filmmaker::audio::native_cutscene_wav(
                    &game,
                    &audio,
                    (count - 1) as f64 / request.fps as f64,
                )?)
            };
            cutscene::export_native(
                &game,
                &request
                    .output
                    .join(format!("VITAL-SCENE-{}", request.name.to_ascii_uppercase())),
                cutscene::NativeExportRequest {
                    name: &request.name,
                    anchor,
                    settings: &settings,
                    source: source.as_ref(),
                    preserve_original_actors: false,
                    preserve_original_sound: false,
                    editor_samples: &camera_samples,
                    actors: &ready,
                    events_rf2: events.as_deref(),
                    sound_wav: wav.as_deref(),
                },
            )
        })();
        SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
        if let Some(g) = self.renderer.as_mut() {
            g.camera = saved_camera;
            g.set_camera_lens(saved_lens);
        }
        self.apply_time();
        match result {
            Ok(package) => {
                self.status = format!(
                    "Нативная SCENE-{} • {} файлов: {}",
                    package.name,
                    package.files,
                    package.path.display()
                );
                let msg=format!("Пакет подготовлен:\n{}\nSMID {} • кадров {}–{} • {} FPS\n\nФайлы игры не заменены. Подключите кат-сцену из кода мода. Формат проверяется чтением RF2; игровой запуск необходимо проверить отдельно.\n{}",package.path.display(),package.smid,package.first,package.last,package.fps,package.warnings.join("\n"));
                MessageBoxW(
                    hwnd,
                    w(&msg).as_ptr(),
                    w("Нативная кат-сцена готова").as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            Err(e) => self.status = format!("Нативный экспорт: {e}"),
        }
    }
    unsafe fn import_cutscene(&mut self, a: &Asset) {
        let Some(spec) = self
            .catalog
            .scenes
            .iter()
            .find(|s| a.key == format!("cutscene:{}", s.name))
            .cloned()
        else {
            return;
        };
        self.open_native_spec(GetParent(self.viewport), spec);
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
                    self.dirty_since_save = true;
                    self.autosave_dirty = true;
                    self.tl_redo.clear();
                    self.project.add_actor(&a, start, transform);
                    self.project.include_time(start + duration);
                    self.project.tracks[id].end = start + duration;
                    r.sync_track(id, &self.project.tracks[id]);
                    self.tl_sel = Some(TLSelection::Track(id));
                    r.focus_actor(id);
                    let _ = r.set_time(start);
                    self.viewport_dirty = true;
                    self.select_actor(Some(id));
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
                            r.focus_actor(i);
                            let _ = r.set_time(self.t);
                            self.viewport_dirty = true;
                            self.select_actor(Some(i));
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
                    self.dirty_since_save = true;
                    self.autosave_dirty = true;
                    self.tl_redo.clear();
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
                    self.viewport_dirty = true;
                    self.select_actor(Some(id));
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
            self.ik_pick = None;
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
            self.viewport_dirty = true;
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
                self.viewport_dirty = true;
                return;
            }
            Action::KeyActor => {
                self.tl_history.push(TLSnapshot::take(&self.project));
                self.dirty_since_save = true;
                self.autosave_dirty = true;
                self.tl_redo.clear();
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
                self.viewport_dirty = true;
                return;
            }
            _ => return,
        }
        r.transform_actor(i, t.clone());
        let _ = r.set_time(self.t);
        self.viewport_dirty = true;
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
    unsafe fn stream_tick(&mut self) {
        if !self.stream_enabled || self.export.is_some() {
            return;
        }
        let (Some(stream), Some(g), Some(game)) = (
            self.world_stream.as_mut(),
            self.renderer.as_mut(),
            self.game.as_ref(),
        ) else {
            return;
        };
        let eye = g.camera.position();
        let now = Instant::now();
        let velocity = self
            .stream_eye
            .map(|(p, t)| {
                let dt = now.duration_since(t).as_secs_f32().max(0.001);
                std::array::from_fn(|i| ((eye[i] - p[i]) / dt).clamp(-400., 400.))
            })
            .unwrap_or([0.; 3]);
        self.stream_eye = Some((eye, now));
        if let Some(result) = stream.poll() {
            match result.result {
                Ok(loaded) => {
                    let skipped = loaded.skipped.len();
                    let complete = loaded.complete();
                    match g.replace_world_with_layout(
                        game,
                        &self.catalog,
                        &loaded.scene,
                        &loaded.layout,
                    ) {
                        Ok(()) => {
                            self.loaded_region = Some(result.plan);
                            self.loaded_complete = complete;
                            self.viewport_dirty = true;
                            self.inspector_dirty = true;
                            self.status = format!(
                                "Мир: {} клеток • GPU повторно {} • пропущено {}",
                                loaded.loaded_cells.len(),
                                g.streamed_reused_batches,
                                skipped
                            );
                        }
                        Err(e) => {
                            self.status = format!("Подгрузка GPU: {e}");
                            stream.retry();
                        }
                    }
                }
                Err(e) => self.status = format!("Подгрузка LV2: {e}"),
            }
        }
        let _ = stream.request_prefetch(eye, velocity, self.loaded_region.as_ref());
    }
    unsafe fn restore_region(
        &mut self,
        plan: Option<vital_filmmaker::world_stream::RegionPlan>,
    ) -> std::io::Result<()> {
        let (Some(plan), Some(stream), Some(game), Some(g)) = (
            plan,
            self.world_stream.as_mut(),
            self.game.as_ref(),
            self.renderer.as_mut(),
        ) else {
            return Ok(());
        };
        if self.loaded_region.as_ref() != Some(&plan) || !self.loaded_complete {
            let loaded = stream.index().load_detailed(game, &plan)?;
            if !loaded.complete() {
                return Err(std::io::Error::other("Неполная область LV2"));
            }
            g.replace_world_with_layout(game, &self.catalog, &loaded.scene, &loaded.layout)
                .map_err(std::io::Error::other)?;
            let _ = stream.mark_loaded(plan.clone());
            self.loaded_region = Some(plan);
            self.loaded_complete = true;
        }
        self.stream_eye = None;
        Ok(())
    }
    unsafe fn export_region(&mut self, eye: [f32; 3]) -> std::io::Result<()> {
        let Some(stream) = self.world_stream.as_ref() else {
            return Ok(());
        };
        let plan = stream.index().plan(eye)?;
        self.restore_region(Some(plan))
    }
    unsafe fn draw_view(&mut self) {
        self.sync_preview_viewport();
        self.viewport_dirty = false;
        if let Some(g) = self.renderer.as_mut() {
            let result = if self.project.burn_subtitles {
                g.draw_with_subtitles(&self.project.subtitles,self.t,self.dock.subtitle_scale.unwrap_or(100))
            } else {g.draw()};
            if let Err(e)=result {self.status=format!("GPU: {e}");}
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
        self.draw_constraint_targets();
    }
    unsafe fn draw_constraint_targets(&self) {
        let (Some(id), Some(g)) = (self.actor, self.renderer.as_ref()) else {
            return;
        };
        let Some(track) = self.project.tracks.get(id) else {
            return;
        };
        if track.rig.ik.is_empty() && track.rig.look_at.is_empty() {
            return;
        }
        if self.workspace != 2 && !self.bone_panel {
            return;
        }
        let dc = GetDC(self.viewport);
        if dc.is_null() {
            return;
        }
        let point = |target: &vital_filmmaker::rig::ConstraintTarget| match target {
            vital_filmmaker::rig::ConstraintTarget::World(p) => Some(*p),
            vital_filmmaker::rig::ConstraintTarget::Actor { uid, offset } => self
                .project
                .tracks
                .iter()
                .position(|t| t.rig.uid == *uid)
                .and_then(|i| g.actor_world_origin(i))
                .map(|o| std::array::from_fn(|j| o[j] + offset[j])),
            vital_filmmaker::rig::ConstraintTarget::ActorBone {
                uid,
                bone,
                bone_name,
                offset,
            } => self
                .project
                .tracks
                .iter()
                .position(|t| t.rig.uid == *uid)
                .filter(|i| g.bones(*i).get(*bone).is_some_and(|b| &b.0 == bone_name))
                .and_then(|i| g.bone_position(i, *bone))
                .map(|o| std::array::from_fn(|j| o[j] + offset[j])),
            _ => None,
        };
        for (bone, target, label, is_ik) in track
            .rig
            .ik
            .iter()
            .map(|c| (c.end, &c.target, "IK", true))
            .chain(
                track
                    .rig
                    .look_at
                    .iter()
                    .map(|c| (c.bone, &c.target, "Взгляд", false)),
            )
        {
            if let (Some(p), Some(actual)) = (point(target), g.bone_position(id, bone)) {
                if let Some(s) = g.project_point(p) {
                    let dist = (0..3)
                        .map(|i| (actual[i] - p[i]).powi(2))
                        .sum::<f32>()
                        .sqrt();
                    let color = if is_ik && dist > 0.04 { GOLD } else { ACC };
                    let x = s[0].round() as i32;
                    let y = s[1].round() as i32;
                    fill(dc, r(x - 9, y, 19, 2), color);
                    fill(dc, r(x, y - 9, 2, 19), color);
                    if let Some(q) = g.project_point(actual) {
                        let pen = CreatePen(PS_SOLID, 1, color);
                        let old = SelectObject(dc, pen as HGDIOBJ);
                        MoveToEx(dc, q[0].round() as i32, q[1].round() as i32, null_mut());
                        LineTo(dc, x, y);
                        SelectObject(dc, old);
                        DeleteObject(pen as HGDIOBJ);
                    }
                    txt(
                        dc,
                        self.small,
                        color,
                        x + 12,
                        y - 15,
                        &if is_ik {
                            format!("IK · {:.1} см", dist * 100.)
                        } else {
                            label.into()
                        },
                    );
                }
            }
        }
        ReleaseDC(self.viewport, dc);
    }
    fn camera_name(&self, id: u32) -> &str {
        self.project.director.name(id).unwrap_or("Камера")
    }
    fn stop_playback(&mut self) {
        self.playing = false;
        self.preview_end = None;
        self.audio.stop();
        self.keys = 0;
    }
    fn show_camera(&mut self, id: u32, t: f32) {
        if !self.project.director.contains(id) {
            return;
        }
        let sample = self.project.sample_camera(id, t);
        let lens = self.project.director.lens(id).unwrap_or_default();
        self.inspector_dirty = true;
        self.camera_view = if sample.is_some() {
            CameraView::Edit
        } else {
            CameraView::Free
        };
        self.camera_active = sample.as_ref().map(|_| id);
        if let Some(g) = self.renderer.as_mut() {
            if let Some(k) = sample {
                g.camera.apply(&k);
            }
            g.set_camera_lens(lens);
            self.viewport_dirty = true;
        }
    }
    fn show_director(&mut self, t: f32) {
        let previous = (self.camera_view, self.camera_active);
        self.camera_view = CameraView::Program;
        let sample = self.project.directed_sample(t);
        self.camera_active = sample.as_ref().map(|s| s.camera_id);
        self.inspector_dirty |= previous != (self.camera_view, self.camera_active);
        if let Some(g) = self.renderer.as_mut() {
            if let Some(s) = sample {
                g.camera.apply(&s.pose);
                g.set_camera_lens(s.lens);
            } else {
                g.set_camera_lens(self.project.director.lens(0).unwrap_or_default());
            }
            self.viewport_dirty = true;
        }
    }
    fn free_camera(&mut self) {
        self.playing = false;
        self.preview_end = None;
        if let Some(g) = self.renderer.as_mut() {
            g.camera.roll = 0.;
        }
        self.camera_view = CameraView::Free;
        self.camera_active = None;
        self.inspector_dirty = true;
        self.viewport_dirty = true;
    }
    unsafe fn choose_camera(&mut self, id: u32) {
        if !self.project.director.contains(id) {
            return;
        }
        self.stop_playback();
        self.camera_edit = id;
        self.tl_sel = None;
        self.tl_multi.clear();
        self.cut_sel = None;
        self.show_camera(id, self.t);
        self.select_actor(None);
        self.status = format!("Камера редактирования: {}", self.camera_name(id));
    }
    fn prepare_camera_edit(&mut self) {
        self.stop_playback();
        if self.camera_view == CameraView::Program
            || self.camera_active.is_some_and(|id| id != self.camera_edit)
        {
            self.show_camera(self.camera_edit, self.t);
        }
    }
    unsafe fn record_camera_key(&mut self) -> bool {
        self.prepare_camera_edit();
        let Some(g) = self.renderer.as_ref() else {
            return false;
        };
        let at = (self.t * self.project.fps.max(1) as f32).round() / self.project.fps.max(1) as f32;
        let key = g.camera.key(at.min(self.project.duration));
        let before = TLSnapshot::take(&self.project);
        if !self.project.key_camera(self.camera_edit, key) {
            return false;
        }
        self.push_history(before);
        self.t = at.min(self.project.duration);
        self.tl_multi.clear();
        self.cut_sel = None;
        self.tl_sel = timeline::camera_key_near(&self.project, self.camera_edit, self.t)
            .map(TLSelection::Camera);
        self.camera_view = CameraView::Edit;
        self.camera_active = Some(self.camera_edit);
        self.select_actor(None);
        self.sync_tree();
        true
    }
    unsafe fn apply_camera_settings(&mut self, change: camera_dialog::CameraChange) {
        if !self.project.director.contains(change.id) {
            self.status = "Камера из окна настроек удалена.".into();
            return;
        }
        let at =
            (change.at * self.project.fps.max(1) as f32).round() / self.project.fps.max(1) as f32;
        let mut key = if change.fov_changed {
            if !at.is_finite() || at < 0. || at > self.project.duration + 0.0001 {
                self.status = "Кадр настройки теперь выходит за длительность проекта.".into();
                return;
            }
            self.project.sample_camera(change.id, at).or_else(|| {
                (change.id == self.camera_edit)
                    .then(|| self.renderer.as_ref().map(|g| g.camera.key(at)))
                    .flatten()
            })
        } else {
            None
        };
        if change.fov_changed && key.is_none() {
            self.status = "Сначала запишите первый ключ данной камеры.".into();
            return;
        }
        self.stop_playback();
        let before = TLSnapshot::take(&self.project);
        if !self.project.director.rename(change.id, change.name)
            || !self.project.director.set_lens(change.id, change.lens)
        {
            return;
        }
        if let Some(k) = key.as_mut() {
            k.t = at.min(self.project.duration);
            k.hfov_deg = change.hfov;
            self.project.key_camera(change.id, k.clone());
        }
        self.push_history(before);
        self.tl_sel = None;
        self.tl_multi.clear();
        self.cut_sel = None;
        self.refresh_camera_view();
        self.sync_tree();
        self.viewport_dirty = true;
        self.inspector_dirty = true;
        self.status = format!(
            "Настройки камеры «{}» сохранены.",
            self.camera_name(change.id)
        );
    }
    fn refresh_camera_view(&mut self) {
        match self.camera_view {
            CameraView::Free => {
                if let Some(g) = self.renderer.as_mut() {
                    g.set_camera_lens(
                        self.project
                            .director
                            .lens(self.camera_edit)
                            .unwrap_or_default(),
                    );
                }
            }
            CameraView::Edit => self.show_camera(self.camera_edit, self.t),
            CameraView::Program => self.show_director(self.t),
        }
    }
    unsafe fn apply_time(&mut self) {
        let seeking = self.seek_dirty;
        self.seek_dirty = false;
        self.pose_dirty = false;
        if self.playing && self.preview_end.is_none() {
            self.show_director(self.t);
        } else if seeking && self.preview_end.is_none() {
            match self.camera_view {
                CameraView::Edit => self.show_camera(self.camera_edit, self.t),
                CameraView::Program => self.show_director(self.t),
                CameraView::Free => {}
            }
        }
        if self.playing && self.stream_enabled && self.preview_end.is_none() {
            let eye = self.renderer.as_ref().map(|r| r.camera.position());
            if let Some(eye) = eye {
                let need = self.world_stream.as_ref().is_some_and(|stream| {
                    !self.loaded_complete
                        || !self
                            .loaded_region
                            .as_ref()
                            .is_some_and(|plan| stream.index().covers_eye(plan, eye))
                });
                if need {
                    if let Err(e) = self.export_region(eye) {
                        self.stop_playback();
                        self.status = format!(
                            "Воспроизведение остановлено: не удалось загрузить клетку: {e}"
                        );
                        return;
                    }
                    self.last = Instant::now();
                }
            }
        }
        if let Some(g) = self.renderer.as_mut() {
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
    unsafe fn srt_dialog(hwnd: HWND, save: bool) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        if save {
            let n = w("scene.srt");
            buf[..n.len()].copy_from_slice(&n);
        }
        let filter = w("Субтитры SRT (*.srt)\0*.srt\0\0");
        let ext = w("srt");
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
        if (if save {
            GetSaveFileNameW(&mut d)
        } else {
            GetOpenFileNameW(&mut d)
        }) == 0
        {
            return None;
        };
        let n = buf.iter().position(|v| *v == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
    unsafe fn choose_limb(&self, hwnd: HWND, id: usize) -> Option<usize> {
        let g = self.renderer.as_ref()?;
        let info = g.bones(id);
        if let Some((ids, _)) = self.bone_selected.and_then(|b| g.actor_limb_chain(id, b)) {
            return Some(ids[2]);
        }
        let mut candidates = vec![];
        for b in 0..info.len() {
            if let Some((ids, _)) = g.actor_limb_chain(id, b) {
                if !candidates.iter().any(|(i, _)| *i == ids[2]) {
                    if let Some(label) = vital_filmmaker::rig::limb_label(&info, b) {
                        candidates.push((ids[2], label));
                    }
                }
            }
        }
        if candidates.is_empty() {
            return None;
        }
        let m = CreatePopupMenu();
        for (i, (_, label)) in candidates.iter().enumerate() {
            AppendMenuW(m, MF_STRING, i + 1, w(label).as_ptr());
        }
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        DestroyMenu(m);
        choice
            .checked_sub(1)
            .and_then(|i| candidates.get(i as usize))
            .map(|(b, _)| *b)
    }
    unsafe fn set_ik_target(&mut self, id: usize, bone: usize, target: Option<[f32; 3]>) {
        use vital_filmmaker::rig::{self, ConstraintTarget, TwoBoneIk};
        let Some(g) = self.renderer.as_ref() else {
            return;
        };
        let Some((ids, names)) = g.actor_limb_chain(id, bone) else {
            self.status = "IK доступен для анатомических рук и ног".into();
            return;
        };
        let Some(kind) = rig::anatomical_kind(&names) else {
            return;
        };
        let (Some(root), Some(mid), Some(tip), Some(m)) = (
            g.actor_bone_local_position(id, ids[0]),
            g.actor_bone_local_position(id, ids[1]),
            g.actor_bone_local_position(id, ids[2]),
            g.bone_matrix(id, ids[2]),
        ) else {
            self.status = "Нет текущей позы конечности".into();
            return;
        };
        let point = target.unwrap_or([m.M41, m.M42, m.M43]);
        let orientation = rig::orientation_rows([
            [m.M11, m.M12, m.M13],
            [m.M21, m.M22, m.M23],
            [m.M31, m.M32, m.M33],
        ]);
        let pole = rig::initial_pole(root, mid, tip, kind);
        let old = self.project.tracks[id]
            .rig
            .ik
            .iter()
            .find(|c| c.end == ids[2])
            .cloned();
        self.remember();
        let rig = &mut self.project.tracks[id].rig;
        rig.ik.retain(|c| c.end != ids[2]);
        rig.ik.push(TwoBoneIk {
            root: ids[0],
            middle: ids[1],
            end: ids[2],
            names,
            target: ConstraintTarget::World(point),
            pole: if target.is_some() {
                old.as_ref().and_then(|c| c.pole).or(pole)
            } else {
                pole
            },
            orientation: if target.is_some() {
                old.as_ref().and_then(|c| c.orientation).or(orientation)
            } else {
                orientation
            },
            weight: old.as_ref().map(|c| c.weight).unwrap_or(1.),
        });
        self.sync_timeline_track(id);
        self.apply_time();
        self.status = format!(
            "IK: {} • цель {:.2}, {:.2}, {:.2} м",
            kind.label(),
            point[0],
            point[1],
            point[2]
        );
    }
    unsafe fn constraint(&mut self, hwnd: HWND, mode: u8) {
        use vital_filmmaker::rig::{ConstraintTarget, LookAt};
        let (Some(id), Some(g)) = (self.actor, self.renderer.as_ref()) else {
            self.status = "Выберите актёра в сцене".into();
            return;
        };
        if mode >= 2 {
            let Some(bone) = self.choose_limb(hwnd, id) else {
                self.status = "Выберите анатомическую руку или ногу".into();
                return;
            };
            match mode {
                2 => self.set_ik_target(id, bone, None),
                3 => {
                    self.ik_pick = Some((id, bone));
                    self.status = "IK: кликните по поверхности для новой цели • Esc отмена".into();
                }
                _ => {
                    self.remember();
                    self.project.tracks[id].rig.ik.retain(|c| c.end != bone);
                    self.sync_timeline_track(id);
                    self.apply_time();
                    self.status = "Фиксация конечности снята".into();
                }
            }
            return;
        }
        let info = g.bones(id);
        let Some((bone, name)) = vital_filmmaker::rig::head_bone(&info) else {
            self.status = "В модели нет отдельной кости головы для взгляда".into();
            return;
        };
        let target = if mode == 0 {
            let other: Vec<_> = self
                .project
                .tracks
                .iter()
                .enumerate()
                .filter(|(i, t)| *i != id && t.actor.is_some())
                .collect();
            if other.is_empty() {
                self.status = "Нужен второй объект".into();
                return;
            };
            let m = CreatePopupMenu();
            for (i, (_, t)) in other.iter().enumerate() {
                AppendMenuW(m, MF_STRING, i + 1, w(&t.name).as_ptr());
            }
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let choice =
                TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
            DestroyMenu(m);
            let Some((target_id, t)) = choice.checked_sub(1).and_then(|i| other.get(i as usize))
            else {
                return;
            };
            if let Some((bone, bone_name)) = vital_filmmaker::rig::head_bone(&g.bones(*target_id)) {
                ConstraintTarget::ActorBone {
                    uid: t.rig.uid,
                    bone,
                    bone_name,
                    offset: [0.; 3],
                }
            } else {
                let offset = match (
                    g.actor_world_origin(*target_id),
                    g.actor_world_center(*target_id),
                ) {
                    (Some(o), Some(p)) => std::array::from_fn(|i| p[i] - o[i]),
                    _ => [0.; 3],
                };
                ConstraintTarget::Actor {
                    uid: t.rig.uid,
                    offset,
                }
            }
        } else {
            ConstraintTarget::World(g.spawn_point())
        };
        let Some(axis) = g.actor_bone_axis(id, bone, [0., 0., 1.]) else {
            self.status = "Ось головы отсутствует".into();
            return;
        };
        self.remember();
        let rig = &mut self.project.tracks[id].rig;
        rig.look_at.retain(|c| c.bone != bone);
        rig.look_at.push(LookAt {
            bone,
            name,
            target,
            axis,
            weight: 1.,
            max_angle: 80.,
        });
        self.sync_timeline_track(id);
        self.apply_time();
        self.status = "Взгляд головы настроен; цель будет следовать за объектом".into();
    }
    unsafe fn lip_sync(&mut self, hwnd: HWND) {
        use vital_filmmaker::dialogue::{self, MouthBinding};
        let (Some(id), Some(g), Some(game)) =
            (self.actor, self.renderer.as_ref(), self.game.as_ref())
        else {
            self.status = "Сначала выберите актёра".into();
            return;
        };
        let info = g.bones(id);
        let native = g.actor_model_ref(id).and_then(|m| {
            vital_filmmaker::asset::face_talk_clip(&self.catalog, &m.rf2, m.model_id)
                .and_then(|c| g.native_face(id, &c).ok())
        });
        let candidates = g.mouth_candidates(id);
        if native.is_none() && candidates.is_empty() {
            self.status =
                "У актёра нет подтверждённого лицевого клипа или управляемой кости рта".into();
            return;
        }
        let tracks: Vec<_> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.audio.is_some())
            .collect();
        if tracks.is_empty() {
            self.status = "Добавьте звуковую реплику на таймлайн".into();
            return;
        };
        let menu = CreatePopupMenu();
        for (i, (_, t)) in tracks.iter().enumerate() {
            AppendMenuW(menu, MF_STRING, i + 1, w(&t.name).as_ptr());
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
        let Some((_, track)) = choice.checked_sub(1).and_then(|i| tracks.get(i as usize)) else {
            return;
        };
        let mut audio = vital_filmmaker::audio::AudioTrack {
            clip: track.audio.clone().unwrap(),
            start: track.start,
            end: track
                .end
                .min(self.project.duration)
                .min(self.project.tracks[id].end),
        };
        let start = audio.start.max(self.project.tracks[id].start);
        audio.clip.source_in += start - audio.start;
        audio.start = start;
        audio.end = audio
            .end
            .min(start + (audio.clip.duration - audio.clip.source_in).max(0.));
        if audio.end <= audio.start {
            self.status = "Звуковая реплика не пересекается с временем появления актёра".into();
            return;
        }
        let envelope = match dialogue::analyze_audio(game, &audio, self.project.fps as f32) {
            Ok(x) => x,
            Err(e) => {
                self.status = format!("Анализ реплики: {e}");
                return;
            }
        };
        let binding = if native.is_none() {
            let c = &candidates[0];
            let angles = match g.mouth_axis_calibration(id, c.bone, 18.) {
                Ok(a) if !a.is_empty() => a,
                _ => {
                    self.status = "Не удалось подтвердить движение челюсти".into();
                    return;
                }
            };
            let menu = CreatePopupMenu();
            for (i, a) in angles.iter().enumerate() {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    i + 1,
                    w(&format!(
                        "{} · {} {:+.0}° · вершин {}",
                        c.name,
                        ["X", "Y", "Z"][a.axis as usize],
                        a.degrees,
                        a.moved_vertices
                    ))
                    .as_ptr(),
                );
            }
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
            let Some(a) = choice.checked_sub(1).and_then(|i| angles.get(i as usize)) else {
                return;
            };
            Some(MouthBinding::new(c.bone, c.name.clone(), a.axis, a.degrees))
        } else {
            None
        };
        let before = TLSnapshot::take(&self.project);
        let mut apply = |replace| {
            let rig = &mut self.project.tracks[id].rig;
            if let Some(face) = &native {
                dialogue::apply_native_face(rig, &envelope, face, &info, replace)
            } else {
                dialogue::apply_baked_mouth(
                    rig,
                    &envelope,
                    binding.as_ref().unwrap(),
                    &info,
                    replace,
                )
            }
        };
        let mut result = apply(false);
        if result
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
            && MessageBoxW(
                hwnd,
                w("Заменить существующие лицевые ключи только в пределах этой реплики?").as_ptr(),
                w("Лицевые ключи").as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
        {
            result = apply(true);
        }
        match result {
            Ok(n) => {
                self.push_history(before);
                self.sync_timeline_track(id);
                self.apply_time();
                self.status = format!(
                    "{}: {n} лицевых ключей",
                    if native.is_some() {
                        "Родная анимация рта SDK"
                    } else {
                        "Калиброванная кость челюсти"
                    }
                );
            }
            Err(e) => self.status = format!("Lip-sync: {e}"),
        }
    }
    unsafe fn import_audio(&mut self, hwnd: HWND, relink: bool) {
        let selected = self.tl_sel.and_then(|s| s.track()).filter(|i| {
            self.project
                .tracks
                .get(*i)
                .is_some_and(|t| t.audio.is_some())
        });
        if relink && selected.is_none() {
            self.status = "Выберите звуковой клип на таймлайне".into();
            return;
        }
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
        if relink {
            let i = selected.unwrap();
            let before = TLSnapshot::take(&self.project);
            match self.project.tracks[i]
                .audio
                .as_mut()
                .unwrap()
                .relink_external(&file)
            {
                Ok(report) => {
                    let t = &mut self.project.tracks[i];
                    let clip = t.audio.as_ref().unwrap();
                    t.end = t
                        .end
                        .min(t.start + (clip.duration - clip.source_in).max(0.));
                    self.push_history(before);
                    self.audio_cache_dirty = true;
                    self.status = format!(
                        "Источник заменён: {:.2} → {:.2} с{}",
                        report.old_duration,
                        report.new_duration,
                        if report.source_in_clamped() {
                            " · смещение скорректировано"
                        } else {
                            ""
                        }
                    );
                }
                Err(e) => self.status = format!("Замена источника: {e}"),
            }
            return;
        }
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
            self.audio_cache_dirty = true;
            return;
        }
        let Some(g) = self.game.as_ref() else { return };
        if self.audio_cache_dirty {
            let fallback = self.renderer.as_ref().map(|r| r.camera.key(self.t));
            self.audio_clip_cache =
                movie::timeline_audio_with_fallback(&self.project, fallback.as_ref());
            self.audio_cache_dirty = false;
        }
        self.audio
            .sync(g, self.t, self.playing, &self.audio_clip_cache);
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
    unsafe fn prepare_render(&mut self, hwnd: HWND) -> bool {
        if !mixer_dialog::request_close(hwnd) {
            self.status = "Сначала завершите настройки микшера".into();
            return false;
        }
        let open = [
            "VitalAudioFadesDialogWindow",
            "VitalCameraSettingsWindow",
            "VitalCurveEditorWindow",
            "VitalCutsceneExportDialogWindow",
            "VitalDialogueEditorWindow",
            "VitalDurationDialogWindow",
            "VitalEnvironmentDialogWindow",
        ]
        .iter()
        .any(|n| {
            let h = GetPropW(hwnd, w(n).as_ptr());
            !h.is_null() && IsWindow(h) != 0
        });
        if open {
            self.status = "Примените или отмените открытое окно настроек перед экспортом".into();
            return false;
        }
        if !self.preview_hwnd.is_null() && IsWindow(self.preview_hwnd) != 0 {
            DestroyWindow(self.preview_hwnd);
            self.preview_hwnd = null_mut();
        }
        true
    }
    fn render_preflight(&self) -> std::io::Result<()> {
        let game = self
            .game
            .as_ref()
            .ok_or_else(|| std::io::Error::other("Путь игры не выбран"))?;
        let g = self
            .renderer
            .as_ref()
            .ok_or_else(|| std::io::Error::other("Нет загруженной карты"))?;
        let missing: Vec<_> =
            vital_filmmaker::audio::resolve_missing_audio(game, &self.project.tracks)
                .into_iter()
                .filter(|m| {
                    self.project.tracks.get(m.track_index).is_some_and(|t| {
                        t.start < self.project.duration
                            && t.end > 0.
                            && t.audio
                                .as_ref()
                                .and_then(|a| self.project.mixer.apply(a))
                                .is_some()
                    })
                })
                .map(|m| m.name)
                .collect();
        if !missing.is_empty() {
            return Err(std::io::Error::other(format!(
                "Не найдены звуки: {}. Выберите клип и «Перепривязать звук».",
                missing.join(", ")
            )));
        }
        for (i, t) in self.project.tracks.iter().enumerate() {
            if t.start < self.project.duration
                && t.end > 0.
                && t.actor.is_some()
                && matches!(t.kind, Kind::Model | Kind::Sid | Kind::Particle)
                && !g.has_scene_object(i)
            {
                return Err(std::io::Error::other(format!(
                    "Объект не загружен: {}",
                    t.name
                )));
            }
        }
        Ok(())
    }
    unsafe fn begin_movie(&mut self, hwnd: HWND, enqueue: bool, avi: bool) {
        if self.export.is_some() {
            self.cancel_movie(false);
            return;
        }
        if self.renderer.is_none() {
            self.status = "Сначала загрузите карту для экспорта.".into();
            return;
        }
        if !self.prepare_render(hwnd) {
            return;
        }
        if let Err(e) = self.render_preflight() {
            self.status = e.to_string();
            return;
        }
        let Some(game) = self.game.clone() else {
            return;
        };
        let Some(ffmpeg) = movie::find_ffmpeg() else {
            self.status = "FFmpeg не найден. Поместите ffmpeg.exe рядом с Vital Filmmaker.".into();
            return;
        };
        let presets: &[movie::Preset] = if avi {
            &movie::AVI_PRESETS
        } else {
            &movie::PRESETS
        };
        let menu = CreatePopupMenu();
        for (i, p) in presets.iter().enumerate() {
            let label = format!(
                "{}×{} / {} FPS{}",
                p.width,
                p.height,
                p.fps,
                if avi {
                    "  •  Xenus / WMV3"
                } else if i == 0 {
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
            .and_then(|i| presets.get(i as usize))
            .copied()
        else {
            return;
        };
        let quality = if avi {
            movie::Quality::Standard
        } else {
            let quality_menu = CreatePopupMenu();
            for (i, q) in movie::Quality::ALL.iter().enumerate() {
                AppendMenuW(quality_menu, MF_STRING, i + 1, w(q.label()).as_ptr());
            }
            let choice = TrackPopupMenu(
                quality_menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(quality_menu);
            let Some(quality) = choice
                .checked_sub(1)
                .and_then(|i| movie::Quality::ALL.get(i as usize))
                .copied()
            else {
                return;
            };
            quality
        };
        let mut filename = vec![0u16; 32768];
        let initial = w(if avi {
            "Vital-scene.avi"
        } else {
            "Vital-scene.mp4"
        });
        filename[..initial.len()].copy_from_slice(&initial);
        let filter = w(if avi {
            "Xenus AVI / WMV3 (*.avi)\0*.avi\0\0"
        } else {
            "Видео MP4 (*.mp4)\0*.mp4\0\0"
        });
        let extension = if avi { "avi" } else { "mp4" };
        let ext = w(extension);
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
            .is_some_and(|v| v.eq_ignore_ascii_case(extension))
        {
            self.status = format!("Для экспорта выберите файл с расширением .{extension}.");
            return;
        }
        if enqueue {
            let mut snapshot = self.project.clone();
            if snapshot.sample(0.).is_none() {
                if let Some(g) = self.renderer.as_ref() {
                    snapshot.key(g.camera.key(0.));
                }
            }
            match self.render_queue.enqueue(snapshot, preset, quality, output) {
                Ok(id) => {
                    self.status = format!("Задание #{id} добавлено. Медиа → Запустить очередь MP4")
                }
                Err(e) => self.status = format!("Очередь: {e}"),
            }
            return;
        }
        let total = preset.frames(self.project.duration);
        let Some(g) = self.renderer.as_ref() else {
            return;
        };
        let camera = g.camera.clone();
        let camera_lens = g.camera_lens;
        let target = match g.movie_target(preset.width, preset.height) {
            Ok(v) => v,
            Err(e) => {
                self.status = format!("GPU экспорт: {e}");
                return;
            }
        };
        let worker = match movie::Worker::start_with_quality(
            ffmpeg,
            game,
            movie::timeline_audio_with_fallback(&self.project, Some(&camera.key(0.))),
            preset,
            quality,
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
        if let Some(stream) = self.world_stream.as_mut() {
            stream.cancel();
        }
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
            queue_id: None,
            target,
            subtitles: Default::default(),
            worker,
            preset,
            total,
            sent: 0,
            pending: None,
            ready: false,
            camera,
            camera_lens,
            camera_view: self.camera_view,
            camera_active: self.camera_active,
            region: self.loaded_region.clone(),
            cancelling: false,
            failure: None,
            close_after: false,
        });
        self.status = format!(
            "Подготовка видео: {}×{} / {} FPS • Escape — отмена",
            preset.width, preset.height, preset.fps
        );
    }
    unsafe fn manage_queue(&mut self, hwnd: HWND) {
        let m = CreatePopupMenu();
        let mut ids = vec![];
        for job in self.render_queue.jobs() {
            let state = match &job.state {
                movie::RenderJobState::Queued => "Ожидает",
                movie::RenderJobState::Rendering => "Рендер",
                movie::RenderJobState::Finished => "Готово",
                movie::RenderJobState::Failed(_) => "Ошибка",
                movie::RenderJobState::Cancelled => "Отменено",
            };
            let label = format!(
                "#{} {} • {}×{} • {}",
                job.id,
                state,
                job.preset.width,
                job.preset.height,
                job.output.file_name().unwrap_or_default().to_string_lossy()
            );
            ids.push(job.id);
            AppendMenuW(
                m,
                MF_STRING
                    | if job.state == movie::RenderJobState::Queued {
                        0
                    } else {
                        MF_GRAYED
                    },
                ids.len(),
                w(&label).as_ptr(),
            );
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(
            m,
            MF_STRING,
            ids.len() + 1,
            w("Очистить завершённые").as_ptr(),
        );
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        DestroyMenu(m);
        if choice as usize == ids.len() + 1 {
            self.render_queue.clear_finished();
        } else if let Some(id) = choice.checked_sub(1).and_then(|i| ids.get(i as usize)) {
            if MessageBoxW(
                hwnd,
                w("Отменить выбранное ожидающее задание?").as_ptr(),
                w("Очередь MP4").as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
            {
                self.render_queue.cancel_pending(*id);
            }
        }
        self.status = format!("Заданий экспорта: {}", self.render_queue.jobs().len());
    }
    unsafe fn start_queue(&mut self, hwnd: HWND) {
        if self.export.is_some() {
            return;
        }
        let (Some(game), Some(ffmpeg), Some(camera)) = (
            self.game.clone(),
            movie::find_ffmpeg(),
            self.renderer.as_ref().map(|g| g.camera.clone()),
        ) else {
            self.status = "Требуется загруженная карта и FFmpeg".into();
            return;
        };
        if !self.prepare_render(hwnd) {
            return;
        }
        let Some(job) = self.render_queue.take_next() else {
            self.status = "Нет ожидающих заданий".into();
            return;
        };
        let backup = QueueBackup {
            project: self.project.clone(),
            time: self.t,
            camera: camera.clone(),
            camera_edit: self.camera_edit,
            camera_lens: self
                .renderer
                .as_ref()
                .map(|g| g.camera_lens)
                .unwrap_or_default(),
            camera_view: self.camera_view,
            camera_active: self.camera_active,
            region: self.loaded_region.clone(),
            actor: self.actor,
        };
        let Some(asset) = job
            .project
            .tracks
            .iter()
            .find(|t| matches!(t.kind, Kind::Cell | Kind::Level))
            .and_then(|t| self.catalog.assets.iter().find(|a| a.key == t.key))
            .cloned()
        else {
            self.render_queue
                .finish(job.id, Err("Карта задания отсутствует".into()));
            self.status = "Карта задания отсутствует".into();
            return;
        };
        self.queue_backup = Some(backup);
        self.project = job.project.clone();
        self.camera_edit = 0;
        self.camera_view = CameraView::Program;
        self.camera_active = None;
        self.t = 0.;
        self.playing = false;
        self.audio.stop();
        self.preview_end = None;
        self.keys = 0;
        self.end_look(false);
        self.renderer = None;
        self.load(asset, false);
        let result = (|| -> std::io::Result<_> {
            self.render_preflight()?;
            let g = self
                .renderer
                .as_ref()
                .ok_or_else(|| std::io::Error::other("Карта задания не загружена"))?;
            let target = g
                .movie_target(job.preset.width, job.preset.height)
                .map_err(std::io::Error::other)?;
            let worker = movie::Worker::start_queued(ffmpeg, game, &job)?;
            Ok((target, worker, g.camera.clone(), g.camera_lens))
        })();
        match result {
            Ok((target, worker, camera, camera_lens)) => {
                self.export = Some(ExportState {
                    queue_id: Some(job.id),
                    target,
                    subtitles: Default::default(),
                    worker,
                    preset: job.preset,
                    total: job.preset.frames(self.project.duration),
                    sent: 0,
                    pending: None,
                    ready: false,
                    camera,
                    camera_lens,
                    camera_view: self.camera_view,
                    camera_active: self.camera_active,
                    region: self.loaded_region.clone(),
                    cancelling: false,
                    failure: None,
                    close_after: false,
                });
                self.status = format!("Очередь MP4: задание #{}", job.id);
            }
            Err(e) => {
                self.render_queue.finish(job.id, Err(e.to_string()));
                self.restore_queue_backup();
                self.status = format!("Очередь MP4: {e}");
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn restore_queue_backup(&mut self) {
        let Some(saved) = self.queue_backup.take() else {
            return;
        };
        let region = saved.region.clone();
        self.project = saved.project;
        self.audio_cache_dirty = true;
        self.t = saved.time;
        self.camera_edit = saved.camera_edit;
        self.camera_view = saved.camera_view;
        self.camera_active = saved.camera_active;
        self.renderer = None;
        let asset = self
            .project
            .tracks
            .iter()
            .find(|t| matches!(t.kind, Kind::Cell | Kind::Level))
            .and_then(|t| self.catalog.assets.iter().find(|a| a.key == t.key))
            .cloned();
        if let Some(asset) = asset {
            self.load(asset, false);
        }
        if let Some(g) = self.renderer.as_mut() {
            g.camera = saved.camera;
            g.set_camera_lens(saved.camera_lens);
            let _ = g.set_time(self.t);
        }
        if let Err(e) = self.restore_region(region) {
            self.status = format!("Восстановление области: {e}");
        }
        self.select_actor(saved.actor);
        self.viewport_dirty = true;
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
        enum Outcome {
            Done(PathBuf),
            Failed(String),
            Cancelled,
        }
        let mut completed = None;
        loop {
            match job.worker.events.try_recv() {
                Ok(movie::Event::Ready) => job.ready = true,
                Ok(movie::Event::Finished(Ok(p))) => {
                    completed = Some(Outcome::Done(p));
                    break;
                }
                Ok(movie::Event::Finished(Err(e))) => {
                    completed = Some(Outcome::Failed(e.to_string()));
                    break;
                }
                Ok(movie::Event::Cancelled) => {
                    completed = Some(if let Some(e) = job.failure.take() {
                        Outcome::Failed(e)
                    } else {
                        Outcome::Cancelled
                    });
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    completed = Some(Outcome::Failed("Кодировщик завершился".into()));
                    break;
                }
            }
        }
        if let Some(outcome) = completed {
            let camera = job.camera.clone();
            let lens = job.camera_lens;
            let region = job.region.clone();
            self.camera_view = job.camera_view;
            self.camera_active = job.camera_active;
            let close = job.close_after;
            let queue_id = job.queue_id;
            let cancel_requested = job.cancelling;
            let success = matches!(outcome, Outcome::Done(_));
            let message = match &outcome {
                Outcome::Done(p) => format!(
                    "{} готов: {}",
                    p.extension()
                        .and_then(|v| v.to_str())
                        .unwrap_or("видео")
                        .to_uppercase(),
                    p.display()
                ),
                Outcome::Failed(e) => format!("Ошибка экспорта: {e}"),
                Outcome::Cancelled => "Экспорт отменён. Исходный проект сохранён.".into(),
            };
            drop(job);
            if let Some(id) = queue_id {
                match outcome {
                    Outcome::Done(_) => {
                        self.render_queue.finish(id, Ok(()));
                    }
                    Outcome::Failed(e) => {
                        self.render_queue.finish(id, Err(e));
                    }
                    Outcome::Cancelled => {
                        self.render_queue.mark_cancelled(id);
                    }
                }
                self.restore_queue_backup();
            } else {
                if let Err(e) = self.restore_region(region) {
                    self.status = format!("Возврат области: {e}");
                }
                if let Some(g) = self.renderer.as_mut() {
                    g.camera = camera;
                    g.set_camera_lens(lens);
                    for (i, t) in self.project.tracks.iter().enumerate() {
                        if let Some(pos) = t.sample_actor(self.t) {
                            g.transform_actor(i, pos);
                        }
                    }
                    let _ = g.set_time(self.t);
                }
            }
            self.status = message;
            self.audio_cache_dirty = true;
            self.resize(hwnd);
            self.viewport_dirty = true;
            self.last_move = Instant::now();
            InvalidateRect(hwnd, null(), 0);
            if queue_id.is_some()
                && success
                && !cancel_requested
                && !close
                && self
                    .render_queue
                    .jobs()
                    .iter()
                    .any(|j| j.state == movie::RenderJobState::Queued)
            {
                self.start_queue(hwnd);
                return;
            }
            if close {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            return;
        }
        if job.ready && !job.cancelling && job.sent < job.total {
            if job.pending.is_none() {
                let time = job.sent as f32 / job.preset.fps as f32;
                let result = (|| -> std::io::Result<Vec<u8>> {
                    let eye = {
                        let g = self
                            .renderer
                            .as_mut()
                            .ok_or_else(|| std::io::Error::other("Renderer missing"))?;
                        movie::sample_pose(g, &self.project, time, &job.camera)?;
                        g.camera.position()
                    };
                    self.export_region(eye)?;
                    self.renderer
                        .as_mut()
                        .unwrap()
                        .movie_frame(&mut job.target)
                        .map_err(std::io::Error::other)
                })();
                match result {
                    Ok(mut frame) => {
                        if self.project.burn_subtitles {
                            if let Err(e) = job.subtitles.paint_bgra(
                                &mut frame,
                                job.preset.width,
                                job.preset.height,
                                &self.project.subtitles,
                                time,
                            ) {
                                job.failure = Some(e.to_string());
                                job.cancelling = true;
                                job.worker.cancel();
                            } else {
                                job.pending = Some(frame);
                            }
                        } else {
                            job.pending = Some(frame);
                        }
                    }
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
                let progress = job.worker.progress();
                let eta = progress
                    .eta()
                    .map(|d| format!(" • осталось ≈{} с", d.as_secs()))
                    .unwrap_or_default();
                self.status = format!(
                    "Видео: {:.1}% • кадры {}/{}{} • Escape — отмена",
                    100. * progress.fraction(),
                    progress.written,
                    progress.total,
                    eta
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
        for (i, (action, label)) in items.iter().enumerate() {
            let checked=matches!(action,Action::PreviewAspect(mode) if *mode==self.dock.preview_aspect) || matches!(action,Action::SubtitleScale(scale) if *scale==self.dock.subtitle_scale.unwrap_or(100));
            AppendMenuW(menu, MF_STRING | if checked { MF_CHECKED } else { 0 }, i + 1, w(label).as_ptr());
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
            Action::Workspace(mode) => {
                self.workspace = mode.min(6);
                self.hovered = None;
            }
            Action::ChangeLog => {
                let content = include_str!("../CHANGELOG.md")
                    .lines()
                    .filter(|line| !line.starts_with("# "))
                    .map(|line| {
                        if let Some(title) = line.strip_prefix("## ") {
                            title.to_owned()
                        } else if let Some(item) = line.strip_prefix("- ") {
                            format!("• {item}")
                        } else {
                            line.to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                MessageBoxW(hwnd, w(content.trim()).as_ptr(), w("VITAL FilmMaker — журнал обновлений").as_ptr(), MB_OK | MB_ICONINFORMATION);
            }
            Action::NativeImport => self.open_native_scene(hwnd),
            Action::NativeNew => {
                if let Some(smid) = self.scene_smid() {
                    self.remember();
                    self.project.native_scene = Some(vital_filmmaker::project::NativeSceneInfo {
                        source_name: None,
                        smid,
                        first: 1,
                        fps: self.project.fps,
                        original_actors: vec![],
                        original_particles: vec![],
                    });
                    self.viewport_dirty = true;
                    self.status = format!("Новая игровая кат-сцена • SMID {smid}");
                } else {
                    self.status = "Сначала откройте оригинальную клетку мира".into();
                }
            }
            Action::NativeExport => self.open_native_export(hwnd),
            Action::CamerasMenu => self.command_menu(
                hwnd,
                &[
                    (Action::CameraProgram, "Монтажная камера (склейки)"),
                    (Action::CameraFree, "Свободная камера"),
                    (
                        Action::CameraSettings,
                        "Имя / FOV / фокус / глубина резкости…",
                    ),
                    (Action::ChooseCamera, "Выбрать камеру…"),
                    (Action::NewCamera, "Новая камера из вида"),
                    (Action::CameraCut, "Склейка на выбранную камеру"),
                    (Action::DeleteCameraCut, "Удалить склейку у курсора"),
                    (Action::DeleteCamera, "Удалить выбранную камеру"),
                    (Action::CameraFov(40.), "FOV 40° • портрет"),
                    (Action::CameraFov(60.), "FOV 60° • кино"),
                    (Action::CameraFov(85.), "FOV 85° • широкий"),
                    (Action::CameraFocus, "Фокус на центре вида"),
                    (Action::CameraDof(0.), "Глубина резкости: выкл"),
                    (Action::CameraDof(0.35), "Глубина резкости: мягкая"),
                    (Action::CameraDof(0.8), "Глубина резкости: сильная"),
                ],
            ),
            Action::ProjectMenu => self.command_menu(
                hwnd,
                &[
                    (Action::New, "Новый проект"),
                    (Action::Open, "Открыть проект…"),
                    (Action::ResetDockLayout, "Сбросить размеры панелей"),
                    (
                        Action::ToggleClassicToolbar,
                        if self.dock.classic_toolbar {
                            "Компактная верхняя панель"
                        } else {
                            "Обычная верхняя панель"
                        },
                    ),
                    (Action::Save, "Сохранить"),
                    (Action::GameFolder, "Папка игры…"),
                    (Action::ChangeLog, "Журнал обновлений…"),
                ],
            ),
            Action::MediaMenu => self.command_menu(
                hwnd,
                &[
                    (Action::Add, "Добавить выбранный ресурс"),
                    (Action::ImportAudio, "Импорт аудио…"),
                    (Action::RelinkAudio, "Заменить источник выбранного звука…"),
                    (Action::Mixer, "Микшер звука…"),
                    (Action::SpatialAudio, "Позиция звука: центр вида"),
                    (Action::ClearSpatialAudio, "Отключить 3D-звук дорожки"),
                    (Action::ExportAvi, "Экспорт Xenus AVI (WMV3)…"),
                    (Action::QueueAdd, "Добавить MP4 в очередь…"),
                    (Action::QueueStart, "Запустить очередь MP4"),
                    (Action::QueueManage, "Задания экспорта…"),
                    (Action::ImportSrt, "Импорт субтитров SRT…"),
                    (Action::SubtitleEditor, "Редактор субтитров и реплик…"),
                    (Action::ExportSrt, "Сохранить субтитры SRT…"),
                    (Action::ToggleSubtitles, "Субтитры в видео вкл/выкл"),
                    (Action::LipSync, "Синхронизация рта по звуку…"),
                    (Action::Load, "Загрузить выбранную карту"),
                ],
            ),
            Action::AnimationMenu => self.command_menu(
                hwnd,
                &[
                    (Action::CurveEditor, "График кривых и переходы клипов…"),
                    (Action::LookAtActor, "Взгляд на объект…"),
                    (Action::LookAtPoint, "Взгляд в центр вида"),
                    (Action::ClearLook, "Снять взгляд"),
                    (Action::PinIk, "IK: зафиксировать кисть/стопу"),
                    (Action::IkPoint, "IK: цель в центре вида"),
                    (
                        Action::ClearConstraints,
                        "Снять ограничения выбранной кости",
                    ),
                    (Action::CopyKeys, "Копировать ключи (Ctrl+C)"),
                    (Action::PasteKeys, "Вставить ключи (Ctrl+V)"),
                    (Action::RedoTimeline, "Повторить действие (Ctrl+Y)"),
                    (Action::BrowseClips, "Родные клипы актёра"),
                    (Action::PreviewClip, "Предпросмотр клипа / модели"),
                    (Action::ApplyClip, "Применить выбранный клип"),
                ],
            ),
            Action::ViewMenu => self.command_menu(
                hwnd,
                &[
                    (Action::Reset, "Кадрировать мир"),
                    (Action::PreviewSettings, "Экран предпросмотра / размер субтитров…"),
                    (Action::ResetDockLayout, "Сбросить размеры панелей"),
                    (
                        Action::ToggleClassicToolbar,
                        if self.dock.classic_toolbar {
                            "Компактная верхняя панель"
                        } else {
                            "Обычная верхняя панель"
                        },
                    ),
                    (Action::FocusActor, "К выбранному объекту (F)"),
                    (Action::LightingToggle, "Игровой / нейтральный свет"),
                    (Action::StreamToggle, "Подгрузка соседних клеток вкл/выкл"),
                    (Action::WaterViewToggle, "Вода (рабочий вид)"),
                    (Action::DetailViewToggle, "Мелкие декорации (рабочий вид)"),
                    (Action::ShadowToggle, "Динамические тени"),
                    (Action::BloomToggle, "Свечение (Bloom)"),
                    (Action::FlareToggle, "Солнечный блик"),
                ],
            ),
            Action::PreviewSettings => self.command_menu(hwnd,&[
                (Action::PreviewAspect(PreviewAspect::Auto),"Авто — оригинал Xenus 4:3 / обычный фильм 16:9"),
                (Action::PreviewAspect(PreviewAspect::Monitor),"По разрешению текущего монитора"),
                (Action::PreviewAspect(PreviewAspect::Fill),"Заполнить всю панель"),
                (Action::PreviewAspect(PreviewAspect::FourThree),"4:3 — 640×480 / 800×600 / 1024×768"),
                (Action::PreviewAspect(PreviewAspect::FiveFour),"5:4 — 1280×1024"),
                (Action::PreviewAspect(PreviewAspect::SixteenNine),"16:9 — 1280×720 / 1920×1080 / 2560×1440"),
                (Action::PreviewAspect(PreviewAspect::SixteenTen),"16:10 — 1680×1050 / 1920×1200"),
                (Action::PreviewAspect(PreviewAspect::TwentyOneNine),"21:9 — ультраширокий"),
                (Action::PreviewAspect(PreviewAspect::ThirtyTwoNine),"32:9 — сверхширокий"),
                (Action::SubtitleScale(75),"Субтитры — мелкие (75%)"),
                (Action::SubtitleScale(100),"Субтитры — обычные (100%)"),
                (Action::SubtitleScale(125),"Субтитры — крупные (125%)"),
            ]),
            Action::PreviewAspect(mode) => {
                self.dock.preview_aspect=mode;
                self.relayout_dock(hwnd);
                self.viewport_dirty=true;
                self.status=format!("Экран предпросмотра: {}",mode.label());
                if let Err(e)=self.dock.save(){self.status.push_str(&format!(" · {e}"));}
            }
            Action::SubtitleScale(scale) => {
                self.dock.subtitle_scale=Some(scale);
                self.viewport_dirty=true;
                self.status=format!("Размер субтитров: {scale}% (только предпросмотр)");
                if let Err(e)=self.dock.save(){self.status.push_str(&format!(" · {e}"));}
            }
            Action::TransformDetails => {
                self.inspector_details = !self.inspector_details;
                self.inspector_scroll = 0;
            }
            Action::EnvironmentSettings => {
                if let Err(e) = environment_dialog::open(hwnd, self.project.environment) {
                    self.status = e;
                }
            }
            Action::ImportAudio => self.import_audio(hwnd, false),
            Action::RelinkAudio => self.import_audio(hwnd, true),
            Action::SpatialAudio | Action::ClearSpatialAudio => {
                let Some(i) = self.tl_sel.and_then(|s| s.track()).filter(|i| {
                    self.project
                        .tracks
                        .get(*i)
                        .is_some_and(|t| t.audio.is_some())
                }) else {
                    self.status = "Выберите звуковую дорожку в монтаже".into();
                    return;
                };
                let point = self.renderer.as_ref().map(|g| g.spawn_point());
                self.remember();
                let clip = self.project.tracks[i].audio.as_mut().unwrap();
                if matches!(a, Action::ClearSpatialAudio) {
                    clip.clear_spatial();
                    self.status = "Звук 2D (панорама)".into();
                } else if let Some(point) = point {
                    clip.set_spatial(point, 2., 60.);
                    self.status = format!(
                        "3D-звук: {:.1}, {:.1}, {:.1} м • радиус 60 м",
                        point[0], point[1], point[2]
                    );
                } else {
                    self.status = "Сначала загрузите карту".into();
                }
            }
            Action::Mixer => {
                let selected = self
                    .tl_sel
                    .and_then(|s| s.track())
                    .and_then(|i| self.project.tracks.get(i))
                    .and_then(|t| {
                        t.audio
                            .as_ref()
                            .map(|clip| (t.rig.uid, t.name.as_str(), clip))
                    });
                if let Err(e) = mixer_dialog::open(hwnd, &self.project.mixer, selected) {
                    self.status = e;
                }
            }
            Action::NativeSubtitlesMenu => self.command_menu(hwnd, &[
                (Action::ToggleSubtitles, if self.project.burn_subtitles { "Скрыть субтитры / не встраивать в видео" } else { "Показать субтитры / встраивать в видео" }),
                (Action::SubtitleEditor, "Редактировать субтитры…"),
                (Action::RestoreNativeSubtitles, "Загрузить оригинальные субтитры Xenus"),
                (Action::ImportSrt, "Импорт SRT…"),
                (Action::ExportSrt, "Сохранить SRT…"),
            ]),
            Action::RestoreNativeSubtitles => {
                let Some((game, spec)) = self.game.as_ref().zip(self.project.native_scene.as_ref()
                    .and_then(|m| m.source_name.as_ref())
                    .and_then(|name| self.catalog.scenes.iter().find(|s| &s.name == name))) else {
                    self.status = "Откройте оригинальную кат-сцену Xenus".into();
                    return;
                };
                match vital_filmmaker::cutscene::read_native_subtitles(game, spec) {
                    Ok(mut track) => {
                        track.cues.retain(|c| c.start < self.project.duration);
                        for c in &mut track.cues { c.end = c.end.min(self.project.duration); }
                        if !self.project.subtitles.cues.is_empty() && self.project.subtitles != track {
                            if MessageBoxW(hwnd,w("Заменить текущие субтитры оригинальными из игры?").as_ptr(),w("Субтитры Xenus").as_ptr(),MB_YESNO|MB_ICONQUESTION) != IDYES { return; }
                        }
                        self.remember();
                        self.project.burn_subtitles = !track.cues.is_empty();
                        self.project.subtitles = track;
                        self.viewport_dirty = true;
                        self.status = format!("Оригинальные субтитры: {}", self.project.subtitles.cues.len());
                    }
                    Err(e) => self.status = format!("Субтитры Xenus: {e}"),
                }
            }
            Action::SubtitleEditor => {
                let span = self
                    .tl_sel
                    .and_then(|s| s.track())
                    .and_then(|i| self.project.tracks.get(i))
                    .filter(|t| t.audio.is_some())
                    .map(|t| (t.start, t.end.min(self.project.duration)));
                if let Err(e) = dialogue_dialog::open(hwnd, &self.project.subtitles, span) {
                    self.status = e;
                }
            }
            Action::ImportSrt => {
                if let Some(path) = Self::srt_dialog(hwnd, false) {
                    match vital_filmmaker::dialogue::SubtitleTrack::read_srt(&path) {
                        Ok(track) => {
                            self.remember();
                            self.project.subtitles = track;
                            self.project.burn_subtitles = true;
                            self.viewport_dirty = true;
                            self.status =
                                format!("Субтитров: {}", self.project.subtitles.cues.len());
                        }
                        Err(e) => self.status = format!("Импорт SRT: {e}"),
                    }
                }
            }
            Action::ExportSrt => {
                if let Some(path) = Self::srt_dialog(hwnd, true) {
                    match self.project.subtitles.write_srt(&path) {
                        Ok(()) => self.status = format!("SRT сохранён: {}", path.display()),
                        Err(e) => self.status = format!("SRT: {e}"),
                    }
                }
            }
            Action::ToggleSubtitles => {
                self.remember();
                self.project.burn_subtitles = !self.project.burn_subtitles;
                self.viewport_dirty = true;
                self.status = format!(
                    "Субтитры предпросмотра и видео: {}",
                    if self.project.burn_subtitles {
                        "включены"
                    } else {
                        "выключены"
                    }
                );
            }
            Action::LipSync => self.lip_sync(hwnd),
            Action::CurveEditor => {
                if let Some(t) = self.actor.and_then(|id| self.project.tracks.get(id)) {
                    let bone = self.bone_selected.and_then(|id| {
                        t.rig.channels.iter().find(|c| c.bone == id).map(|c| {
                            curve_dialog::BoneCurve {
                                bone: id,
                                name: c.name.clone(),
                                mode: c.curve,
                            }
                        })
                    });
                    if let Err(e) = curve_dialog::open(
                        hwnd,
                        t.rig.uid,
                        &t.name,
                        bone,
                        t.rig.clip_curve,
                        t.rig.crossfade,
                    ) {
                        self.status = e;
                    }
                } else {
                    self.status = "Выберите актёра для редактора кривых".into();
                }
            }
            Action::CameraFocus => {
                self.prepare_camera_edit();
                let focus = self.renderer.as_ref().and_then(|g| {
                    let point = self
                        .actor
                        .and_then(|id| {
                            self.bone_selected
                                .and_then(|b| g.bone_position(id, b))
                                .or_else(|| g.actor_world_center(id))
                        })
                        .or_else(|| g.point_at(g.width as f32 * 0.5, g.height as f32 * 0.5));
                    point.and_then(|p| g.focus_distance_for(p))
                });
                if let Some(focus) = focus {
                    let mut lens = self
                        .project
                        .director
                        .lens(self.camera_edit)
                        .unwrap_or_default();
                    lens.focus_distance = focus;
                    self.remember();
                    self.project.director.set_lens(self.camera_edit, lens);
                    if let Some(g) = self.renderer.as_mut() {
                        g.set_camera_lens(lens);
                    }
                    self.viewport_dirty = true;
                    self.status = format!(
                        "Фокус {}: {:.2} м",
                        self.camera_name(self.camera_edit),
                        focus
                    );
                } else {
                    self.status = "Не удалось определить точку фокуса перед камерой.".into();
                }
            }
            Action::CameraDof(strength) => {
                self.prepare_camera_edit();
                let mut lens = self
                    .project
                    .director
                    .lens(self.camera_edit)
                    .unwrap_or_default();
                lens.dof_strength = strength;
                self.remember();
                self.project.director.set_lens(self.camera_edit, lens);
                if let Some(g) = self.renderer.as_mut() {
                    g.set_camera_lens(lens);
                }
                self.viewport_dirty = true;
                let warning = if strength > 0.
                    && self.renderer.as_ref().is_some_and(|g| !g.dof_supported())
                {
                    " • DOF недоступен на этом GPU"
                } else if !self.preview_effects && strength > 0. {
                    " • быстрый вид без DOF, MP4 с эффектами"
                } else {
                    ""
                };
                self.status = format!("Глубина резкости: {:.0}%{warning}", strength * 100.);
            }
            Action::LookAtActor => self.constraint(hwnd, 0),
            Action::LookAtPoint => self.constraint(hwnd, 1),
            Action::IkMenu => self.command_menu(
                hwnd,
                &[
                    (Action::PinIk, "Зафиксировать текущую кисть / стопу"),
                    (Action::IkPoint, "Поставить цель IK кликом по карте"),
                    (Action::IkWeight(1.), "Вес фиксации 100%"),
                    (Action::IkWeight(0.5), "Вес фиксации 50%"),
                    (Action::IkWeight(0.25), "Вес фиксации 25%"),
                    (Action::ClearConstraints, "Снять фиксацию конечности"),
                    (Action::ClearAllIk, "Снять все IK актёра"),
                ],
            ),
            Action::PinIk => self.constraint(hwnd, 2),
            Action::IkPoint => self.constraint(hwnd, 3),
            Action::ClearConstraints => self.constraint(hwnd, 4),
            Action::ClearAllIk => {
                if let Some(id) = self.actor {
                    self.remember();
                    self.project.tracks[id].rig.ik.clear();
                    self.sync_timeline_track(id);
                    self.apply_time();
                    self.status = "Все IK-фиксации актёра сняты".into();
                }
            }
            Action::ClearLook => {
                if let Some(id) = self.actor {
                    self.remember();
                    self.project.tracks[id].rig.look_at.clear();
                    self.sync_timeline_track(id);
                    self.apply_time();
                    self.status = "Ограничение взгляда снято".into();
                }
            }
            Action::IkWeight(v) => {
                if let Some(id) = self.actor {
                    let info = self
                        .renderer
                        .as_ref()
                        .map(|g| g.bones(id))
                        .unwrap_or_default();
                    let end = self
                        .bone_selected
                        .and_then(|b| vital_filmmaker::rig::limb_chain(&info, b))
                        .map(|(ids, _)| ids[2]);
                    self.remember();
                    for c in &mut self.project.tracks[id].rig.ik {
                        if end.is_none_or(|b| b == c.end) {
                            c.weight = v.clamp(0., 1.);
                        }
                    }
                    self.sync_timeline_track(id);
                    self.apply_time();
                    self.status = format!("Вес IK: {:.0}%", v * 100.);
                }
            }
            Action::ResetDockLayout => {
                self.dock = DockPreferences {
                    classic_toolbar: self.dock.classic_toolbar,
                    preview_aspect: self.dock.preview_aspect,
                    subtitle_scale: self.dock.subtitle_scale,
                    ..Default::default()
                };
                self.timeline_large = false;
                self.finish_dock_layout(hwnd);
            }
            Action::ToggleClassicToolbar => {
                self.dock.classic_toolbar = !self.dock.classic_toolbar;
                self.relayout_dock(hwnd);
                self.status = match self.dock.save() {
                    Ok(()) if self.dock.classic_toolbar => "Обычная верхняя панель".into(),
                    Ok(()) => "Компактная верхняя панель · больше места для сцены".into(),
                    Err(e) => format!("Верхняя панель изменена; не удалось сохранить: {e}"),
                };
            }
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
                    self.load(a, true);
                }
            }
            Action::New => {
                if !self.confirm_project_change(hwnd, "Создать новый проект?") {
                    return;
                }
                audio_fades_dialog::close(hwnd);
                mixer_dialog::close(hwnd);
                curve_dialog::close(hwnd);
                dialogue_dialog::close(hwnd);
                cutscene_dialog::close(hwnd);
                camera_dialog::close(hwnd);
                self.tl_history.clear();
                self.tl_redo.clear();
                self.tl_multi.clear();
                self.key_clipboard = Default::default();
                self.autosave_at = Instant::now();
                self.tl_view = TimelineView::default();
                self.tl_sel = None;
                self.cut_sel = None;
                self.cut_drag = None;
                self.camera_edit = 0;
                self.camera_view = CameraView::Free;
                self.camera_active = None;
                self.project = Project::default();
                self.renderer = None;
                self.world_asset = None;
                self.world_stream = None;
                self.loaded_region = None;
                self.actor = None;
                self.file = None;
                self.t = 0.;
                self.stop_playback();
                self.mark_saved();
                self.status = "Создана новая сцена".into();
                self.draw_view();
            }
            Action::Save => {
                self.save_current_project(hwnd);
            }
            Action::Open => {
                if let Some(path) = Self::file_dialog(hwnd, false) {
                    match Project::load(&path) {
                        Ok(proj) => {
                            let world_id = proj
                                .tracks
                                .iter()
                                .find(|t| matches!(t.kind, Kind::Cell | Kind::Level))
                                .map(|t| t.key.clone());
                            let asset = world_id
                                .as_ref()
                                .and_then(|id| self.catalog.assets.iter().find(|a| &a.key == id))
                                .cloned();
                            if world_id.is_some() && asset.is_none() {
                                self.status="Карта проекта отсутствует в каталоге; текущий проект не изменён.".into();
                                return;
                            }
                            if !self.confirm_project_change(hwnd, "Открыть другой проект?")
                            {
                                return;
                            }
                            let old = std::mem::replace(&mut self.project, proj);
                            let old_edit = self.camera_edit;
                            let old_view = self.camera_view;
                            let old_active = self.camera_active;
                            let old_t = self.t;
                            self.camera_edit = 0;
                            self.camera_view = CameraView::Program;
                            self.camera_active = None;
                            self.t = 0.;
                            self.stop_playback();
                            let loaded = if let Some(a) = asset {
                                self.load(a, false)
                            } else {
                                self.renderer = None;
                                self.world_asset = None;
                                self.world_stream = None;
                                self.loaded_region = None;
                                self.draw_view();
                                true
                            };
                            if !loaded {
                                self.project = old;
                                self.camera_edit = old_edit;
                                self.camera_view = old_view;
                                self.camera_active = old_active;
                                self.t = old_t;
                                self.status = format!(
                                    "{} • текущий проект сохранён в редакторе",
                                    self.status
                                );
                                return;
                            }
                            audio_fades_dialog::close(hwnd);
                            mixer_dialog::close(hwnd);
                            curve_dialog::close(hwnd);
                            dialogue_dialog::close(hwnd);
                            cutscene_dialog::close(hwnd);
                            camera_dialog::close(hwnd);
                            self.tl_history.clear();
                            self.tl_redo.clear();
                            self.tl_multi.clear();
                            self.tl_sel = None;
                            self.cut_sel = None;
                            self.cut_drag = None;
                            self.key_clipboard = Default::default();
                            let recovered =
                                path.file_name().and_then(|v| v.to_str()).is_some_and(|v| {
                                    let v = v.to_ascii_lowercase();
                                    v.contains(".autosave.")
                                        || v.contains(".previous.")
                                        || v == "recovery.vfs.json"
                                });
                            self.file = if recovered { None } else { Some(path) };
                            self.mark_saved();
                            self.sync_tree();
                            if world_id.is_none() {
                                self.status = "Проект открыт. Выберите карту.".into();
                            }
                        }
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            Action::Key => {
                if self.record_camera_key() {
                    self.status = format!(
                        "Ключ {} • {:.2} с",
                        self.camera_name(self.camera_edit),
                        self.t
                    );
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
                self.prepare_camera_edit();
                if let Some(TLSelection::Camera(i)) = self.tl_sel {
                    if self.camera_keys().get(i).is_some() {
                        self.remember();
                        if let Some(k) = self
                            .project
                            .camera_keys_mut(self.camera_edit)
                            .and_then(|v| v.get_mut(i))
                        {
                            k.interpolation = mode;
                        }
                        self.status = format!("Переход от ключа: {}", mode.label());
                        self.apply_time();
                    }
                }
            }
            Action::DeleteKey => {
                self.prepare_camera_edit();
                let before = TLSnapshot::take(&self.project);
                let changed = if let Some(TLSelection::Camera(i)) = self.tl_sel {
                    timeline::delete_camera(
                        &mut self.project,
                        TLSelection::Camera(i),
                        self.camera_edit,
                    )
                } else {
                    timeline::delete_camera_key_at(&mut self.project, self.camera_edit, self.t)
                };
                if changed {
                    self.push_history(before);
                    self.tl_sel = None;
                    self.tl_multi.clear();
                    self.cut_sel = None;
                    self.show_camera(self.camera_edit, self.t);
                    self.sync_tree();
                    self.viewport_dirty = true;
                    self.status = "Один ключ камеры удалён.".into();
                } else {
                    self.status = "На этом кадре нет ключа выбранной камеры.".into();
                }
            }
            Action::Play => {
                self.preview_end = None;
                if self.renderer.is_none()
                    && self.project.camera.len() < 2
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
                    if self.playing {
                        if self.t >= self.project.duration {
                            self.t = 0.;
                        }
                        self.show_director(self.t);
                    }
                    self.last = Instant::now();
                }
            }
            Action::Reset => {
                if let Some(a) = self.world_asset.clone() {
                    self.load(a, false);
                }
            }
            Action::DurationSettings => {
                if let Err(e) = duration_dialog::open(hwnd, self.project.duration) {
                    self.status = e;
                }
            }
            Action::ExportMovie => self.begin_movie(hwnd, false, false),
            Action::ExportAvi => self.begin_movie(hwnd, false, true),
            Action::QueueAdd => self.begin_movie(hwnd, true, false),
            Action::QueueStart => self.start_queue(hwnd),
            Action::QueueManage => self.manage_queue(hwnd),
            Action::SplitTimeline => self.split_timeline(),
            Action::DeleteTimeline => self.delete_timeline(),
            Action::UndoTimeline => self.undo_timeline(),
            Action::RedoTimeline => self.redo_timeline(),
            Action::CopyKeys => self.copy_keys(),
            Action::CameraFree => {
                self.stop_playback();
                self.free_camera();
                self.status = format!(
                    "Свободная камера; новые ключи — {}",
                    self.camera_name(self.camera_edit)
                );
            }
            Action::CameraProgram => {
                self.stop_playback();
                self.show_director(self.t);
                self.status = "Монтажная камера: склейки при перемотке и воспроизведении.".into();
            }
            Action::CameraSettings => {
                self.prepare_camera_edit();
                let fov = self.renderer.as_ref().map(|g| g.camera.hfov).unwrap_or(75.);
                let lens = self
                    .project
                    .director
                    .lens(self.camera_edit)
                    .unwrap_or_default();
                if let Err(e) = camera_dialog::open(
                    hwnd,
                    self.camera_edit,
                    self.camera_name(self.camera_edit),
                    self.t,
                    fov,
                    lens,
                ) {
                    self.status = e;
                }
            }
            Action::ChooseCamera => {
                let m = CreatePopupMenu();
                let ids: Vec<u32> = std::iter::once(0)
                    .chain(self.project.director.cameras.iter().map(|c| c.id))
                    .collect();
                for (i, id) in ids.iter().enumerate() {
                    AppendMenuW(
                        m,
                        MF_STRING
                            | if *id == self.camera_edit {
                                MF_CHECKED
                            } else {
                                0
                            },
                        i + 1,
                        w(self.camera_name(*id)).as_ptr(),
                    );
                }
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let choice =
                    TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
                DestroyMenu(m);
                if let Some(id) = choice.checked_sub(1).and_then(|i| ids.get(i as usize)) {
                    self.choose_camera(*id);
                }
            }
            Action::NewCamera => {
                self.stop_playback();
                if let Some(k) = self.renderer.as_ref().map(|g| g.camera.key(self.t)) {
                    let before = TLSnapshot::take(&self.project);
                    let mut ordinal = 2;
                    let name = loop {
                        let n = format!("Камера {ordinal}");
                        if std::iter::once(self.project.director.main_name.as_str())
                            .chain(
                                self.project
                                    .director
                                    .cameras
                                    .iter()
                                    .map(|c| c.name.as_str()),
                            )
                            .all(|s| s != n)
                        {
                            break n;
                        }
                        ordinal += 1;
                    };
                    if let Some(id) = self.project.director.create(name, k) {
                        self.push_history(before);
                        self.choose_camera(id);
                        self.tl_sel = Some(TLSelection::Camera(0));
                        self.sync_tree();
                        self.status = "Камера создана. Имя и оптика — в настройках камеры.".into();
                    }
                }
            }
            Action::CameraCut => {
                self.stop_playback();
                if self.camera_keys().is_empty() {
                    self.status = "Сначала запишите ключ выбранной камеры.".into();
                    return;
                }
                let before = TLSnapshot::take(&self.project);
                let at = ((self.t * self.project.fps.max(1) as f32).round()
                    / self.project.fps.max(1) as f32)
                    .min(self.project.duration);
                if self.project.director.set_cut(at, self.camera_edit) {
                    self.push_history(before);
                    self.cut_sel = self
                        .project
                        .director
                        .cuts
                        .iter()
                        .position(|c| (c.t - at).abs() <= 0.0001);
                    self.tl_sel = None;
                    self.tl_multi.clear();
                    self.t = at;
                    self.show_director(at);
                    self.status = format!(
                        "Склейка: {} • {:.2} с",
                        self.camera_name(self.camera_edit),
                        at
                    );
                }
            }
            Action::DeleteCameraCut => self.delete_cut(),
            Action::DeleteCamera => {
                self.stop_playback();
                let before = TLSnapshot::take(&self.project);
                if self.project.director.delete(self.camera_edit) {
                    self.push_history(before);
                    self.choose_camera(0);
                    self.sync_tree();
                    self.status = "Камера и её склейки удалены; Ctrl+Z — отмена.".into();
                } else {
                    self.status = "Основную камеру удалить нельзя.".into();
                }
            }
            Action::CameraFov(deg) => {
                self.prepare_camera_edit();
                let id = self.camera_edit;
                let Some(lens) = self.project.director.lens(id) else {
                    return;
                };
                self.apply_camera_settings(camera_dialog::CameraChange {
                    id,
                    name: self.camera_name(id).to_owned(),
                    at: self.t,
                    hfov: deg,
                    fov_changed: true,
                    lens,
                });
            }
            Action::PasteKeys => self.paste_keys(),
            Action::PreviewEffects => {
                self.preview_effects = !self.preview_effects;
                if let Some(g) = self.renderer.as_mut() {
                    g.preview_effects = self.preview_effects;
                    if self.preview_effects {
                        g.show_water = true;
                        g.show_details = true;
                        g.shadows_enabled = true;
                        g.bloom_enabled = true;
                        g.flares_enabled = true;
                        g.use_game_light = true;
                    }
                }
                self.viewport_dirty = true;
                self.status = if self.preview_effects {
                    "Полный предпросмотр: игровые эффекты и анимация окружения"
                } else {
                    "Быстрый предпросмотр: окружение статично, монтаж активен. MP4 — все эффекты."
                }
                .into();
            }
            Action::StreamToggle => {
                self.stream_enabled = !self.stream_enabled;
                if !self.stream_enabled {
                    if let Some(stream) = self.world_stream.as_mut() {
                        stream.cancel();
                        if let Some(plan) = self.loaded_region.clone() {
                            let _ = stream.mark_loaded(plan);
                        }
                    }
                } else if let Some(stream) = self.world_stream.as_mut() {
                    stream.retry();
                }
                self.status = if self.stream_enabled {
                    "Подгрузка клеток включена"
                } else {
                    "Подгрузка остановлена: текущие клетки остаются"
                }
                .into();
            }
            Action::WaterViewToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.show_water = !g.show_water;
                    self.viewport_dirty = true;
                    self.status = if g.show_water {
                        "Вода отображается"
                    } else {
                        "Вода скрыта только для диагностики; экспорт не изменится"
                    }
                    .into();
                }
            }
            Action::DetailViewToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.show_details = !g.show_details;
                    self.viewport_dirty = true;
                    self.status = if g.show_details {
                        "Мелкие декорации отображаются"
                    } else {
                        "Мелкие декорации скрыты только в рабочем виде"
                    }
                    .into();
                }
            }
            Action::BloomToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.bloom_enabled = !g.bloom_enabled;
                    self.viewport_dirty = true;
                    self.status = if g.bloom_enabled {
                        "Свечение включено"
                    } else {
                        "Свечение выключено"
                    }
                    .into();
                }
            }
            Action::FlareToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.flares_enabled = !g.flares_enabled;
                    self.viewport_dirty = true;
                    self.status = if g.flares_enabled {
                        "Солнечный блик включён"
                    } else {
                        "Солнечный блик выключен"
                    }
                    .into();
                }
            }
            Action::ShadowToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.shadows_enabled = !g.shadows_enabled;
                    self.viewport_dirty = true;
                    self.status = if g.shadows_enabled {
                        "Динамические тени включены"
                    } else {
                        "Динамические тени выключены"
                    }
                    .into();
                }
            }
            Action::LightingToggle => {
                if let Some(g) = self.renderer.as_mut() {
                    g.use_game_light = !g.use_game_light;
                    self.viewport_dirty = true;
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
    fn project_digest(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let data = serde_json::to_vec(&self.project).ok()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        data.hash(&mut h);
        Some(h.finish())
    }
    fn mark_saved(&mut self) {
        self.dirty_since_save = false;
        self.autosave_dirty = false;
        self.saved_project_digest = self.project_digest();
    }
    fn has_unsaved_project(&self) -> bool {
        if self.dirty_since_save {
            return true;
        }
        if let Some(saved) = self.saved_project_digest {
            return self.project_digest() != Some(saved);
        }
        !self.project.tracks.is_empty()
            || !self.project.camera.is_empty()
            || !self.project.director.cameras.is_empty()
    }
    unsafe fn save_current_project(&mut self, hwnd: HWND) -> bool {
        let path = self.file.clone().or_else(|| Self::file_dialog(hwnd, true));
        let Some(p) = path else {
            return false;
        };
        match self.project.save(&p) {
            Ok(()) => {
                self.file = Some(p);
                self.mark_saved();
                self.status = "Проект сохранён".into();
                true
            }
            Err(e) => {
                self.status = e.to_string();
                MessageBoxW(
                    hwnd,
                    w(&format!("Не удалось сохранить проект: {e}")).as_ptr(),
                    w("Сохранение").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
                false
            }
        }
    }
    unsafe fn confirm_project_change(&mut self, hwnd: HWND, reason: &str) -> bool {
        if !self.prepare_render(hwnd) {
            return false;
        }
        if !self.has_unsaved_project() {
            return true;
        }
        self.stop_playback();
        let text=format!("{reason}\n\nСохранить текущий проект перед продолжением?\nДа — сохранить; Нет — продолжить без сохранения; Отмена — остаться.");
        match MessageBoxW(
            hwnd,
            w(&text).as_ptr(),
            w("Несохранённые изменения").as_ptr(),
            MB_YESNOCANCEL | MB_ICONWARNING,
        ) {
            IDYES => self.save_current_project(hwnd),
            IDNO => true,
            _ => false,
        }
    }
    fn remember(&mut self) {
        self.push_history(TLSnapshot::take(&self.project));
    }
    fn push_history(&mut self, s: TLSnapshot) {
        self.autosave_dirty = true;
        self.dirty_since_save = true;
        self.audio_cache_dirty = true;
        self.tl_redo.clear();
        self.tl_history.push(s);
        if self.tl_history.len() > 24 {
            self.tl_history.remove(0);
        }
    }
    fn camera_keys(&self) -> &[vital_filmmaker::project::CameraKey] {
        self.project
            .camera_keys(self.camera_edit)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    fn selected_key(&self, sel: TLSelection) -> bool {
        self.tl_sel == Some(sel) || self.tl_multi.contains(&sel)
    }
    fn copy_keys(&mut self) {
        let mut keys = self.tl_multi.clone();
        if let Some(s) = self.tl_sel {
            keys.push(s)
        }
        self.key_clipboard = vital_filmmaker::editing::KeyClipboard::capture_camera(
            &self.project,
            &keys,
            self.camera_edit,
        );
        self.status = format!(
            "Ключей скопировано: {} • Ctrl+V в позицию курсора",
            self.key_clipboard.len()
        );
    }
    unsafe fn paste_keys(&mut self) {
        let previous = TLSnapshot::take(&self.project);
        match self
            .key_clipboard
            .paste_into_camera(&mut self.project, self.t, self.camera_edit)
        {
            Ok(n) => {
                self.push_history(previous);
                self.tl_multi.clear();
                self.tl_sel = None;
                self.cut_sel = None;
                self.refresh_camera_view();
                for i in 0..self.project.tracks.len() {
                    self.sync_timeline_track(i)
                }
                self.apply_time();
                self.status = format!("Вставлено ключей: {n}");
            }
            Err(e) => self.status = e.into(),
        }
    }
    fn maybe_autosave(&mut self) {
        if !self.autosave_dirty
            || self.playing
            || self.drag
            || self.tl_drag.is_some()
            || self.export.is_some()
            || self.autosave_at.elapsed().as_secs() < 60
        {
            return;
        }
        self.autosave_at = Instant::now();
        let path = if let Some(p) = self.file.as_ref() {
            p.with_extension("autosave.vfs.json")
        } else if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            PathBuf::from(dir)
                .join("VitalFilmmaker")
                .join("recovery.vfs.json")
        } else {
            return;
        };
        if let Some(dir) = path.parent() {
            if std::fs::create_dir_all(dir).is_err() {
                return;
            }
        }
        match self.project.save_recovery(&path) {
            Ok(_) => {
                self.autosave_dirty = false;
            }
            Err(e) => self.status = format!("Автосохранение: {e}"),
        }
    }
    fn time_rect(&self) -> (i32, i32, i32, i32, i32) {
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
        let left = l.timeline.left + 156;
        let right = l.timeline.right - 12;
        let y = l.timeline.top + 76;
        let camera = y + 23;
        let first = camera + 49;
        (left, right, y, camera, first)
    }
    fn rows_visible(&self) -> usize {
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
        let (_, _, _, _, first) = self.time_rect();
        ((l.timeline.bottom - first - 28) / 34).max(1) as usize
    }
    fn scroll_rect(&self) -> (RECT, RECT) {
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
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
        let mut keys: Vec<f32> = self.camera_keys().iter().map(|k| k.t).collect();
        keys.extend(self.project.director.cuts.iter().map(|c| c.t));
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
            || y >= layout(self.width, self.height, self.timeline_large, self.dock)
                .timeline
                .bottom
                - 26
        {
            return None;
        }
        if y >= cam && y < cam + 23 {
            for (i, k) in self.camera_keys().iter().enumerate() {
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
    fn hit_cut(&self, x: i32, y: i32) -> Option<usize> {
        let (left, right, _, cam, first) = self.time_rect();
        if x < left || x > right || y < cam + 25 || y >= first {
            return None;
        }
        self.project
            .director
            .cuts
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let d = (self.time_x(c.t) - x).abs();
                (d <= 8).then_some((i, d))
            })
            .min_by_key(|(_, d)| *d)
            .map(|(i, _)| i)
    }
    unsafe fn delete_cut(&mut self) {
        self.stop_playback();
        let idx = self
            .cut_sel
            .filter(|i| self.project.director.cuts.get(*i).is_some())
            .or_else(|| {
                let frame = (self.t * self.project.fps.max(1) as f32).round();
                self.project
                    .director
                    .cuts
                    .iter()
                    .enumerate()
                    .find(|(_, c)| (c.t * self.project.fps.max(1) as f32).round() == frame)
                    .map(|(i, _)| i)
            });
        let Some(i) = idx else {
            self.status = "Выберите золотую склейку в отдельной строке.".into();
            return;
        };
        let before = TLSnapshot::take(&self.project);
        if timeline::remove_cut(&mut self.project, i) {
            self.push_history(before);
            self.cut_sel = None;
            self.show_director(self.t);
            self.status = "Склейка удалена • Ctrl+Z — отмена".into();
        }
    }
    unsafe fn drag_cut(&mut self, hwnd: HWND, x: i32) {
        let now = self.time_at(x);
        let Some(d) = self.cut_drag.as_ref() else {
            return;
        };
        let target = (d.old_time + now - d.origin).clamp(0., self.project.duration);
        let before_cuts = d.before.director.cuts.clone();
        let original = d.original_index;
        let old_time = d.old_time;
        let previous = std::mem::replace(&mut self.project.director.cuts, before_cuts);
        match timeline::move_cut(&mut self.project, original, target) {
            Ok(i) => {
                self.cut_sel = Some(i);
                self.t = self.project.director.cuts[i].t;
                if let Some(d) = self.cut_drag.as_mut() {
                    d.changed = (self.t - old_time).abs() > 0.0001;
                }
                self.show_director(self.t);
                self.viewport_dirty = true;
            }
            Err(e) => {
                self.project.director.cuts = previous;
                self.status = e.into();
            }
        }
        InvalidateRect(hwnd, null(), 0);
    }
    unsafe fn finish_cut(&mut self, hwnd: HWND) {
        if let Some(d) = self.cut_drag.take() {
            if d.changed {
                self.push_history(d.before);
                self.status = "Склейка перемещена • Ctrl+Z — отмена".into();
            }
            ReleaseCapture();
            InvalidateRect(hwnd, null(), 0);
        }
    }
    unsafe fn begin_timeline(&mut self, hwnd: HWND, x: i32, y: i32) {
        let (left, right, ruler, cam, first) = self.time_rect();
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
        if let Some(i) = self.hit_cut(x, y) {
            self.tl_sel = None;
            self.tl_multi.clear();
            self.cut_sel = Some(i);
            let at = self.project.director.cuts[i].t;
            self.t = at;
            self.show_director(at);
            self.cut_drag = Some(CutDrag {
                original_index: i,
                origin: self.time_at(x),
                old_time: at,
                before: TLSnapshot::take(&self.project),
                changed: false,
            });
            self.status = "Выбрана склейка • перетащите для перемещения, Delete — удалить".into();
            SetCapture(hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        self.cut_sel = None;
        if x >= left && x <= right && y >= cam + 25 && y < first {
            self.camera_view = CameraView::Program;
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
            if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0
                && matches!(
                    sel,
                    TLSelection::Camera(_) | TLSelection::ActorKey(..) | TLSelection::BoneKey(..)
                )
            {
                if let Some(prev) = self.tl_sel.take() {
                    if matches!(
                        prev,
                        TLSelection::Camera(_)
                            | TLSelection::ActorKey(..)
                            | TLSelection::BoneKey(..)
                    ) && !self.tl_multi.contains(&prev)
                    {
                        self.tl_multi.push(prev)
                    }
                }
                if let Some(i) = self.tl_multi.iter().position(|k| *k == sel) {
                    self.tl_multi.remove(i);
                } else {
                    self.tl_multi.push(sel);
                }
                self.status = format!("Выбрано ключей: {} • Ctrl+C / Ctrl+V", self.tl_multi.len());
                InvalidateRect(hwnd, null(), 0);
                return;
            }
            self.tl_multi.clear();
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
                self.t = self.camera_keys()[i].t;
                self.show_camera(self.camera_edit, self.t);
                self.apply_time();
            }
            let mut d = TLDrag::new(&self.project, sel, mode, self.time_at(x));
            d.camera_id = self.camera_edit;
            self.tl_drag = Some(d);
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
            self.tl_multi.clear();
            self.cut_sel = None;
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
        } else if x < left && y >= cam && y < cam + 23 {
            self.choose_camera(self.camera_edit);
        } else if x < left && y >= cam + 25 && y < first {
            self.show_director(self.t);
        } else if x >= left && x <= right && y >= ruler {
            self.tl_sel = None;
            self.tl_multi.clear();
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
                } else if let TLSelection::Camera(j) = sel {
                    if let Some(k) = self.camera_keys().get(j) {
                        self.t = k.t;
                        self.show_camera(self.camera_edit, self.t);
                    }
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
        if self.cut_sel.is_some() {
            self.delete_cut();
            return;
        }
        if !self.tl_multi.is_empty() {
            let before = TLSnapshot::take(&self.project);
            let mut selected = self.tl_multi.clone();
            if let Some(s) = self.tl_sel {
                if matches!(
                    s,
                    TLSelection::Camera(_) | TLSelection::ActorKey(..) | TLSelection::BoneKey(..)
                ) {
                    selected.push(s);
                }
            }
            match timeline::delete_selected_keys(&mut self.project, &selected, self.camera_edit) {
                Ok(n) if n > 0 => {
                    self.push_history(before);
                    self.tl_multi.clear();
                    self.tl_sel = None;
                    for i in 0..self.project.tracks.len() {
                        self.sync_timeline_track(i);
                    }
                    self.refresh_camera_view();
                    self.apply_time();
                    self.sync_tree();
                    self.status = format!("Удалено ключей: {n} • Ctrl+Z — отмена");
                }
                Ok(_) => {}
                Err(e) => {
                    self.tl_multi.clear();
                    self.tl_sel = None;
                    self.status = e.into();
                }
            }
            return;
        }
        let Some(sel) = self.tl_sel else {
            self.status = "Выделите клип, ключ или дорожку.".into();
            return;
        };
        let before = TLSnapshot::take(&self.project);
        if timeline::delete_camera(&mut self.project, sel, self.camera_edit) {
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
            self.cut_sel = None;
            self.tl_multi.clear();
            self.refresh_camera_view();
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
            self.tl_redo.push(TLSnapshot::take(&self.project));
            s.restore(&mut self.project);
            if !self.project.director.contains(self.camera_edit) {
                self.camera_edit = 0;
            }
            self.audio_cache_dirty = true;
            self.audio.stop();
            self.playing = false;
            self.autosave_dirty = true;
            self.dirty_since_save = true;
            self.tl_multi.clear();
            self.cut_sel = None;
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
            self.refresh_camera_view();
            self.apply_time();
            self.sync_tree();
            self.status = "Монтажное действие отменено".into();
        } else {
            self.status = "Нет действий для отмены".into();
        }
    }
    unsafe fn redo_timeline(&mut self) {
        if let Some(s) = self.tl_redo.pop() {
            self.tl_history.push(TLSnapshot::take(&self.project));
            s.restore(&mut self.project);
            if !self.project.director.contains(self.camera_edit) {
                self.camera_edit = 0;
            }
            self.audio_cache_dirty = true;
            self.audio.stop();
            self.playing = false;
            self.autosave_dirty = true;
            self.dirty_since_save = true;
            self.tl_multi.clear();
            self.cut_sel = None;
            self.tl_sel = None;
            self.actor = None;
            if let Some(g) = self.renderer.as_mut() {
                g.clear_actors();
                if g.environment != self.project.environment {
                    let _ = g.set_environment(self.project.environment);
                }
            }
            self.restore_actors();
            self.refresh_camera_view();
            self.apply_time();
            self.sync_tree();
            self.status = "Монтажное действие повторено".into();
        } else {
            self.status = "Нет действий для повтора".into();
        }
    }
    unsafe fn timeline_point(&mut self, hwnd: HWND, x: i32) {
        self.seek(self.time_at(x));
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
        InvalidateRect(hwnd, &l.timeline, 0);
    }
    unsafe fn paint_timeline(&self, dc: HDC) {
        let l = layout(self.width, self.height, self.timeline_large, self.dock);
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
        for pair in self.camera_keys().windows(2) {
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
        for (i, k) in self.camera_keys().iter().enumerate() {
            let p = self.time_x(k.t);
            fill(
                dc,
                r(p - 4, cam + 4, 9, 15),
                if self.selected_key(TLSelection::Camera(i)) {
                    GOLD
                } else {
                    ACC
                },
            );
        }
        fill(dc, r(x, cam + 25, tw, 23), rgb(38, 43, 48));
        for (i, cut) in self.project.director.cuts.iter().enumerate() {
            let p = self.time_x(cut.t);
            if self.cut_sel == Some(i) {
                fill(dc, r(p - 5, cam + 26, 11, 21), SELECTED);
            }
            fill(
                dc,
                r(p - 2, cam + 28, 5, 17),
                if self.cut_sel == Some(i) { ACC } else { GOLD },
            );
            if let Some(name) = self.project.director.name(cut.camera_id) {
                txt(
                    dc,
                    self.small,
                    if self.cut_sel == Some(i) { ACC } else { GOLD },
                    p + 5,
                    cam + 27,
                    name,
                );
            }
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
                            if self.selected_key(TLSelection::BoneKey(i, c, j)) {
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
                        if self.selected_key(TLSelection::BoneKey(i, c, j)) {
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
                    if self.selected_key(TLSelection::ActorKey(i, j)) {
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

        clipped(
            dc,
            self.regular,
            FG,
            r(l.timeline.left + 8, cam + 2, 142, 23),
            self.project
                .director
                .name(self.camera_edit)
                .unwrap_or("Камера"),
        );
        clipped(
            dc,
            self.regular,
            GOLD,
            r(l.timeline.left + 8, cam + 25, 142, 23),
            "Склейки монтажа",
        );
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
                "Ctrl+клик: ключи • Ctrl+C/V • Ctrl+Z/Y • Ctrl+колесо {:.1}×",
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
            && matches!(self.tl_sel, Some(TLSelection::Camera(i)) if self.camera_keys().get(i).is_some())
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
        let mut l = layout(self.width, self.height, self.timeline_large, self.dock);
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
        let context_start = l.buttons.len();
        let actions: &[(Action, &str, i32)] = match self.workspace {
            0 => &[
                (Action::Add, "＋ Ресурс", 110),
                (Action::EnvironmentSettings, "◉ Окружение", 140),
                (Action::StreamToggle, "Клетки мира", 130),
                (Action::ViewMenu, "Вид и графика ▾", 153),
                (Action::FocusActor, "К объекту", 115),
            ],
            1 => &[
                (Action::NewCamera, "＋ Камера", 120),
                (Action::ChooseCamera, "Камеры сцены ▾", 150),
                (Action::CameraCut, "＋ Склейка", 120),
                (Action::Key, "＋ Ключ камеры", 150),
                (Action::CameraFocus, "◎ Фокус", 110),
                (Action::CamerasMenu, "Линза и FOV ▾", 135),
            ],
            2 => &[
                (Action::BrowseClips, "Клипы актёра", 138),
                (Action::CurveEditor, "◈ График кривых", 160),
                (Action::BonePanel, "Скелет", 95),
                (Action::IkMenu, "◎ IK · Цели ▾", 133),
                (Action::LookAtActor, "Взгляд на объект", 150),
                (Action::AnimationMenu, "Ещё ▾", 90),
            ],
            3 => &[
                (Action::ImportAudio, "＋ Импорт аудио", 145),
                (Action::Mixer, "♫ Микшер", 125),
                (Action::SpatialAudio, "◎ 3D-звук", 115),
                (Action::LipSync, "Речь · Lip-sync", 141),
                (Action::SubtitleEditor, "Субтитры / текст", 140),
                (Action::MediaMenu, "Медиа ▾", 95),
            ],
            4 => &[
                (Action::CopyKeys, "Копировать", 125),
                (Action::PasteKeys, "Вставить", 110),
                (Action::UndoTimeline, "↶ Отменить", 125),
                (Action::RedoTimeline, "↷ Повторить", 127),
                (Action::SplitTimeline, "Разрезать", 105),
                (Action::DurationSettings, "Длительность", 135),
            ],
            6 => &[
                (Action::NativeImport, "Открыть SCENE…", 155),
                (Action::NativeNew, "＋ Игровая сцена", 155),
                (Action::NativeExport, "◆ Экспорт RF2", 150),
                (Action::ExportAvi, "▶ Экспорт AVI (WMV3)", 185),
                (Action::CamerasMenu, "Камеры ▾", 110),
                (Action::AnimationMenu, "Анимация ▾", 120),
                (Action::NativeSubtitlesMenu, "Субтитры ▾", 135),
                (Action::PreviewSettings, "Экран ▾", 100),
            ],
            _ => &[
                (Action::QueueAdd, "＋ В очередь", 145),
                (Action::QueueStart, "▶ Запустить очередь", 175),
                (Action::QueueManage, "Задания", 113),
                (Action::ToggleSubtitles, "Субтитры MP4", 143),
                (Action::ExportSrt, "SRT", 80),
            ],
        };
        let total: i32 = actions.iter().map(|(_, _, w)| *w + 6).sum();
        let scale = ((self.width - 18) as f32 / total as f32).min(1.);
        let mut x = 9;
        let toolbar = toolbar_geometry(self.dock.classic_toolbar);
        for (act, label, width) in actions {
            let ww = ((*width + 6) as f32 * scale).floor() as i32;
            l.buttons.push((
                r(x, toolbar.context_y, ww - 5, toolbar.button_h),
                *act,
                *label,
            ));
            x += ww;
        }
        let context = l.buttons.split_off(context_start);
        let n = context.len();
        l.buttons
            .splice(l.inspector_start..l.inspector_start, context);
        l.inspector_start += n;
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
        ) || (matches!(act, Action::BrowseClips)
            && a.top >= toolbar_geometry(self.dock.classic_toolbar).panel_top);
        if transform {
            return self.inspector_actor();
        }
        if matches!(act, Action::BrowseClips) {
            return self.actor.is_some();
        }
        if matches!(act, Action::CameraTransition(_)) {
            return self.inspector_camera();
        }
        true
    }
    unsafe fn paint(&self, dc: HDC) {
        let l = self.ui_layout();
        fill(dc, r(0, 0, self.width, self.height), BG);
        let toolbar = toolbar_geometry(self.dock.classic_toolbar);
        fill(dc, r(0, 0, self.width, toolbar.main_bottom), HEADER);
        fill(
            dc,
            r(
                0,
                toolbar.main_bottom,
                self.width,
                toolbar.context_bottom - toolbar.main_bottom,
            ),
            rgb(22, 33, 45),
        );
        fill(dc, r(0, toolbar.main_bottom - 1, self.width, 1), LINE);
        fill(dc, r(0, toolbar.context_bottom - 1, self.width, 1), LINE);

        if self.dock.classic_toolbar {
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
        }
        for a in [l.left, l.view, l.right, l.timeline] {
            rounded(dc, a, PANEL, LINE, 13);
        }
        for divider in [Divider::Left, Divider::Right, Divider::Bottom] {
            let b = divider_rect(&l, divider);
            let hot = self.dock_hover == Some(divider)
                || self
                    .dock_drag
                    .as_ref()
                    .is_some_and(|d| d.divider == divider);
            let color = if hot { ACC } else { LINE };
            if divider == Divider::Bottom {
                let cy = (b.top + b.bottom) / 2;
                let cx = (b.left + b.right) / 2;
                fill(
                    dc,
                    r(b.left + 4, cy, b.right - b.left - 8, 1),
                    if hot { ACC } else { LINE },
                );
                rounded(dc, r(cx - 24, cy - 2, 48, 5), color, color, 3);
            } else {
                let cx = (b.left + b.right) / 2;
                let cy = (b.top + b.bottom) / 2;
                fill(dc, r(cx, b.top + 3, 1, b.bottom - b.top - 6), color);
                rounded(dc, r(cx - 2, cy - 20, 5, 40), color, color, 3);
            }
        }
        // The parent window clips child HWNDs (WS_CLIPCHILDREN), leaving
        // actual black mattes around the fitted viewport. No overlay can
        // intercept picking or obscure the subtitles of the picture itself.
        fill(dc, l.preview, rgb(5, 6, 8));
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
            Some(TLSelection::Camera(i)) => self.camera_keys().get(i),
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
            let active = matches!(act,Action::Workspace(mode) if *mode==self.workspace)
                || (matches!(act, Action::CameraProgram)
                    && self.camera_view == CameraView::Program)
                || (matches!(act, Action::CameraFree) && self.camera_view == CameraView::Free)
                || (matches!(act, Action::ProjectTree) && self.project_panel)
                || (matches!(act, Action::ResourceBrowser)
                    && !self.project_panel
                    && !self.bone_panel)
                || (matches!(act, Action::BonePanel) && self.bone_panel)
                || (matches!(act, Action::PreviewEffects) && self.preview_effects)
                || (matches!(act, Action::NativeSubtitlesMenu | Action::ToggleSubtitles) && self.project.burn_subtitles)
                || matches!(act,Action::CameraTransition(mode) if cam_sel.is_some_and(|k|k.interpolation==*mode))
                || matches!(act,Action::TransformMode(mode) if self.rotate_gizmo==*mode);
            let primary = matches!(
                act,
                Action::Load
                    | Action::ExportMovie
                    | Action::ExportAvi
                    | Action::Key
                    | Action::CurveEditor
                    | Action::Mixer
                    | Action::NewCamera
                    | Action::QueueStart
            );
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
            if matches!(act,Action::Workspace(mode) if *mode==self.workspace) {
                fill(
                    dc,
                    r(a.left + 9, a.bottom - 3, (a.right - a.left - 18).max(1), 2),
                    ACC,
                );
            }
            let label = if matches!(act, Action::Play) {
                if self.playing {
                    "Ⅱ Пауза"
                } else {
                    "▶ Пуск"
                }
            } else if matches!(act, Action::PreviewEffects) {
                if self.preview_effects {
                    "Эффекты: вкл"
                } else {
                    "Эффекты: выкл"
                }
            } else if matches!(act, Action::TransformDetails) && self.inspector_details {
                "Точные настройки ▴"
            } else if matches!(act, Action::ExportMovie) && self.export.is_some() {
                "Отмена экспорта"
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
        clipped(
            dc,
            self.bold,
            FG,
            r(
                l.view.left + 24,
                l.view.top + 5,
                (l.view.right - l.view.left - 184).clamp(100, 300),
                25,
            ),
            &match self.camera_view {
                CameraView::Program => self
                    .camera_active
                    .map(|id| format!("Монтаж: {}", self.camera_name(id)))
                    .unwrap_or_else(|| "Монтаж: без ключей".into()),
                CameraView::Edit => format!("Правка: {}", self.camera_name(self.camera_edit)),
                CameraView::Free => format!("Свободная → {}", self.camera_name(self.camera_edit)),
            },
        );
        if l.view.right - l.view.left > 320 {
            let tag = match self.dock.preview_aspect {
                PreviewAspect::Auto if self.camera_view == CameraView::Free => format!("{:.1} м/с · Экран ▾",self.camera_speed),
                PreviewAspect::Auto if self.project.native_scene.is_some()=>"Экран 4:3 ▾".into(),
                PreviewAspect::Auto=>"Экран 16:9 ▾".into(),
                mode=>format!("{} ▾",mode.label()),
            };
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
        if l.view.right - l.view.left > 670 {
            let at = self.project.environment;
            clipped(
                dc,
                self.small,
                SOFT,
                r(
                    l.view.left + 330,
                    l.view.top + 5,
                    (l.view.right - l.view.left - 494).max(0),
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
                    format!(
                        "Детали мира     {}{}",
                        g.detail_instances,
                        if g.detail_capped { " (лимит)" } else { "" }
                    ),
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
        camera_dialog::close(hwnd);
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
        if msg == camera_dialog::CAMERA_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut camera_dialog::CameraChange));
            }
            return 0;
        }
        if msg == cutscene_dialog::CUTSCENE_EXPORT {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut cutscene_dialog::ExportRequest));
            }
            return 0;
        }
        if msg == dialogue_dialog::DIALOGUE_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut dialogue_dialog::DialogueChange));
            }
            return 0;
        }
        if msg == curve_dialog::CURVE_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut curve_dialog::CurveChange));
            }
            return 0;
        }
        if msg == mixer_dialog::MIXER_CHANGED {
            if lp != 0 {
                drop(Box::from_raw(lp as *mut mixer_dialog::MixerChange));
            }
            return 0;
        }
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
        WM_CLOSE => {
            if a.confirm_project_change(hwnd, "Закрыть Vital Filmmaker?") {
                DestroyWindow(hwnd);
            }
            0
        }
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
        WM_MOVE | WM_DISPLAYCHANGE if a.dock.preview_aspect == PreviewAspect::Monitor => {
            a.viewport_dirty=true; a.sync_preview_viewport(); InvalidateRect(hwnd,null(),0); 0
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
        cutscene_dialog::CUTSCENE_EXPORT => {
            if lp != 0 {
                let r = *Box::from_raw(lp as *mut cutscene_dialog::ExportRequest);
                a.export_native_scene(hwnd, r);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        dialogue_dialog::DIALOGUE_CHANGED => {
            if lp != 0 {
                let c = *Box::from_raw(lp as *mut dialogue_dialog::DialogueChange);
                a.remember();
                a.project.subtitles = c.track;
                a.project.burn_subtitles = true;
                a.viewport_dirty = true;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        camera_dialog::CAMERA_CHANGED => {
            if lp != 0 {
                let c = *Box::from_raw(lp as *mut camera_dialog::CameraChange);
                a.apply_camera_settings(c);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        curve_dialog::CURVE_CHANGED => {
            if lp != 0 {
                let c = *Box::from_raw(lp as *mut curve_dialog::CurveChange);
                if let Some(i) = a.project.tracks.iter().position(|t| t.rig.uid == c.uid) {
                    a.remember();
                    let rig = &mut a.project.tracks[i].rig;
                    rig.clip_curve = c.clip_curve;
                    rig.crossfade = c.crossfade.clamp(0., 5.);
                    if let Some(b) = c.bone {
                        rig.set_curve(b.bone, &b.name, b.mode);
                    }
                    a.sync_timeline_track(i);
                    a.apply_time();
                    a.status = "Кривые и плавные переходы обновлены".into();
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        mixer_dialog::MIXER_CHANGED => {
            if lp != 0 {
                let change = *Box::from_raw(lp as *mut mixer_dialog::MixerChange);
                a.remember();
                a.project.mixer = change.mixer;
                if let Some(c) = change.clip {
                    if let Some(clip) = a
                        .project
                        .tracks
                        .iter_mut()
                        .find(|t| t.rig.uid == c.uid)
                        .and_then(|t| t.audio.as_mut())
                    {
                        clip.bus = c.bus;
                        clip.gain = c.gain;
                        clip.set_pan(c.pan);
                        if let Some(source) = c.spatial {
                            clip.set_spatial(
                                source.position,
                                source.reference_distance,
                                source.far_distance,
                            );
                        } else {
                            clip.clear_spatial();
                        }
                    }
                }
                a.audio.stop();
                a.seek_dirty = true;
                InvalidateRect(hwnd, null(), 0);
            }
            0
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
                    if wp as u32 == WM_LBUTTONDOWN && !alt && a.ik_pick.is_some() {
                        let (id, bone) = a.ik_pick.unwrap();
                        if let Some(point) = a
                            .renderer
                            .as_ref()
                            .and_then(|g| g.point_at(x as f32, y as f32))
                        {
                            a.ik_pick = None;
                            a.set_ik_target(id, bone, Some(point));
                        } else {
                            a.status = "Нет поверхности под курсором; выберите другую точку".into();
                        }
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    }
                    if wp as u32 == WM_LBUTTONDOWN && !alt {
                        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
                        if GetKeyState(0x11) < 0 && GetKeyState(0x10) < 0 {
                            if let Some(g) = a.renderer.as_ref() {
                                let cell = a
                                    .world_asset
                                    .as_ref()
                                    .map(|v| v.key.as_str())
                                    .unwrap_or("LV2");
                                let eye = g.camera.position();
                                a.status = if let Some(p) = g.point_at(x as f32, y as f32) {
                                    format!("Диагностика: {cell} | XYZ {:.3}, {:.3}, {:.3} | камера {:.2}, {:.2}, {:.2}", p[0], p[1], p[2], eye[0], eye[1], eye[2])
                                } else {
                                    format!("Диагностика: {cell} | нет поверхности | камера {:.2}, {:.2}, {:.2}", eye[0], eye[1], eye[2])
                                };
                                InvalidateRect(hwnd, null(), 0);
                            }
                            return 0;
                        }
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
                                        a.viewport_dirty = true;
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
                    a.free_camera();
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
                    } else {
                        a.free_camera();
                        let Some(g) = a.renderer.as_mut() else {
                            return 0;
                        };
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
                let dt = a.last.elapsed().as_secs_f32();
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
                let l = layout(a.width, a.height, a.timeline_large, a.dock);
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
            a.stream_tick();
            a.maybe_autosave();
            if a.inspector_dirty {
                a.inspector_dirty = false;
                let l = layout(a.width, a.height, a.timeline_large, a.dock);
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
            let x = lp as i16 as i32;
            if let Some(divider) =
                divider_at(&layout(a.width, a.height, a.timeline_large, a.dock), x, y)
            {
                a.dock.reset(divider);
                if divider == Divider::Bottom {
                    a.timeline_large = false;
                }
                a.finish_dock_layout(hwnd);
                return 0;
            }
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
            if let Some(divider) =
                divider_at(&layout(a.width, a.height, a.timeline_large, a.dock), x, y)
            {
                a.start_dock_drag(hwnd, divider, x, y);
                return 0;
            }
            let l = a.ui_layout();
            if l.view.right-l.view.left>320 && hit(r(l.view.right-151,l.view.top+5,141,25),x,y) {
                a.action(hwnd,Action::PreviewSettings);
                InvalidateRect(hwnd,null(),0);
                return 0;
            }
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
            if hit(
                layout(a.width, a.height, a.timeline_large, a.dock).timeline,
                x,
                y,
            ) {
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
            if a.dock_drag.is_some() {
                a.drag_dock(hwnd, x, y, false);
                return 0;
            }
            let base = layout(a.width, a.height, a.timeline_large, a.dock);
            let next = divider_at(&base, x, y);
            if next != a.dock_hover {
                if let Some(old) = a.dock_hover {
                    InvalidateRect(hwnd, &divider_rect(&base, old), 0);
                }
                if let Some(new) = next {
                    InvalidateRect(hwnd, &divider_rect(&base, new), 0);
                }
                a.dock_hover = next;
            }
            if let Some(divider) = next {
                a.hovered = None;
                SetCursor(LoadCursorW(
                    null_mut(),
                    if divider == Divider::Bottom {
                        IDC_SIZENS
                    } else {
                        IDC_SIZEWE
                    },
                ));
                return 0;
            }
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
                    &layout(a.width, a.height, a.timeline_large, a.dock).timeline,
                    0,
                );
            } else if a.cut_drag.is_some() {
                a.drag_cut(hwnd, x)
            } else if a.tl_drag.is_some() {
                a.drag_timeline(hwnd, x)
            } else if a.scrub {
                a.timeline_point(hwnd, x)
            } else if a.hit_cut(x, y).is_some() {
                SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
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
            if a.dock_drag.is_some() {
                let x = lp as i16 as i32;
                let y = (lp >> 16) as i16 as i32;
                a.drag_dock(hwnd, x, y, true);
                a.dock_drag = None;
                ReleaseCapture();
                a.finish_dock_layout(hwnd);
                return 0;
            }
            if a.timeline_pan.is_some() {
                a.timeline_pan = None;
                ReleaseCapture();
            }
            if a.cut_drag.is_some() {
                a.finish_cut(hwnd);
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
        WM_CAPTURECHANGED if a.dock_drag.is_some() => {
            a.dock_drag = None;
            a.finish_dock_layout(hwnd);
            0
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut p);
            let l = layout(a.width, a.height, a.timeline_large, a.dock);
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
                &layout(a.width, a.height, a.timeline_large, a.dock).timeline,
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
            if matches!(wp, 0x43 | 0x56 | 0x59)
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 =>
        {
            match wp {
                0x43 => a.copy_keys(),
                0x56 => a.paste_keys(),
                _ => a.redo_timeline(),
            };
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
                a.free_camera();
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
            w(concat!(
                "Vital Filmmaker ",
                env!("CARGO_PKG_VERSION"),
                " | Cinematic Workspace"
            ))
            .as_ptr(),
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

    #[test]
    fn compact_toolbar_gains_viewport_height_and_keeps_all_controls() {
        unsafe {
            let mut app = App::new(Err(std::io::Error::other("QA layout")));
            app.dock = DockPreferences::default();
            for (w, h) in [(1597, 830), (1010, 635)] {
                app.width = w;
                app.height = h;
                for workspace in 0..=6 {
                    app.workspace = workspace;
                    app.dock.classic_toolbar = false;
                    let compact = app.ui_layout();
                    app.dock.classic_toolbar = true;
                    let classic = app.ui_layout();
                    assert_eq!(size(compact.preview).1 - size(classic.preview).1, 64);
                    assert_eq!(compact.preview.bottom, classic.preview.bottom);
                    assert_eq!(compact.timeline.top, classic.timeline.top);
                    assert_eq!(size(compact.timeline), size(classic.timeline));
                    let rows = |l: &Layout| {
                        l.buttons
                            .iter()
                            .filter(|(b, _, _)| b.bottom <= l.view.top)
                            .map(|(b, _, label)| (*b, *label))
                            .collect::<Vec<_>>()
                    };
                    let c = rows(&compact);
                    let o = rows(&classic);
                    assert_eq!(
                        c.iter().map(|(_, label)| label).collect::<Vec<_>>(),
                        o.iter().map(|(_, label)| label).collect::<Vec<_>>()
                    );
                    for buttons in [&c, &o] {
                        for (i, (b, _)) in buttons.iter().enumerate() {
                            assert!(b.left >= 0 && b.right <= w && b.top >= 0);
                            assert!(size(*b).0 > 0 && size(*b).1 >= 28);
                            for (other, _) in buttons.iter().skip(i + 1) {
                                assert!(
                                    b.right <= other.left
                                        || other.right <= b.left
                                        || b.bottom <= other.top
                                        || other.bottom <= b.top
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn dock_dividers_are_in_gaps_and_keep_viewport_independent() {
        let w = 1597;
        let h = 830;
        let p = DockPreferences::default();
        let base = layout(w, h, false, p);
        for d in [Divider::Left, Divider::Right, Divider::Bottom] {
            let rc = divider_rect(&base, d);
            let x = (rc.left + rc.right) / 2;
            let y = (rc.top + rc.bottom) / 2;
            assert_eq!(divider_at(&base, x, y), Some(d));
            assert!(!hit(base.preview, x, y));
            assert!(!hit(base.timeline, x, y));
        }
        let q = p.with_drag(p.resolve(w, h, false), Divider::Bottom, 85, w, h);
        let b = layout(w, h, false, q);
        assert!(b.preview.bottom > base.preview.bottom + 80);
        assert_eq!(b.left.right, base.left.right);
        assert_eq!(b.right.left, base.right.left);
        let scene = preview_frame(b.preview, CameraView::Program, true);
        let old = preview_frame(base.preview, CameraView::Program, true);
        assert!(size(scene).0 > size(old).0);
        let e = q.with_drag(q.resolve(w, h, false), Divider::Left, -60, w, h);
        let c = layout(w, h, false, e);
        assert_eq!(c.left.right, b.left.right - 60);
        assert_eq!(c.right.left, b.right.left);
        assert_eq!(c.timeline.top, b.timeline.top);
    }
    #[test]
    fn native_child_viewport_moves_and_resizes_when_panels_dragged() {
        unsafe {
            let ins = GetModuleHandleW(null());
            let hwnd = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                w("Dock layout hidden test").as_ptr(),
                WS_POPUP,
                0,
                0,
                1597,
                830,
                null_mut(),
                null_mut(),
                ins,
                null(),
            );
            assert!(!hwnd.is_null());
            let child = CreateWindowExW(
                0,
                w("STATIC").as_ptr(),
                w("Viewport").as_ptr(),
                WS_CHILD,
                0,
                0,
                100,
                100,
                hwnd,
                null_mut(),
                ins,
                null(),
            );
            assert!(!child.is_null());
            // No installed game and no writes to the actual workspace preferences.
            let mut a = App::new(Err(std::io::Error::other("layout only")));
            a.dock = DockPreferences::default();
            a.width = 1597;
            a.height = 830;
            a.viewport = child;
            a.camera_view = CameraView::Free;
            a.sync_preview_viewport();
            let before = a.viewport_rect.unwrap();
            let l = layout(a.width, a.height, a.timeline_large, a.dock);
            let d = divider_rect(&l, Divider::Left);
            let x = (d.left + d.right) / 2;
            let y = (d.top + d.bottom) / 2;
            a.start_dock_drag(hwnd, Divider::Left, x, y);
            a.drag_dock(hwnd, x - 60, y, true);
            a.dock_drag = None;
            ReleaseCapture();
            let moved = a.viewport_rect.unwrap();
            assert_eq!(moved.left, before.left - 60);
            assert_eq!(moved.right, before.right);
            let l = layout(a.width, a.height, a.timeline_large, a.dock);
            let d = divider_rect(&l, Divider::Bottom);
            let x = (d.left + d.right) / 2;
            let y = (d.top + d.bottom) / 2;
            a.start_dock_drag(hwnd, Divider::Bottom, x, y);
            a.drag_dock(hwnd, x, y + 65, true);
            a.dock_drag = None;
            ReleaseCapture();
            let enlarged = a.viewport_rect.unwrap();
            assert_eq!(enlarged.bottom, moved.bottom + 65);
            let mut actual: RECT = zeroed();
            assert_ne!(GetClientRect(child, &mut actual), 0);
            assert_eq!(size(actual), size(enlarged));
            DestroyWindow(child);
            DestroyWindow(hwnd);
        }
    }
    #[test]
    fn selectable_preview_formats_fit_varied_monitors() {
        for b in [r(11,40,432,324),r(11,40,1020,325),r(2,2,900,810),r(0,0,1720,700)] {
            for mode in [PreviewAspect::FourThree,PreviewAspect::FiveFour,PreviewAspect::SixteenNine,PreviewAspect::SixteenTen,PreviewAspect::TwentyOneNine,PreviewAspect::ThirtyTwoNine,PreviewAspect::Monitor] {
                let ratio=mode.ratio(true,Some((1366,768))).unwrap();
                let f=fit_aspect(b,Some(ratio));let (w,h)=size(f);
                assert!(f.left>=b.left && f.right<=b.right && f.top>=b.top && f.bottom<=b.bottom);
                assert!(((w as f64/h as f64)-(ratio.0 as f64/ratio.1 as f64)).abs()<0.01);
            }
            assert!(same_frame(fit_aspect(b,PreviewAspect::Fill.ratio(true,None)),b));
        }
    }
    #[test]
    fn camera_preview_fits_native_and_widescreen_without_cropping() {
        let wide = r(112, 78, 1020, 325);
        let native = preview_frame(wide, CameraView::Program, true);
        assert!(same_frame(native, r(406, 78, 432, 324)));
        assert_eq!(size(native).0 * 3, size(native).1 * 4);
        let movie = preview_frame(wide, CameraView::Program, false);
        assert_eq!(size(movie), (576, 324));
        assert!(same_frame(
            preview_frame(wide, CameraView::Edit, true),
            native
        ));
        assert!(same_frame(
            preview_frame(wide, CameraView::Free, true),
            wide
        ));
        // Narrow panel produces top/bottom mattes, not a squeezed image.
        let tall = r(15, 22, 380, 880);
        let frame = preview_frame(tall, CameraView::Program, true);
        assert_eq!(size(frame), (380, 285));
        assert_eq!(frame.left, tall.left);
        assert!((frame.top - tall.top - (tall.bottom - frame.bottom)).abs() <= 1);
        for b in [wide, tall, r(3, 5, 640, 480), r(0, 0, 97, 39)] {
            for native in [true, false] {
                let frame = preview_frame(b, CameraView::Program, native);
                assert!(frame.left >= b.left && frame.top >= b.top);
                assert!(frame.right <= b.right && frame.bottom <= b.bottom);
                assert!((frame.left - b.left - (b.right - frame.right)).abs() <= 1);
                assert!((frame.top - b.top - (b.bottom - frame.bottom)).abs() <= 1);
                let (w, h) = size(frame);
                assert!(w > 0 && h > 0);
                assert_eq!(
                    w * if native { 3 } else { 9 },
                    h * if native { 4 } else { 16 }
                );
            }
        }
    }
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
    fn director_cut_lane_and_named_camera_edit_are_independent() {
        unsafe {
            let mut a = App::new(Err(std::io::Error::other("camera UI QA")));
            a.width = 1200;
            a.height = 800;
            let make = |t, x| CameraKey {
                t,
                position: [x, 0., 0.],
                forward: [0., 0., 1.],
                hfov_deg: 60.,
                ..Default::default()
            };
            a.project.key(make(1., 1.));
            let other = a
                .project
                .director
                .create("Second".into(), make(1., 9.))
                .unwrap();
            a.project.key_camera(other, make(2., 11.));
            a.project.director.set_cut(1., other);
            a.camera_edit = other;
            let (_, _, _, cam, _) = a.time_rect();
            let x = a.time_x(1.);
            assert_eq!(
                a.hit_timeline(x, cam + 10),
                Some((TLSelection::Camera(0), TLMode::Move))
            );
            assert_eq!(a.hit_cut(x, cam + 10), None);
            assert_eq!(a.hit_timeline(x, cam + 32), None);
            assert_eq!(a.hit_cut(x, cam + 32), Some(0));
            a.t = 1.;
            a.show_director(a.t);
            assert_eq!(a.camera_active, Some(other));
            a.camera_edit = 0;
            a.prepare_camera_edit();
            assert_eq!(a.camera_view, CameraView::Edit);
            assert_eq!(a.camera_active, Some(0));
            a.cut_sel = Some(0);
            a.delete_cut();
            assert!(a.project.director.cuts.is_empty());
            assert_eq!(a.project.camera.len(), 1);
            assert_eq!(a.project.camera_keys(other).unwrap().len(), 2);
            assert!(a.dirty_since_save);
            a.mark_saved();
            assert!(!a.has_unsaved_project());
            a.project.name = "Changed without history".into();
            assert!(a.has_unsaved_project());
            for f in [a.regular, a.small, a.bold, a.brand] {
                DeleteObject(f as HGDIOBJ);
            }
            DeleteObject(a.brush as HGDIOBJ);
        }
    }
    #[test]
    fn visible_hit_regions_match_clip_edges_and_keys() {
        unsafe {
            let mut a = App::new(Err(std::io::Error::other("QA")));
            a.dock = DockPreferences::default(); // isolate fixture from user panel sizes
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
                bus: Default::default(),
                pan: 0.,
                spatial: None,
                spatial_curve: Default::default(),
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
                detail_grids: vec![],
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
            a.status = concat!("Контрольный интерфейс • Native Rust / GPU • ", env!("CARGO_PKG_VERSION")).into();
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
            let l = layout(a.width, a.height, a.timeline_large, a.dock);
            let sample = std::fs::read("qa/rotation-060-moved.bmp")
                .unwrap_or_else(|_| std::fs::read("docs/qa-thompson-motion.bmp").unwrap());
            let source = (sample.as_ptr().add(14)) as *const BITMAPINFO;
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                l.preview.left,
                l.preview.top,
                l.preview.right - l.preview.left,
                l.preview.bottom - l.preview.top,
                0,
                0,
                960,
                540,
                sample.as_ptr().add(54).cast(),
                source,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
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
            let name = a
                .catalog
                .assets
                .iter()
                .find(|x| x.key == "sid:2019")
                .unwrap()
                .name
                .clone();
            SetWindowTextW(a.search, w(&name).as_ptr());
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
                .is_some_and(|i| a.catalog.assets[i].name.contains(&name)));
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
