use crate::{scan::*, search::Search, ui::*};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub fn path_of(t: &Tree, base: &Path, mut d: usize) -> PathBuf {
    let mut parts = Vec::new();
    while let Some((parent, slot)) = t.branches.get(d).and_then(|x| x.parent) {
        parts.push(&*t.branches[parent].nodes[slot].name);
        d = parent;
    }
    let mut out = base.to_owned();
    out.extend(parts.into_iter().rev());
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    #[default]
    Density,
    FileType,
    Age,
}

const TINT_RANK: [u64; 6] = [1, 3, 12, 120, 1200, 12000];

impl Layer {
    pub const ALL: [Self; 3] = [Self::Density, Self::FileType, Self::Age];
    pub fn label(self) -> &'static str {
        match self {
            Self::Density => tr("Density", "Densidade"),
            Self::FileType => tr("Type", "Tipo"),
            Self::Age => tr("Age", "Idade"),
        }
    }

    fn category(self, n: &Node, reference: i64) -> usize {
        match self {
            Self::Density => match n.files {
                0..=1 => 0,
                2..=9 => 1,
                10..=99 => 2,
                100..=999 => 3,
                1000..=9999 => 4,
                _ => 5,
            },
            Self::FileType if n.dir > 0 => 0,
            Self::FileType => {
                let extension = n
                    .name
                    .rsplit_once('.')
                    .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase());
                match extension.as_str() {
                    "mp4" | "mkv" | "mp3" | "png" | "jpeg" | "jpg" | "webp" | "wav" | "mov" => 1,
                    "txt" | "md" | "pdf" | "docx" | "csv" | "xlsx" | "pptx" => 2,
                    "zip" | "7z" | "rar" | "gz" | "tar" | "iso" => 3,
                    "exe" | "dll" | "sys" | "msi" | "rs" | "json" | "js" | "ts" | "ps1" | "py" => 4,
                    _ => 5,
                }
            }
            Self::Age if n.modified <= 0 || reference <= 0 => 0,
            Self::Age => match reference.saturating_sub(n.modified).max(0) / 864_000_000_000 {
                0..=6 => 1,
                7..=29 => 2,
                30..=179 => 3,
                180..=364 => 4,
                _ => 5,
            },
        }
    }

    fn description(self, n: usize) -> &'static str {
        (match self {
            Self::Density => [
                tr("0 or 1 file", "0 ou 1 arquivo"),
                tr("2–9 files", "2–9 arquivos"),
                tr("10–99 files", "10–99 arquivos"),
                tr("100–999 files", "100–999 arquivos"),
                tr("1,000–9,999 files", "1.000–9.999 arquivos"),
                tr("10,000+ files", "10.000+ arquivos"),
            ],
            Self::FileType => [
                tr("Folder", "Pasta"),
                tr("Media", "Mídia"),
                tr("Documents", "Documentos"),
                tr("Archives", "Compactados"),
                tr("Software and code", "Software e código"),
                tr("Other type", "Outro tipo"),
            ],
            Self::Age => [
                tr("Date unknown", "Data desconhecida"),
                tr("Less than 7 days", "Menos de 7 dias"),
                tr("7–29 days", "7–29 dias"),
                tr("30–179 days", "30–179 dias"),
                tr("180–364 days", "180–364 dias"),
                tr("365 days or older", "Pelo menos 365 dias"),
            ],
        })[n]
    }

    pub fn legend(self, ui: &mut Ui) {
        ui.label(tr(
            "Area: allocated bytes. Color: the layer below.",
            "Área: bytes alocados. Cor: a camada abaixo.",
        ));
        let dark = ui.visuals().dark_mode;
        for (index, rank) in TINT_RANK.iter().copied().enumerate() {
            ui.horizontal(|ui| {
                let (sample, _) = ui.allocate_exact_size(vec2(15., 15.), Sense::hover());
                ui.painter().rect_filled(sample, 2., tint(rank, dark).0);
                ui.label(self.description(index));
            });
        }
    }
}

pub enum Action {
    Menu(usize, usize),
    List(usize),
    File(usize, usize),
    Toggle(usize, bool),
    Pick(usize, usize, Modifiers),
}
struct Tile {
    slot: usize,
    n: Node,
    weight: f64,
    captions: std::cell::OnceCell<Captions>,
    split: std::cell::Cell<Option<usize>>,
}
struct Captions {
    amount: String,
    compact: String,
    tiny: String,
    count: String,
}
impl Captions {
    fn new(n: &Node) -> Self {
        let amount = size(n.size);
        let compact = amount.replace(' ', "");
        let tiny = if compact.len() > 5 {
            let (f, u) = amount.split_once(' ').unwrap_or(("0", "B"));
            format!("{:.0}{u}", f.replace(',', ".").parse::<f64>().unwrap_or(0.))
        } else {
            compact.clone()
        };
        let count = if n.dir != 0 {
            files(n.files)
        } else {
            String::new()
        };
        Self {
            amount,
            compact,
            tiny,
            count,
        }
    }
}

struct Fold {
    phase: f32,
    origin: Vec2,
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    // Crisp exponential-feeling cubic ease-out for folder reveals.
    1. - (1. - t).powi(3)
}
#[derive(Default)]
pub struct Map {
    layers: HashMap<usize, Vec<Tile>>,
    folds: HashMap<usize, Fold>,
    origin: Vec2,
    velocity: Vec2,
    dragging: bool,
    parallax: Vec2,
    hover_rect: Option<Rect>,
    hover_alpha: f32,

    pub open: HashMap<usize, bool>,
    pub layer: Layer,
    pub reference: i64,
    remembered_weights: HashMap<(u64, u64, Box<str>), f64>,
    remembered: HashMap<u64, bool>,
    pub zoom: f32,
    offset: Vec2,
    focus: Option<(f32, Vec2)>,

    pub motion: bool,
    pub hover: Option<(usize, usize)>,
    pub hit: Option<Action>,
}
fn expanded(n: &Node, depth: usize, sum: u64, open: &HashMap<usize, bool>, visible: bool) -> bool {
    n.dir != 0
        && open.get(&n.dir).copied().unwrap_or(
            depth == 0 && n.size as f64 > sum as f64 * if visible { 0.047 } else { 0.065 },
        )
}
impl Map {
    pub fn reset_view(&mut self) {
        self.focus = Some((1., Vec2::ZERO));
        self.velocity = Vec2::ZERO;
    }

    pub fn after_removal(&mut self, t: &Tree) {
        let alive =
            |d: &usize| *d == ROOT || t.branches.get(*d).is_some_and(|b| b.parent.is_some());
        self.folds.retain(|d, _| alive(d));
        self.open.retain(|d, _| alive(d));
        self.hit = None;
        self.hover = None;
    }

    pub fn relabel(&mut self) {
        for tiles in self.layers.values_mut() {
            for t in tiles {
                t.captions.take();
                if t.slot == usize::MAX {
                    t.n.name = tr("Other items", "Outros itens").into();
                }
            }
        }
    }

    pub fn toggle(&mut self, d: usize, on: bool, animate: bool) {
        self.motion = animate;
        self.open.insert(d, on);
        if animate {
            self.folds.entry(d).or_insert(Fold {
                phase: if on { 0. } else { 1. },
                origin: self.origin,
            });
        }
    }
    fn tick(&mut self, dt: f32) {
        let mut closed = false;
        self.folds.retain(|d, f| {
            let on = self.open[d];
            // Exit faster than enter for crisp spatial continuity.
            f.phase = (f.phase + if on { dt / 0.22 } else { -dt / 0.145 }).clamp(0., 1.);
            if !on && f.phase == 0. {
                closed = true;
            }
            if on {
                f.phase < 1.
            } else {
                f.phase > 0.
            }
        });
        if closed {
            self.layers
                .retain(|d, _| self.open.get(d) != Some(&false) || self.folds.contains_key(d));
        }
    }
    // Folder indices are local to a scan. Keep only filesystem IDs when
    // refreshing the same root so a deleted name cannot select a new folder.
    pub fn remember(&mut self, old: &Map, t: &Tree) {
        self.remembered.clone_from(&old.remembered);
        for (&folder, &open) in &old.open {
            if let Some((up, idx)) = t.branches.get(folder).and_then(|b| b.parent) {
                let id = t.branches[up].nodes[idx].identity;
                if id != 0 {
                    self.remembered.insert(id, open);
                }
            }
        }
    }
    pub fn reconnect_view(&mut self, old: &Map, tree: &Tree, animate: bool) {
        self.remember(old, tree);
        self.zoom = old.zoom;
        self.offset = old.offset;
        self.origin = old.origin;
        self.layer = old.layer;
        if animate {
            fn branch_id(tree: &Tree, dir: usize) -> u64 {
                tree.branches
                    .get(dir)
                    .and_then(|x| x.parent)
                    .map_or(0, |(p, slot)| tree.branches[p].nodes[slot].identity)
            }
            for (&dir, tiles) in &old.layers {
                let parent_id = branch_id(tree, dir);
                for tile in tiles.iter().filter(|tile| tile.slot != usize::MAX) {
                    self.remembered_weights.insert(
                        (parent_id, tile.n.identity, tile.n.name.clone()),
                        tile.weight,
                    );
                }
            }
        }
    }
    pub fn snapshot(&mut self, t: &Tree) {
        let mut keep = HashSet::new();
        self.collect(t, ROOT, 0, t.size, &mut keep);
        self.layers.retain(|id, _| keep.contains(id));
        self.remembered_weights.clear();
    }
    fn collect(&mut self, t: &Tree, d: usize, depth: usize, sum: u64, keep: &mut HashSet<usize>) {
        let Some(branch) = t.branches.get(d) else {
            return;
        };
        if depth >= 128 {
            return;
        }
        keep.insert(d);
        let mut order: Vec<_> = branch
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.size > 0)
            .collect();
        let cmp =
            |a: &(usize, &Node), b: &(usize, &Node)| b.1.size.cmp(&a.1.size).then(a.0.cmp(&b.0));
        const MAX: usize = 700;
        if order.len() > MAX {
            order.select_nth_unstable_by(MAX, cmp);
            order.truncate(MAX);
        }
        order.sort_unstable_by(cmp);
        let mut prev: HashMap<_, _> = self
            .layers
            .remove(&d)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, x)| (x.slot, (i, x)))
            .collect();
        // Limit movement of close neighbors during a scan. Retain their old
        // order inside bands within 18% of the largest item in each band.
        let first = prev.is_empty();
        if !first {
            let mut from = 0;
            while from < order.len() {
                let floor = order[from].1.size as f64 * 0.82;
                let mut to = from + 1;
                while to < order.len() && order[to].1.size as f64 >= floor {
                    to += 1;
                }
                if to > from + 1 {
                    order[from..to]
                        .sort_by_cached_key(|(i, _)| prev.get(i).map_or(usize::MAX, |x| x.0));
                }
                from = to;
            }
        }
        let parent_id = branch
            .parent
            .map_or(0, |(p, slot)| t.branches[p].nodes[slot].identity);
        let mut v = Vec::with_capacity(order.len() + 1);
        let mut left = sum;
        for (slot, n) in order {
            left = left.saturating_sub(n.size);
            if n.dir > 0 && !self.remembered.is_empty() {
                if let Some(open) = self.remembered.remove(&n.identity) {
                    self.open.entry(n.dir).or_insert(open);
                }
            }
            if expanded(n, depth, sum, &self.open, self.layers.contains_key(&n.dir))
                || self.folds.contains_key(&n.dir)
            {
                self.collect(t, n.dir, depth + 1, n.size, keep);
            }
            if let Some((_, mut old)) = prev.remove(&slot).filter(|(_, t)| {
                t.n.identity == n.identity && t.n.dir == n.dir && t.n.name == n.name
            }) {
                old.n.modified = n.modified;
                old.n.attributes = n.attributes;
                old.n.logical = n.logical;
                old.n.allocated = n.allocated;
                if old.n.size != n.size || old.n.files != n.files {
                    old.captions.take();
                    old.n.size = n.size;
                    old.n.files = n.files;
                }
                v.push(old);
            } else {
                v.push(Tile {
                    slot,
                    n: n.clone(),
                    weight: if first {
                        self.remembered_weights
                            .remove(&(parent_id, n.identity, n.name.clone()))
                            .unwrap_or(n.size as f64)
                    } else {
                        1.
                    },
                    captions: Default::default(),
                    split: Default::default(),
                });
            }
        }
        if left > 0 {
            v.push(Tile {
                slot: usize::MAX,
                n: Node {
                    identity: 0,
                    name: tr("Other items", "Outros itens").into(),
                    size: left,
                    files: 0,
                    dir: 0,
                    ..Node::default()
                },
                weight: prev.get(&usize::MAX).map_or(left as f64, |x| x.1.weight),
                captions: Default::default(),
                split: Default::default(),
            });
        }
        self.layers.insert(d, v);
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        actual: u64,
        loading: bool,
        animate: bool,
        search: Option<&Search>,
    ) {
        self.hit = None;
        self.hover = None;
        let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.06);
        let interrupted =
            ui.is_enabled() && ui.rect_contains_pointer(r) && ui.input(|i| i.pointer.any_pressed());
        let a = if animate && !interrupted {
            1. - (-dt * 18.).exp()
        } else {
            1.
        };
        let freeze =
            loading && ui.input(|i| i.pointer.any_down() && !i.pointer.is_decidedly_dragging());
        self.tick(dt);
        self.motion = !self.folds.is_empty();
        for layer in self.layers.values_mut() {
            for tile in layer {
                let goal = tile.n.size as f64;
                if !freeze {
                    tile.weight += (goal - tile.weight) * a as f64;
                }
                if (goal - tile.weight).abs() < 1. + goal * 0.002 {
                    tile.weight = goal;
                } else {
                    self.motion = true;
                }
            }
        }
        if self.motion && (!freeze || !self.folds.is_empty()) {
            ui.ctx().request_repaint();
        }
        self.zoom = self.zoom.max(1.);
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(r);
        let mut pulling = false;
        if hovered && search.is_none() {
            let (scroll, pinch, pointer, drag) = ui.input(|i| {
                (
                    if animate {
                        i.smooth_scroll_delta.y
                    } else {
                        i.raw_scroll_delta.y
                    },
                    i.zoom_delta(),
                    i.pointer.hover_pos(),
                    if i.pointer.is_decidedly_dragging() {
                        i.pointer.delta()
                    } else {
                        Vec2::ZERO
                    },
                )
            });
            if let Some(pos) = pointer {
                let zooming = scroll != 0. || pinch != 1.;
                if zooming || drag != Vec2::ZERO {
                    self.focus = None;
                }
                let before = self.zoom;
                self.zoom = (self.zoom * (scroll * 0.004).exp() * pinch).clamp(1., 128.);
                self.offset = (pos - r.min) - (pos - r.min - self.offset) * (self.zoom / before);
                pulling = self.zoom > 1.
                    && ui.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging());
                if pulling {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    let bounded = self.offset.clamp(r.size() * (1. - self.zoom), Vec2::ZERO);
                    let resistance = 1. / (1. + (self.offset - bounded).length() / 9.);
                    self.offset += drag * resistance;
                    self.velocity = ui
                        .input(|i| i.pointer.velocity())
                        .clamp(Vec2::splat(-1500.), Vec2::splat(1500.));
                } else if zooming {
                    self.velocity = Vec2::ZERO;
                }
            }
        }
        if search.is_none() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.focus = Some((1., Vec2::ZERO));
            self.velocity = Vec2::ZERO;
        }
        if let Some((z, dest)) = self.focus.filter(|_| search.is_none()) {
            self.zoom += (z - self.zoom) * a;
            self.offset += (dest - self.offset) * a;
            if (self.offset - dest).length() < 0.35 && (self.zoom - z).abs() < 0.0003 {
                self.zoom = z;
                self.offset = dest;
                self.focus = None;
            } else {
                ui.ctx().request_repaint();
            }
        }
        let min = r.size() * (1. - self.zoom);
        if !animate || self.zoom <= 1. {
            self.offset = self.offset.clamp(min, Vec2::ZERO);
            self.velocity = Vec2::ZERO;
        } else if !pulling && search.is_none() {
            let edge = self.offset.clamp(min, Vec2::ZERO);
            if edge != self.offset {
                self.velocity = Vec2::ZERO;
                self.offset += (edge - self.offset) * a;
                if (self.offset - edge).length() < 0.25 {
                    self.offset = edge;
                }
            } else if self.velocity.length() > 2. {
                self.offset += self.velocity * dt;
                self.velocity *= (-dt * 13.).exp();
            } else {
                self.velocity = Vec2::ZERO;
            }
            if self.velocity != Vec2::ZERO || edge != self.offset {
                ui.ctx().request_repaint();
            }
        }
        if self.dragging && !pulling {
            ui.ctx().request_repaint();
        }
        self.dragging = pulling;
        // Neither capacity nor the OS used-byte count enters the map geometry.
        // Keep the full viewport covered even while the gesture springs back.
        let canvas = covering_rect(r, self.offset, self.zoom);
        let p = ui.painter_at(r);
        if actual == 0 {
            label(
                &p,
                r.center(),
                Align2::CENTER_CENTER,
                if loading {
                    tr("Scanning…", "Lendo os primeiros itens…")
                } else {
                    tr(
                        "No space mapped. Check permissions or select another folder.",
                        "Nenhum espaço mapeado. Confira as permissões ou escolha outra pasta.",
                    )
                },
                16.,
                true,
                colors(ui.visuals().dark_mode).sub,
            );
            return;
        }
        let target_parallax = if animate && hovered && !pulling && search.is_none() {
            ui.input(|i| i.pointer.hover_pos())
                .map(|pos| {
                    let half = (r.size() * 0.5).max(Vec2::splat(1.));
                    ((pos - r.center()) / half).clamp(Vec2::splat(-1.), Vec2::splat(1.))
                })
                .unwrap_or(Vec2::ZERO)
        } else {
            Vec2::ZERO
        };
        if animate {
            let pk = 1. - (-dt * 10.).exp();
            self.parallax += (target_parallax - self.parallax) * pk;
            if (target_parallax - self.parallax).length() > 0.002 {
                ui.ctx().request_repaint();
            } else {
                self.parallax = target_parallax;
            }
        } else {
            self.parallax = Vec2::ZERO;
        }
        let mut scene = Scene {
            ui,
            clip: r,
            layers: &self.layers,
            folds: &self.folds,
            open: &self.open,
            hover: None,
            hover_bounds: None,
            hit: None,
            small: None,
            origin: Vec2::splat(0.5),
            parallax: self.parallax,
            animate,
            total: actual,
            alpha: 1.,
            dark: ui.visuals().dark_mode,
            layer: self.layer,
            reference: self.reference,
            search,
        };
        scene.paint(ROOT, canvas, 0);
        // Smooth gliding Cobalt optical hover loupe above the treemap.
        if animate && search.is_none() {
            let lk = 1. - (-dt * 24.).exp();
            if let Some(target_b) = scene.hover_bounds {
                self.hover_rect = Some(match self.hover_rect {
                    Some(prev) => Rect::from_min_max(
                        prev.min + (target_b.min - prev.min) * lk,
                        prev.max + (target_b.max - prev.max) * lk,
                    ),
                    None => target_b,
                });
                self.hover_alpha += (1. - self.hover_alpha) * lk;
                let curr = self.hover_rect.unwrap();
                let dist = (curr.min - target_b.min).length() + (curr.max - target_b.max).length();
                if dist > 0.35 || (1. - self.hover_alpha) > 0.01 {
                    ui.ctx().request_repaint();
                } else {
                    self.hover_rect = Some(target_b);
                    self.hover_alpha = 1.;
                }
            } else {
                self.hover_alpha *= (-dt * 18.).exp();
                if self.hover_alpha > 0.01 {
                    ui.ctx().request_repaint();
                } else {
                    self.hover_alpha = 0.;
                    self.hover_rect = None;
                }
            }
            if let Some(loupe) = self.hover_rect.filter(|_| self.hover_alpha > 0.02) {
                let c = colors(ui.visuals().dark_mode);
                let a_outer = (235. * self.hover_alpha) as u8;
                let a_inner = (72. * self.hover_alpha) as u8;
                let outer_col =
                    Color32::from_rgba_unmultiplied(c.blue.r(), c.blue.g(), c.blue.b(), a_outer);
                p.rect_stroke(
                    loupe,
                    0,
                    Stroke::new(2.0_f32, outer_col),
                    StrokeKind::Inside,
                );
                if loupe.width() > 6. && loupe.height() > 6. {
                    p.line_segment(
                        [
                            loupe.left_top() + vec2(2., 2.5),
                            loupe.right_top() + vec2(-2., 2.5),
                        ],
                        Stroke::new(1.0_f32, Color32::from_white_alpha(a_inner)),
                    );
                }
            }
        } else {
            self.hover_rect = None;
            self.hover_alpha = 0.;
        }
        if let Some(b) = scene.small {
            let z = (self.zoom * (168. / b.width()).max(104. / b.height())).clamp(self.zoom, 128.);
            let dest = (r.size() / 2. - (b.center() - canvas.min) * (z / self.zoom))
                .clamp(r.size() * (1. - z), Vec2::ZERO);
            self.focus = Some((z, dest));
            self.velocity = Vec2::ZERO;
            ui.ctx().request_repaint();
        }
        self.hover = scene.hover;
        self.hit = scene.hit;
        self.origin = scene.origin;
    }
}
fn covering_rect(view: Rect, offset: Vec2, zoom: f32) -> Rect {
    Rect::from_min_size(view.min + offset, view.size() * zoom).union(view)
}
// Spatial partition by byte weight. Splits are common edges for both siblings.
fn partition(v: &[Tile], r: Rect, sum: f64, clip: Rect, f: &mut impl FnMut(&Tile, Rect)) {
    if v.is_empty() || sum <= 0. || r.width() < 1. || r.height() < 1. || !r.intersects(clip) {
        return;
    }
    if v.len() == 1 || r.width() * r.height() < 5. {
        f(&v[0], r);
        return;
    }
    let mut cut = 1;
    let mut a = v[0].weight;
    while cut < v.len() - 1
        && a < sum / 2.
        && (a + v[cut].weight - sum / 2.).abs() < (a - sum / 2.).abs()
    {
        a += v[cut].weight;
        cut += 1;
    }
    // Each internal boundary is unique. Avoid flipping a near-square
    // subdivision back and forth when neighboring byte counts change.
    let split = &v[cut].split;
    let axis = match split.get() {
        Some(last) if r.width().max(r.height()) < 1.16 * r.width().min(r.height()) => last,
        _ => usize::from(r.width() < r.height()),
    };
    split.set(Some(axis));
    let mut left = r;
    let mut right = r;
    left.max[axis] = (r.min[axis] + r.size()[axis] * (a / sum) as f32).round();
    right.min[axis] = left.max[axis];
    partition(&v[..cut], left, a, clip, f);
    partition(&v[cut..], right, sum - a, clip, f);
}
pub fn tint(files: u64, dark: bool) -> (Color32, Color32) {
    if dark {
        let bg = match files {
            0..=1 => rgb(47, 79, 128),
            2..=9 => rgb(41, 71, 118),
            10..=99 => rgb(36, 64, 108),
            100..=999 => rgb(31, 56, 97),
            1_000..=9_999 => rgb(27, 49, 86),
            10_000..=99_999 => rgb(23, 42, 74),
            100_000..=999_999 => rgb(20, 35, 62),
            _ => rgb(17, 29, 51),
        };
        return (bg, rgb(241, 245, 249));
    }
    match files {
        0..=1 => (rgb(219, 234, 254), INK),
        2..=9 => (rgb(191, 219, 254), INK),
        10..=99 => (rgb(147, 197, 253), INK),
        100..=999 => (rgb(96, 165, 250), INK),
        1_000..=9_999 => (rgb(37, 99, 235), WHITE),
        10_000..=99_999 => (rgb(29, 78, 216), WHITE),
        100_000..=999_999 => (rgb(30, 64, 175), WHITE),
        _ => (rgb(23, 37, 84), WHITE),
    }
}
struct Scene<'a> {
    dark: bool,
    layer: Layer,
    reference: i64,
    total: u64,
    small: Option<Rect>,
    alpha: f32,
    origin: Vec2,
    parallax: Vec2,
    animate: bool,
    folds: &'a HashMap<usize, Fold>,
    open: &'a HashMap<usize, bool>,
    ui: &'a Ui,
    clip: Rect,
    layers: &'a HashMap<usize, Vec<Tile>>,
    search: Option<&'a Search>,
    hover: Option<(usize, usize)>,
    hover_bounds: Option<Rect>,
    hit: Option<Action>,
}
impl Scene<'_> {
    fn paint(&mut self, d: usize, r: Rect, depth: usize) {
        let Some(v) = self.layers.get(&d) else { return };
        let sum = v.iter().map(|t| t.weight).sum();
        partition(v, r, sum, self.clip, &mut |t, b| {
            let n = &t.n;
            let category = self.layer.category(n, self.reference);
            let (bg, fg) = if t.slot == usize::MAX {
                tint(0, self.dark)
            } else {
                tint(TINT_RANK[category], self.dark)
            };
            let mut p = self.ui.painter_at(self.clip);
            let mut alpha = self.alpha;
            if let Some(f) = self.folds.get(&d) {
                let center = r.min + r.size() * f.origin;
                let delay = (b.center().distance(center) / r.size().length()).min(1.) * 0.38;
                let reveal = ease((f.phase - delay) / (1. - delay));
                alpha *= reveal;
            }
            let dimmed = self
                .search
                .and_then(|s| s.matches.as_ref())
                .is_some_and(|marks| {
                    if t.slot == usize::MAX {
                        let visible: HashSet<_> = v.iter().map(|tile| tile.slot).collect();
                        !marks.omitted(d, |slot| visible.contains(&slot))
                    } else {
                        !marks.related((d, t.slot))
                    }
                });
            let selected = self
                .search
                .is_some_and(|s| s.selected.contains(&(d, t.slot)));
            p.set_opacity(if dimmed && !selected {
                alpha * 0.28
            } else {
                alpha
            });
            p.rect_filled(b, 0, bg);
            // Subtle stepped cartographic specular rim along top edge of larger tiles.
            if b.width() > 28. && b.height() > 18. {
                p.line_segment(
                    [b.left_top() + vec2(0., 0.5), b.right_top() + vec2(0., 0.5)],
                    Stroke::new(
                        1.0_f32,
                        Color32::from_white_alpha(if self.dark { 18 } else { 42 }),
                    ),
                );
            }
            if b.width() < 3. || b.height() < 3. {
                return;
            }
            let opened = self.layers.contains_key(&n.dir);
            let target = self.open.get(&n.dir).copied().unwrap_or(opened);
            let fold = self.folds.get(&n.dir);
            let inside = opened && b.width() > 65. && b.height() > 49.;
            let stacked = inside && b.width() < 109. && b.height() > 74.;
            let head = if stacked {
                38.
            } else if depth == 0 {
                28.
            } else {
                24.
            };
            let hot = if inside {
                Rect::from_min_size(b.min, vec2(b.width(), head))
            } else {
                b
            };
            let mut hover = false;
            let info = || t.captions.get_or_init(|| Captions::new(n));
            if hot.intersects(self.clip) {
                let hit_rect = hot;
                let response = self
                    .ui
                    .interact(
                        hit_rect.intersect(self.clip),
                        Id::new(("node", d, t.slot)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                hover = response.hovered() || response.has_focus();
                if hover {
                    self.hover = Some((d, t.slot));
                    self.hover_bounds = Some(b);
                    p.rect_filled(
                        hot,
                        0,
                        Color32::from_white_alpha(if fg == WHITE { 10 } else { 28 }),
                    );
                }
                if self.search.is_some() {
                    if response.clicked() && t.slot != usize::MAX {
                        self.hit = Some(Action::Pick(d, t.slot, self.ui.input(|i| i.modifiers)));
                    }
                } else if response.clicked() || response.secondary_clicked() {
                    if response.clicked()
                        && !target
                        && n.dir > 0
                        && (b.width() < 96. || b.height() < 65.)
                    {
                        self.small = Some(b);
                    }
                    self.origin = response
                        .interact_pointer_pos()
                        .map(|pos| ((pos - b.min) / b.size()).clamp(Vec2::ZERO, Vec2::splat(1.)))
                        .unwrap_or(Vec2::splat(0.5));
                    self.hit = Some(if t.slot == usize::MAX {
                        Action::List(d)
                    } else if response.secondary_clicked() {
                        Action::Menu(d, t.slot)
                    } else if n.dir > 0 {
                        Action::Toggle(n.dir, !target)
                    } else {
                        Action::File(d, t.slot)
                    });
                }
                if hover {
                    response.on_hover_ui_at_pointer(|ui| {
                        let c = colors(self.dark);
                        ui.set_max_width(390.);
                        ui.label(RichText::new(&*n.name).font(font(14.5, true)).color(c.ink));
                        let mut line =
                            format!("{}   ·   {}", info().amount, percent(n.size, self.total));
                        if n.dir > 0 {
                            line.push_str("   ·   ");
                            line.push_str(&info().count);
                        }
                        ui.label(RichText::new(line).font(font(12.5, false)).color(c.sub));
                        if self.total > 0 {
                            let share = (n.size as f32 / self.total as f32).clamp(0., 1.);
                            let (bar_r, _) = ui.allocate_exact_size(vec2(190., 5.), Sense::hover());
                            ui.painter().rect_filled(bar_r, 2.5, c.line);
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    bar_r.min,
                                    vec2((bar_r.width() * share).max(3.), 5.),
                                ),
                                2.5,
                                c.blue,
                            );
                        }
                        if t.slot != usize::MAX {
                            ui.horizontal(|ui| {
                                let (dot_r, _) =
                                    ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
                                ui.painter().rect_filled(dot_r, 2., bg);
                                ui.label(
                                    RichText::new(format!(
                                        "{}: {}",
                                        self.layer.label(),
                                        self.layer.description(category)
                                    ))
                                    .font(font(12., false))
                                    .color(c.sub),
                                );
                            });
                        }
                    });
                }
            }
            let edge = if hover {
                if self.dark || fg == WHITE {
                    rgb(124, 179, 255)
                } else {
                    rgb(29, 78, 216)
                }
            } else if self.dark {
                rgb(62, 84, 116)
            } else if fg == WHITE {
                rgb(147, 197, 253)
            } else {
                rgb(148, 163, 184)
            };
            if inside {
                let Captions {
                    amount, compact, ..
                } = info();
                let band = Rect::from_min_size(b.min, vec2(b.width(), head)).intersect(self.clip);
                if band.is_positive() {
                    // Subtle header-band depth tint distinguishing opened container plates.
                    p.rect_filled(
                        band,
                        0,
                        Color32::from_black_alpha(if self.dark { 26 } else { 10 }),
                    );
                    let w = band.width();
                    let y = band.center().y;
                    if stacked && w > 42. {
                        fit(
                            &p,
                            rect(band.left() + 4., hot.top() + 1., w - 8., 18.),
                            &n.name,
                            12.,
                            true,
                            fg,
                            true,
                        );
                        fit(
                            &p,
                            rect(band.left() + 4., hot.top() + 18., w - 8., 18.),
                            compact,
                            12.,
                            false,
                            fg,
                            true,
                        );
                    } else if w >= 92. {
                        let phase = fold.map_or(1., |f| ease(f.phase));
                        let angle = phase * std::f32::consts::FRAC_PI_2
                            + (phase * std::f32::consts::PI).sin() * 0.11;
                        let rot = emath::Rot2::from_angle(angle);
                        let pivot = pos2(band.left() + 12., y);
                        p.add(Shape::line(
                            [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
                                .into_iter()
                                .map(|delta| pivot + rot * delta)
                                .collect(),
                            Stroke::new(1.5_f32, fg),
                        ));
                        let narrow = w < 155.;
                        let sr = label(
                            &p,
                            pos2(band.right() - if narrow { 4. } else { 8. }, y - 1.),
                            Align2::RIGHT_CENTER,
                            if narrow { compact } else { amount },
                            if narrow { 12. } else { 13. },
                            true,
                            fg,
                        );
                        let margin = if narrow { 21. } else { 24. };
                        fit(
                            &p,
                            rect(
                                band.left() + margin,
                                hot.top(),
                                sr.left() - band.left() - margin - 4.,
                                head,
                            ),
                            &n.name,
                            if narrow { 12.5 } else { 14. },
                            true,
                            fg,
                            false,
                        );
                    } else {
                        fit(&p, band.shrink2(vec2(3., 0.)), amount, 12., true, fg, true);
                    }
                }
                let inner = Rect::from_min_max(b.min + vec2(2., head), b.max - vec2(2., 2.));
                let outer_clip = self.clip;
                let parent_alpha = self.alpha;
                self.alpha = alpha;
                if let Some(f) = fold {
                    let k = ease(f.phase);
                    let point = inner.min + inner.size() * f.origin;
                    let reveal = Rect::from_min_max(
                        point + (inner.min - point) * (0.78 + 0.22 * k),
                        point + (inner.max - point) * (0.78 + 0.22 * k),
                    );
                    self.clip = outer_clip.intersect(reveal);
                }
                self.paint(n.dir, inner, depth + 1);
                self.clip = outer_clip;
                self.alpha = parent_alpha;
            } else {
                let vis = b.intersect(self.clip);
                let w = vis.width();
                let h = vis.height();
                let caption = || {
                    if w < 57. {
                        &info().tiny
                    } else if w < 68. {
                        &info().compact
                    } else {
                        &info().amount
                    }
                };
                if w > 60. && h > 34. {
                    let big = w > 165. && h > 115.;
                    let mid = w > 92. && h > 60.;
                    let roomy = w > 250. && h > 175.;
                    let pt = if roomy {
                        20.
                    } else if big {
                        18.
                    } else if mid {
                        15.
                    } else {
                        12.
                    };
                    let py = if roomy {
                        30.
                    } else if big {
                        24.
                    } else if mid {
                        20.
                    } else {
                        15.
                    };
                    let cy = vis.center().y;
                    let depth_shift = if self.animate && !hover {
                        (self.parallax * -(1.0 + (depth.min(4) as f32) * 0.4))
                            .clamp(Vec2::splat(-3.), Vec2::splat(3.))
                    } else {
                        Vec2::ZERO
                    };
                    fit(
                        &p,
                        rect(
                            vis.left() + 4. + depth_shift.x,
                            cy - py - 1. + depth_shift.y,
                            w - 8.,
                            py + 1.,
                        ),
                        &n.name,
                        pt,
                        true,
                        fg,
                        true,
                    );
                    fit(
                        &p,
                        rect(
                            vis.left() + 2. + depth_shift.x,
                            cy + depth_shift.y,
                            w - 4.,
                            py + 1.,
                        ),
                        caption(),
                        if big {
                            16.
                        } else if mid {
                            14.
                        } else {
                            12.
                        },
                        false,
                        fg,
                        true,
                    );
                    if hover && n.dir > 0 && w > 80. && h > 58. {
                        icon(
                            &p,
                            rect(vis.right() - 22., vis.top() + 7., 14., 14.),
                            "close",
                            fg,
                        );
                    }
                } else if w > 104. && h >= 17. {
                    let sr = label(
                        &p,
                        vis.right_center() - vec2(4., 1.),
                        Align2::RIGHT_CENTER,
                        &info().amount,
                        12.,
                        false,
                        fg,
                    );
                    fit(
                        &p,
                        rect(vis.left() + 4., vis.top(), sr.left() - vis.left() - 8., h),
                        &n.name,
                        12.,
                        true,
                        fg,
                        false,
                    );
                } else if w > 55. && h >= 22. {
                    fit(
                        &p,
                        vis.shrink2(vec2(2., 0.)),
                        caption(),
                        12.,
                        false,
                        fg,
                        true,
                    );
                }
            }
            if selected {
                p.rect_stroke(
                    hot,
                    0,
                    Stroke::new(3.0_f32, colors(self.dark).blue),
                    StrokeKind::Inside,
                );
            } else if hover && !self.animate {
                p.rect_stroke(b, 0, Stroke::new(2.0_f32, edge), StrokeKind::Inside);
            } else {
                p.line_segment([b.left_top(), b.right_top()], Stroke::new(1.0_f32, edge));
                p.line_segment([b.left_top(), b.left_bottom()], Stroke::new(1.0_f32, edge));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(name: &str, d: usize, size: u64) -> Node {
        Node {
            identity: 0,
            name: name.into(),
            dir: d,
            size,
            files: 3,
            ..Node::default()
        }
    }
    fn tree() -> Tree {
        let mut t = Tree::default();
        t.branches.resize_with(9, Branch::default);
        t.size = 1000;
        t.branches[ROOT].nodes = vec![dir("Users", 2, 640), dir("Program Files", 3, 360)];
        t.branches[2].nodes = vec![dir("Perfil", 4, 640)];
        t.branches[3].nodes = vec![dir("JetBrains", 5, 360)];
        t.branches[4].nodes = vec![dir("AppData", 6, 480), dir("Downloads", 7, 160)];
        t.branches[5].nodes = vec![dir("CLion", 8, 360)];
        t.branches[6].nodes = vec![dir("Local", 0, 480)];
        t
    }
    fn frame(ctx: &Context, map: &mut Map, events: Vec<Event>) {
        let r = rect(0., 0., 1000., 600.);
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(r),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| map.draw(ui, r, 1000, false, false, None));
            },
        );
    }
    fn click(ctx: &Context, map: &mut Map, t: &Tree, pos: Pos2) -> (usize, bool) {
        frame(ctx, map, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                ctx,
                map,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        if let Some(Action::Toggle(d, on)) = map.hit.take() {
            map.toggle(d, on, false);
            map.snapshot(t);
            (d, on)
        } else {
            panic!("click at {pos:?}, hover {:?}", map.hover)
        }
    }
    #[test]
    fn users_and_program_files_stay_side_by_side() {
        let ctx = Context::default();
        fonts(&ctx);
        let t = tree();
        let mut m = Map::default();
        m.snapshot(&t);
        frame(&ctx, &mut m, vec![]);
        assert_eq!(click(&ctx, &mut m, &t, pos2(250., 300.)), (4, true));
        assert_eq!(click(&ctx, &mut m, &t, pos2(800., 300.)), (5, true));
        assert_eq!(click(&ctx, &mut m, &t, pos2(150., 150.)), (6, true));
        assert_eq!(click(&ctx, &mut m, &t, pos2(65., 40.)), (4, false));
        assert!(
            m.layers.contains_key(&2) && m.layers.contains_key(&5) && !m.layers.contains_key(&4)
        );
        assert_eq!(click(&ctx, &mut m, &t, pos2(65., 140.)), (4, true));
        assert!(m.layers.contains_key(&6));
        assert_eq!(click(&ctx, &mut m, &t, pos2(55., 12.)), (2, false));
        assert!(m.layers.contains_key(&5) && !m.layers.contains_key(&2));
    }
    #[test]
    fn reversible_transition() {
        let t = tree();
        let mut m = Map::default();
        m.snapshot(&t);
        m.toggle(4, true, true);
        m.snapshot(&t);
        m.tick(0.10);
        let a = m.folds[&4].phase;
        m.toggle(4, false, true);
        assert_eq!(m.folds[&4].phase, a);
        m.tick(0.03);
        assert!(m.folds[&4].phase < a);
        m.tick(0.2);
        assert!(!m.layers.contains_key(&4));
    }
    #[test]
    fn area_sums_to_full_view_during_growth() {
        let mut t = tree();
        let mut m = Map::default();
        for w in [700., 1380., 2240.] {
            let view = rect(12., 108., w, 563.);
            for (x, y) in [
                (1, 1),
                (10, 1),
                (10, 9),
                (800, 295),
                (900, 835),
                (1023, 835),
            ] {
                t.size = x + y;
                t.branches[ROOT].nodes[0].size = x;
                t.branches[ROOT].nodes[1].size = y;
                m.snapshot(&t);
                let layer = m.layers.get_mut(&ROOT).unwrap();
                for _ in 0..5 {
                    for tile in layer.iter_mut() {
                        tile.weight += (tile.n.size as f64 - tile.weight) * 0.25;
                    }
                    let mut area = 0.;
                    partition(
                        layer,
                        view,
                        layer.iter().map(|tile| tile.weight).sum(),
                        view,
                        &mut |_, r| area += r.area(),
                    );
                    assert_eq!(area, view.area());
                }
            }
            for delta in [vec2(-36., 17.), vec2(44., 88.), vec2(-w - 12., -600.)] {
                assert_eq!(covering_rect(view, delta, 2.).intersect(view), view);
            }
        }
    }
    #[test]
    fn similar_sizes_do_not_swap_positions() {
        let mut t = tree();
        let mut m = Map::default();
        t.branches[ROOT].nodes[0].size = 505;
        t.branches[ROOT].nodes[1].size = 495;
        m.snapshot(&t);
        t.branches[ROOT].nodes[0].size = 505;
        t.branches[ROOT].nodes[1].size = 518;
        t.size = 1023;
        m.snapshot(&t);
        assert_eq!(m.layers[&ROOT][0].slot, 0);
    }
    #[test]
    fn refreshed_folder_gets_its_state_by_identity() {
        let mut t = tree();
        t.branches[ROOT].nodes[0].identity = 222;
        t.branches[2].parent = Some((ROOT, 0));
        let mut old = Map::default();
        old.open.insert(2, false);
        let mut fresh = Map::default();
        fresh.remember(&old, &t);
        t.branches[ROOT].nodes[0].dir = 8;
        fresh.snapshot(&t);
        assert_eq!(fresh.open.get(&8), Some(&false));
        assert!(!fresh.open.contains_key(&2));
    }
    #[test]
    fn right_click_targets_a_folder_and_a_file() {
        let ctx = Context::default();
        fonts(&ctx);
        let mut t = tree();
        t.branches[ROOT].nodes[1].dir = 0;
        let mut m = Map::default();
        m.snapshot(&t);
        frame(&ctx, &mut m, vec![]);
        for (pos, d, slot) in [(pos2(320., 220.), 2, 0), (pos2(896., 398.), ROOT, 1)] {
            frame(&ctx, &mut m, vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut m,
                    vec![Event::PointerButton {
                        pos,
                        button: PointerButton::Secondary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
            assert!(matches!(m.hit.take(),Some(Action::Menu(a,b)) if (a,b)==(d,slot)));
        }
    }
    #[test]
    fn changing_language_refreshes_cached_labels_without_rebuilding_the_tree() {
        crate::lang::set(false);
        let mut t = tree();
        t.branches[ROOT].nodes[0].size = 1536;
        t.size = 1896;
        let mut m = Map::default();
        m.snapshot(&t);
        let labels = |m: &Map| {
            let tile = &m.layers[&ROOT][0];
            let caption = tile.captions.get_or_init(|| Captions::new(&tile.n));
            (caption.amount.clone(), caption.count.clone())
        };
        assert_eq!(labels(&m), ("1.5 KB".into(), "3 files".into()));
        crate::lang::set(true);
        m.relabel();
        assert_eq!(labels(&m), ("1,5 KB".into(), "3 arquivos".into()));
        assert_eq!(m.layers[&ROOT][0].n.name.as_ref(), "Users");
        crate::lang::set(false);
    }
    #[test]
    fn area_tracks_bytes() {
        let t = tree();
        let mut m = Map::default();
        m.snapshot(&t);
        let v = &m.layers[&ROOT];
        let r = rect(0., 0., 1000., 600.);
        let mut widths = vec![];
        partition(v, r, 1000., r, &mut |_, b| widths.push(b.width()));
        assert_eq!(widths, vec![640., 360.]);
    }
    #[test]
    fn pinch_to_zoom_scales_around_pointer_and_clears_velocity() {
        let ctx = Context::default();
        fonts(&ctx);
        let t = tree();
        let mut m = Map::default();
        m.snapshot(&t);
        let pos = pos2(250., 150.);
        m.velocity = vec2(200., -100.);
        m.focus = Some((4., vec2(-10., -10.)));
        frame(
            &ctx,
            &mut m,
            vec![Event::PointerMoved(pos), Event::Zoom(2.0)],
        );
        assert!((m.zoom - 2.0).abs() < 0.001);
        assert_eq!(m.focus, None);
        assert_eq!(m.velocity, Vec2::ZERO);
        assert!((m.offset.x - (-250.)).abs() < 1.0);
        assert!((m.offset.y - (-150.)).abs() < 1.0);
    }
}

#[cfg(test)]
mod perf {
    use super::*;
    #[test]
    #[ignore = "manual performance comparison"]
    fn cpu_frames() {
        let ctx = Context::default();
        fonts(&ctx);
        let mut t = Tree::default();
        t.branches.resize_with(7, Branch::default);
        for i in 2..7 {
            let mut bytes = 0;
            for j in 1..=400 {
                let size = 4_000_000_000u64 / (j as u64 * j as u64 + i as u64);
                t.branches[i].nodes.push(Node {
                    identity: 0,
                    name: format!("arquivo_{i}_{j}.dll").into(),
                    size,
                    dir: 0,
                    files: 1,
                    ..Node::default()
                });
                bytes += size;
            }
            t.size += bytes;
            t.branches[ROOT].nodes.push(Node {
                identity: 0,
                name: format!("Pasta {i}").into(),
                size: bytes,
                dir: i,
                files: 400,
                ..Node::default()
            });
        }
        let mut m = Map::default();
        m.snapshot(&t);
        let mut frames = vec![];
        let r = rect(0., 0., 1360., 768.);
        for k in 0..200 {
            let before = std::time::Instant::now();
            let out = ctx.run(
                RawInput {
                    time: Some(k as f64 / 60.),
                    screen_rect: Some(r),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| m.draw(ui, r, t.size, false, false, None));
                },
            );
            let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
            std::hint::black_box(&primitives);
            if k >= 20 {
                frames.push(before.elapsed().as_micros());
            }
        }
        frames.sort_unstable();
        println!("frame: p50 {}us p95 {}us", frames[90], frames[171]);
    }
}
