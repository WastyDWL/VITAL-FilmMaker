//! Native WORLD.MAP streaming. CPU-only; the viewport owns all GPU objects.
//! Keep the selected cell as a fixed coordinate anchor, even when the camera
//! crosses many cell boundaries. At most one 3x3 region is built per worker.
use crate::{
    asset::{Cell, GameRoot},
    world::{self, MeshScene, TimeColor, Vertex},
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    sync::{Arc, Condvar, Mutex},
    thread,
};

pub const CELL_METRES: f32 = 200.;
pub const MAX_REGION_CELLS: usize = 9;
// Load the next cell window before its 100 m border, but retain it if the
// operator slows/stops near that border. A recede/turn needs ~55 m of movement.
const PREFETCH_LEAD_SECONDS: f32 = 1.0;
const PREFETCH_MAX_METRES: f32 = 40.;
const RECENTER_METRES: f32 = 155.;
const CACHE_ITEMS: usize = 12;
const CACHE_BYTES: usize = 96 * 1024 * 1024;
const REGION_BYTES: usize = 256 * 1024 * 1024;

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.into())
}

/// The 128x128 WORLD.MAP grid uses 200 m cells spanning -100..+100 m
/// in LV2 local X/Z. Coordinates are relative to the project anchor, not
/// the camera's current cell. Plans order cells by the original WORLD.MAP
/// iteration order, preserving deterministic material and lightmap offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionPlan {
    pub origin_smid: u16,
    pub focus_smid: u16,
    pub cells: Vec<u16>,
}

#[derive(Clone)]
pub struct WorldIndex {
    anchor: Cell,
    cells: Arc<Vec<Cell>>,
    by_id: Arc<BTreeMap<u16, usize>>,
}
impl WorldIndex {
    pub fn new(cells: &[Cell], origin_smid: u16) -> io::Result<Self> {
        let mut unique = BTreeMap::new();
        let mut values = Vec::new();
        for c in cells {
            if c.col >= 128 || c.row >= 128 || c.smid != c.row * 128 + c.col {
                continue;
            }
            // WORLD.MAP may contain empty records; ignore duplicate grid keys.
            if unique.contains_key(&c.smid) {
                continue;
            }
            unique.insert(c.smid, values.len());
            values.push(c.clone());
        }
        let anchor = unique
            .get(&origin_smid)
            .and_then(|i| values.get(*i))
            .ok_or_else(|| invalid("Unknown STREAM anchor SMID"))?
            .clone();
        Ok(Self {
            anchor,
            cells: Arc::new(values),
            by_id: Arc::new(unique),
        })
    }
    pub fn anchor(&self) -> &Cell {
        &self.anchor
    }
    pub fn eye_smid(&self, eye: [f32; 3]) -> io::Result<u16> {
        if !eye.iter().all(|v| v.is_finite()) {
            return Err(invalid("Nonfinite camera position"));
        }
        let col = self.anchor.col as f32 + ((eye[0] + CELL_METRES / 2.) / CELL_METRES).floor();
        let row = self.anchor.row as f32 + ((eye[2] + CELL_METRES / 2.) / CELL_METRES).floor();
        if !(0. ..=127.).contains(&col) || !(0. ..=127.).contains(&row) {
            return Err(invalid("Camera outside WORLD.MAP bounds"));
        }
        Ok(row as u16 * 128 + col as u16)
    }
    pub fn plan(&self, eye: [f32; 3]) -> io::Result<RegionPlan> {
        self.plan_focus(self.eye_smid(eye)?)
    }
    /// Whether a staged window actually has the native cell occupied by the
    /// camera. Use this before displaying a ready region or applying a cut.
    pub fn covers_eye(&self, plan: &RegionPlan, eye: [f32; 3]) -> bool {
        plan.origin_smid == self.anchor.smid
            && self.eye_smid(eye).is_ok_and(|id| plan.cells.contains(&id))
    }
    /// Interactive-only plan with a bounded 40 m lead and a 155 m release
    /// band relative to the most recently requested/visible focus. Prevents
    /// a prefetch from immediately reversing when movement pauses. MP4 must
    /// use plan(eye) instead (timeline deterministic, no camera velocity).
    pub fn prefetch_plan(
        &self,
        eye: [f32; 3],
        velocity: [f32; 3],
        reference: Option<&RegionPlan>,
    ) -> io::Result<RegionPlan> {
        let actual = self.plan(eye)?;
        let Some(reference) = reference.filter(|p| self.validate(p).is_ok()) else {
            return Ok(actual);
        };
        let anchor = [self.anchor.col, self.anchor.row];
        let target = [actual.focus_smid % 128, actual.focus_smid / 128];
        let focus = [reference.focus_smid % 128, reference.focus_smid / 128];
        let mut next = focus;
        for (i, axis) in [0usize, 2].into_iter().enumerate() {
            let offset = eye[axis] - (focus[i] as i32 - anchor[i] as i32) as f32 * CELL_METRES;
            let v = if velocity[axis].is_finite() {
                velocity[axis]
            } else {
                0.
            };
            // Teleports and very fast moves always recenter on the actual cell,
            // not a guessed cell beyond camera coverage.
            if offset.abs() > RECENTER_METRES || focus[i].abs_diff(target[i]) > 1 {
                next[i] = target[i];
                continue;
            }
            // Already ahead/behind actual cell: stay there until sustained
            // movement away from this focus needs a recenter. A stopped camera
            // at x=60..100 won't cancel the completed east-prefetch.
            if target[i] != focus[i] {
                continue;
            }
            let predicted = offset
                + (v * PREFETCH_LEAD_SECONDS).clamp(-PREFETCH_MAX_METRES, PREFETCH_MAX_METRES);
            if predicted >= CELL_METRES / 2.
                && offset >= CELL_METRES / 2. - PREFETCH_MAX_METRES
                && v > 0.
            {
                next[i] = (focus[i] + 1).min(127);
            } else if predicted < -CELL_METRES / 2.
                && offset <= -CELL_METRES / 2. + PREFETCH_MAX_METRES
                && v < 0.
            {
                next[i] = focus[i].saturating_sub(1);
            }
        }
        let candidate = self.plan_focus(next[1] * 128 + next[0]);
        // Never prefetch an unavailable destination; preserve actual native coverage.
        Ok(candidate
            .ok()
            .filter(|p| self.covers_eye(p, eye) || !self.by_id.contains_key(&actual.focus_smid))
            .unwrap_or(actual))
    }
    pub fn plan_focus(&self, focus_smid: u16) -> io::Result<RegionPlan> {
        if focus_smid >= 16384 {
            return Err(invalid("Focus outside WORLD.MAP bounds"));
        }
        let col = focus_smid % 128;
        let row = focus_smid / 128;
        let cells = self
            .cells
            .iter()
            .filter(|c| c.col.abs_diff(col) <= 1 && c.row.abs_diff(row) <= 1 && !c.level.is_empty())
            .map(|c| c.smid)
            .collect::<Vec<_>>();
        if cells.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "No native LV2 cells around camera",
            ));
        }
        Ok(RegionPlan {
            origin_smid: self.anchor.smid,
            focus_smid,
            cells,
        })
    }
    fn validate(&self, plan: &RegionPlan) -> io::Result<()> {
        if plan.origin_smid != self.anchor.smid || *plan != self.plan_focus(plan.focus_smid)? {
            return Err(invalid("Region plan does not match WORLD.MAP"));
        }
        Ok(())
    }
    /// Synchronous, deterministic, strict coverage (appropriate for MP4). If
    /// any authored neighbour is unreadable, abort rather than export holes.
    pub fn load(&self, game: &GameRoot, plan: &RegionPlan) -> io::Result<MeshScene> {
        Ok(self.load_detailed(game, plan)?.scene)
    }
    pub fn load_detailed(&self, game: &GameRoot, plan: &RegionPlan) -> io::Result<LoadedRegion> {
        load_region(
            self,
            game,
            plan,
            &mut RegionCache::default(),
            || false,
            true,
        )
    }
}

#[derive(Debug)]
pub struct CellIssue {
    pub smid: u16,
    pub level: String,
    pub message: String,
}
#[derive(Debug)]
pub struct LoadedRegion {
    pub scene: MeshScene,
    pub layout: world::RegionLayout,
    pub skipped: Vec<CellIssue>,
    pub loaded_cells: Vec<u16>,
}
impl LoadedRegion {
    pub fn complete(&self) -> bool {
        self.skipped.is_empty() && self.layout.complete() && self.layout.valid_for(&self.scene)
    }
}
#[derive(Debug)]
pub struct StreamResult {
    pub generation: u64,
    pub plan: RegionPlan,
    pub result: io::Result<LoadedRegion>,
}

/// Account for major allocated CPU arrays; the item cap is an additional
/// hard bound. Grid arrays are private; reserve a conservative allowance.
fn mesh_bytes(m: &MeshScene) -> usize {
    let mut bytes = m
        .entities
        .capacity()
        .saturating_mul(std::mem::size_of::<world::PlacedEntity>());
    for e in &m.entities {
        bytes = bytes
            .saturating_add(e.class.capacity())
            .saturating_add(e.model.capacity())
            .saturating_add(e.condition.capacity());
    }
    for b in &m.batches {
        bytes = bytes
            .saturating_add(std::mem::size_of::<world::Batch>())
            .saturating_add(
                b.vertices
                    .capacity()
                    .saturating_mul(std::mem::size_of::<Vertex>()),
            )
            .saturating_add(b.indices.capacity().saturating_mul(4))
            .saturating_add(
                b.time_colors
                    .capacity()
                    .saturating_mul(std::mem::size_of::<TimeColor>()),
            );
    }
    for tex in m.lightmaps.iter().chain(&m.masks) {
        bytes = bytes.saturating_add(tex.capacity());
    }
    bytes.saturating_add((m.grids.len() + m.detail_grids.len()).saturating_mul(2 * 1024 * 1024))
}

#[derive(Default)]
struct RegionCache {
    entries: VecDeque<(String, MeshScene, usize)>,
    bytes: usize,
}
impl RegionCache {
    fn get(&mut self, game: &GameRoot, rel: &str) -> io::Result<MeshScene> {
        if let Some(i) = self.entries.iter().position(|(key, _, _)| key == rel) {
            let item = self.entries.remove(i).expect("cache index");
            let mesh = item.1.clone();
            self.entries.push_back(item);
            return Ok(mesh);
        }
        let mesh = world::load_level(game, rel)?;
        let size = mesh_bytes(&mesh);
        if size <= CACHE_BYTES {
            while self.entries.len() >= CACHE_ITEMS || self.bytes.saturating_add(size) > CACHE_BYTES
            {
                let Some((_, _, n)) = self.entries.pop_front() else {
                    break;
                };
                self.bytes -= n;
            }
            self.entries.push_back((rel.to_owned(), mesh.clone(), size));
            self.bytes += size;
        }
        Ok(mesh)
    }
}

fn load_region(
    index: &WorldIndex,
    game: &GameRoot,
    plan: &RegionPlan,
    cache: &mut RegionCache,
    cancelled: impl Fn() -> bool,
    strict: bool,
) -> io::Result<LoadedRegion> {
    index.validate(plan)?;
    let interrupted = || io::Error::new(io::ErrorKind::Interrupted, "Region request superseded");
    let mut scene = world::empty_region(&index.anchor, plan.focus_smid);
    let mut layout = world::RegionLayout::new(&index.anchor, plan.focus_smid, plan.cells.clone());
    let mut skipped = Vec::new();
    let mut loaded_cells = Vec::new();
    let mut loaded_bytes = 0usize;
    for smid in &plan.cells {
        if cancelled() {
            return Err(interrupted());
        }
        let cell = &index.cells[index.by_id[smid]];
        let rel = format!("lev/{}", cell.level.replace('\\', "/"));
        let mesh = match cache.get(game, &rel) {
            Ok(m) => m,
            Err(e) if strict || *smid == plan.focus_smid => {
                return Err(io::Error::new(e.kind(), format!("SMID {smid} {rel}: {e}")))
            }
            Err(e) => {
                skipped.push(CellIssue {
                    smid: *smid,
                    level: rel,
                    message: e.to_string(),
                });
                continue;
            }
        };
        if cancelled() {
            return Err(interrupted());
        }
        loaded_bytes = loaded_bytes.saturating_add(mesh_bytes(&mesh));
        if loaded_bytes > REGION_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "Region exceeds CPU streaming budget",
            ));
        }
        layout.spans.push(world::append_region_cell(
            &mut scene,
            mesh,
            cell,
            &index.anchor,
        ));
        loaded_cells.push(*smid);
    }
    if scene.cells == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No loadable native region",
        ));
    }
    if cancelled() {
        return Err(interrupted());
    }
    if !layout.valid_for(&scene) || (strict && !layout.complete()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid native cell provenance",
        ));
    }
    Ok(LoadedRegion {
        scene,
        layout,
        skipped,
        loaded_cells,
    })
}

#[derive(Default)]
struct State {
    stopped: bool,
    generation: u64,
    pending: Option<(u64, RegionPlan)>,
    ready: Option<StreamResult>,
    busy: bool,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// One latest-wins CPU worker. It never touches D3D9. Requests overwrite the
/// pending slot; only the newest complete result is published. Cancellation
/// takes effect between native cell loads, not during an individual LV2 parse.
pub struct WorldStream {
    index: WorldIndex,
    shared: Arc<Shared>,
    last_plan: Option<RegionPlan>,
}
impl WorldStream {
    pub fn new(game: GameRoot, index: WorldIndex) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let state = Arc::clone(&shared);
        let worker_index = index.clone();
        thread::Builder::new()
            .name("vital-world-io".into())
            .spawn(move || {
                let mut cache = RegionCache::default();
                loop {
                    let (generation, plan) = {
                        let mut s = state.state.lock().expect("stream state");
                        while !s.stopped && s.pending.is_none() {
                            s = state.wake.wait(s).expect("stream wait");
                        }
                        if s.stopped {
                            return;
                        }
                        s.pending.take().expect("pending plan")
                    };
                    let cancelled = || {
                        let s = state.state.lock().expect("stream state");
                        s.stopped || s.generation != generation
                    };
                    let result =
                        load_region(&worker_index, &game, &plan, &mut cache, cancelled, false);
                    let mut s = state.state.lock().expect("stream state");
                    if s.stopped {
                        return;
                    }
                    if s.generation == generation {
                        s.ready = Some(StreamResult {
                            generation,
                            plan,
                            result,
                        });
                        s.busy = false;
                    }
                }
            })?;
        Ok(Self {
            index,
            shared,
            last_plan: None,
        })
    }
    pub fn index(&self) -> &WorldIndex {
        &self.index
    }
    /// Seed the plan already loaded by the viewport, preventing a redundant
    /// reload on the first timer tick. Also invalidates obsolete jobs.
    pub fn mark_loaded(&mut self, plan: RegionPlan) -> io::Result<()> {
        self.index.validate(&plan)?;
        self.cancel();
        self.last_plan = Some(plan);
        Ok(())
    }
    pub fn request(&mut self, eye: [f32; 3]) -> io::Result<Option<u64>> {
        let plan = self.index.plan(eye)?;
        self.request_plan(plan)
    }
    pub fn requested_plan(&self) -> Option<&RegionPlan> {
        self.last_plan.as_ref()
    }
    pub fn request_prefetch(
        &mut self,
        eye: [f32; 3],
        velocity: [f32; 3],
        visible: Option<&RegionPlan>,
    ) -> io::Result<Option<u64>> {
        let plan = self
            .index
            .prefetch_plan(eye, velocity, self.last_plan.as_ref().or(visible))?;
        self.request_plan(plan)
    }
    pub fn request_plan(&mut self, plan: RegionPlan) -> io::Result<Option<u64>> {
        self.index.validate(&plan)?;
        if self.last_plan.as_ref() == Some(&plan) {
            return Ok(None);
        }
        let mut s = self.shared.state.lock().expect("stream state");
        s.generation = s.generation.wrapping_add(1);
        let generation = s.generation;
        s.ready = None;
        s.pending = Some((generation, plan.clone()));
        s.busy = true;
        self.last_plan = Some(plan);
        self.shared.wake.notify_one();
        Ok(Some(generation))
    }
    pub fn poll(&mut self) -> Option<StreamResult> {
        self.shared.state.lock().expect("stream state").ready.take()
    }
    pub fn is_pending(&self) -> bool {
        self.shared.state.lock().expect("stream state").busy
    }
    /// Explicit retry is safe after a failed result; the request loop otherwise
    /// does not retry the same broken cell every frame.
    pub fn retry(&mut self) {
        self.last_plan = None;
    }
    pub fn cancel(&mut self) {
        let mut s = self.shared.state.lock().expect("stream state");
        s.generation = s.generation.wrapping_add(1);
        s.pending = None;
        s.ready = None;
        s.busy = false;
        self.last_plan = None;
    }
}
impl Drop for WorldStream {
    fn drop(&mut self) {
        let mut s = self.shared.state.lock().expect("stream state");
        s.stopped = true;
        s.pending = None;
        s.ready = None;
        self.shared.wake.notify_one();
        // No join on UI thread: a running cell read will exit at its next
        // cancellation checkpoint. No worker survives a dropped viewport.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(col: u16, row: u16, rotation: u8, height: u8) -> Cell {
        Cell {
            smid: row * 128 + col,
            col,
            row,
            tile: 0,
            rotation,
            flags: 0,
            name: format!("{col}:{row}"),
            level: "missing_for_stream_test.lv2".into(),
            height: Some(height),
        }
    }
    fn grid() -> Vec<Cell> {
        (9..=11)
            .flat_map(|row| (9..=13).map(move |col| c(col, row, 0, 0)))
            .collect()
    }
    #[test]
    fn selects_adjacent_cells_with_fixed_origin_and_boundary() {
        let anchor = 10 * 128 + 10;
        let index = WorldIndex::new(&grid(), anchor).unwrap();
        let a = index.plan([99.9, 1., -100.]).unwrap();
        assert_eq!(a.focus_smid, anchor);
        assert_eq!(a.cells.len(), MAX_REGION_CELLS);
        let b = index.plan([100., 1., 0.]).unwrap();
        assert_eq!(b.focus_smid, anchor + 1);
        assert_eq!(b.origin_smid, a.origin_smid);
        assert_eq!(b.cells.iter().filter(|id| a.cells.contains(id)).count(), 6);
        assert_eq!(index.plan([-100.1, 0., 0.]).unwrap().focus_smid, anchor - 1);
        assert!(index.plan([f32::NAN, 0., 0.]).is_err());
        assert!(index.plan([-99999., 0., 0.]).is_err());
        assert!(index.plan_focus(16384).is_err());
        let corner = c(0, 0, 0, 0);
        let i = WorldIndex::new(
            &[corner.clone(), c(127, 0, 0, 0), c(1, 0, 0, 0)],
            corner.smid,
        )
        .unwrap();
        assert_eq!(i.plan([0.; 3]).unwrap().cells, vec![0, 1]);
    }
    #[test]
    fn prefetch_leads_camera_and_does_not_thrash_when_it_stops() {
        let anchor = 10 * 128 + 10;
        let index = WorldIndex::new(&grid(), anchor).unwrap();
        let current = index.plan([0.; 3]).unwrap();
        // 65m from cell centre, travelling east at 40 m/s => load next window
        // 35m before native boundary. It retains current camera cell.
        let east = index
            .prefetch_plan([65., 0., 0.], [40., 0., 0.], Some(&current))
            .unwrap();
        assert_eq!(east.focus_smid, anchor + 1);
        assert!(index.covers_eye(&east, [65., 0., 0.]));
        for x in [65., 99.9, 100.1, 98., 67.] {
            assert_eq!(
                index
                    .prefetch_plan([x, 0., 0.], [0.; 3], Some(&east))
                    .unwrap(),
                east
            );
        }
        // Reversing past the release band returns to old focus.
        assert_eq!(
            index
                .prefetch_plan([40., 0., 0.], [-50., 0., 0.], Some(&east))
                .unwrap(),
            current
        );
        // A teleport re-centres directly on the actual destination.
        assert_eq!(
            index
                .prefetch_plan([601., 0., 0.], [5000., 0., 0.], Some(&current))
                .unwrap()
                .focus_smid,
            anchor + 3
        );
        // Exact export planning ignores prefetch and hysteresis.
        assert_eq!(index.plan([65., 0., 0.]).unwrap(), current);
    }
    #[test]
    fn per_cell_provenance_maps_common_batches_and_rejects_other_anchor() {
        let anchor = c(10, 10, 0, 0);
        let other = c(11, 10, 0, 0);
        let third = c(12, 10, 0, 0);
        use crate::world::{CellIdentity, CellSpan, RegionLayout};
        let span = |cell: &Cell, start: usize| CellSpan {
            identity: CellIdentity::from_cell(cell),
            content_key: 42,
            batches: start..start + 3,
            lightmaps: start..start + 1,
            masks: start..start + 1,
            entities: 0..0,
            grids: 0..0,
            detail_grids: 0..0,
            vertices: 10,
            triangles: 4,
            missing_mat: 0,
        };
        let mut a = RegionLayout::new(&anchor, anchor.smid, vec![anchor.smid, other.smid]);
        a.spans = vec![span(&anchor, 0), span(&other, 3)];
        let mut b = RegionLayout::new(&anchor, other.smid, vec![other.smid, third.smid]);
        b.spans = vec![span(&other, 0), span(&third, 3)];
        assert!(a.complete() && b.complete());
        assert_eq!(
            b.reusable_batches(&a),
            vec![Some(3), Some(4), Some(5), None, None, None]
        );
        b.anchor = CellIdentity::from_cell(&other);
        assert_eq!(b.reusable_batches(&a), vec![None; 6]);
        b.spans.pop();
        assert!(!b.complete());
    }
    #[test]
    fn repeated_plan_and_cancel_latest_result_only() {
        let anchor = 10 * 128 + 10;
        let index = WorldIndex::new(&grid(), anchor).unwrap();
        let origin = index.plan([0.; 3]).unwrap();
        let mut stream = WorldStream::new(
            GameRoot(std::path::PathBuf::from("nonexistent-vital-stream-root")),
            index,
        )
        .unwrap();
        stream.mark_loaded(origin).unwrap();
        assert_eq!(stream.request([99., 0., 1.]).unwrap(), None);
        let first = stream.request([101., 0., 1.]).unwrap().unwrap();
        let last = stream.request([301., 0., 1.]).unwrap().unwrap();
        assert_ne!(first, last);
        let start = std::time::Instant::now();
        loop {
            if let Some(r) = stream.poll() {
                assert_eq!(r.generation, last);
                assert!(r.result.is_err());
                break;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!stream.is_pending());
        assert_eq!(stream.request([301., 0., 1.]).unwrap(), None);
        stream.cancel();
        assert!(stream.poll().is_none());
        assert!(stream.request([301., 0., 1.]).unwrap().is_some());
    }
    #[test]
    fn anchor_keeps_rotation_height_and_offsets_for_crossing() {
        let anchor = c(10, 10, 0, 1);
        let neighbour = c(11, 10, 1, 2);
        let p = world::place_cell([10., 4., 20.], &neighbour, &anchor);
        assert!(
            (p[0] - 220.).abs() < 0.001 && (p[1] - 77.).abs() < 0.001 && (p[2] + 10.).abs() < 0.001
        );
    }
    #[test]
    #[ignore = "requires original LV2 data; run explicitly with SDK game root"]
    fn sdk_stream_matches_legacy_and_fixed_anchor() {
        let game = crate::asset::GameRoot::detect().unwrap();
        let catalog = crate::asset::Catalog::load(&game).unwrap();
        let index = WorldIndex::new(&catalog.cells, 3594).unwrap();
        let a = index.plan([0.; 3]).unwrap();
        let b = index.plan([100.1, 0., 0.]).unwrap();
        assert_eq!(a.cells.len(), 9);
        assert_eq!(b.cells.len(), 9);
        assert_eq!(b.cells.iter().filter(|id| a.cells.contains(id)).count(), 6);
        let first = index.load_detailed(&game, &a).unwrap();
        assert!(first.complete());
        let (original, initial_layout) =
            world::load_region_with_layout(&game, &catalog.cells, 3594, 1).unwrap();
        assert!(initial_layout.valid_for(&original) && initial_layout.complete());
        assert_eq!(first.layout, initial_layout);
        let streamed = first.scene;
        assert_eq!(
            (
                streamed.vertices,
                streamed.triangles,
                streamed.entities.len()
            ),
            (
                original.vertices,
                original.triangles,
                original.entities.len()
            )
        );
        assert_eq!(streamed.min, original.min);
        assert_eq!(streamed.max, original.max);
        let second = index.load_detailed(&game, &b).unwrap();
        assert!(second.complete());
        let mapping = second.layout.reusable_batches(&first.layout);
        let reused = mapping.iter().filter(|v| v.is_some()).count();
        assert!(reused > 0 && reused < mapping.len());
        for (new, old) in mapping
            .iter()
            .enumerate()
            .filter_map(|(n, o)| Some((n, (*o)?)))
        {
            let x = &second.scene.batches[new];
            let y = &streamed.batches[old];
            assert_eq!(x.vertices.len(), y.vertices.len());
            assert_eq!(x.indices, y.indices);
            for (p, q) in x.vertices.iter().zip(&y.vertices) {
                assert_eq!(p.position, q.position);
                assert_eq!(p.normal, q.normal);
            }
        }
        println!(
            "Stable shared batch ranges: {} of {}",
            reused,
            mapping.len()
        );
        let after = second.scene;
        let old_entities: std::collections::BTreeMap<_, _> = streamed
            .entities
            .iter()
            .map(|e| ((e.smid, e.pid), e.origin))
            .collect();
        let mut unchanged = 0;
        for e in &after.entities {
            if let Some(p) = old_entities.get(&(e.smid, e.pid)) {
                assert_eq!(*p, e.origin);
                unchanged += 1;
            }
        }
        assert!(
            unchanged > 100,
            "shared cells must stay in the same scene coordinates"
        );
    }
}
