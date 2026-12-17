use crate::{
    map::path_of,
    scan::{Node, Shared, Tree},
    ui::{group, size, tr},
};
use eframe::egui::*;
use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub type Entry = (usize, usize);
const SECOND: i64 = 10_000_000;
const EPOCH: i64 = 116_444_736_000_000_000;

pub fn reference_time() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH.saturating_add(i64::try_from(elapsed.as_nanos() / 100).unwrap_or(i64::MAX))
}

pub(crate) fn reference_label(value: i64) -> String {
    // Civil date conversion for the UTC reference shown in the query UI.
    let seconds = (value - EPOCH).div_euclid(SECOND);
    let z = seconds.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let day = z - era * 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let month = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = year + 400 * era + i64::from(m <= 2);
    let clock = seconds.rem_euclid(86400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        clock / 3600,
        clock / 60 % 60
    )
}

#[derive(Clone, Copy)]
enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}
impl Op {
    fn parse(s: &str, default: Self) -> (Self, &str) {
        for (sign, op) in [
            (">=", Self::Ge),
            ("<=", Self::Le),
            (">", Self::Gt),
            ("<", Self::Lt),
            ("=", Self::Eq),
        ] {
            if let Some(rest) = s.strip_prefix(sign) {
                return (op, rest);
            }
        }
        (default, s)
    }
    fn test(self, a: u64, b: u64) -> bool {
        match self {
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Ge => a >= b,
            Self::Eq => a == b,
        }
    }
}

enum Rule {
    Name(String),
    Glob(Vec<char>),
    Extension(String),
    Size(Op, u64),
    Age(Op, u64),
}

#[derive(Default)]
struct Query(Vec<Rule>);
#[derive(Debug)]
enum Syntax {
    Quote,
    Name,
    Size,
    Age,
    Field,
}
impl Syntax {
    fn label(&self) -> &'static str {
        match self {
            Self::Quote => tr("Close the quoted phrase.", "Feche a expressão entre aspas."),
            Self::Name => tr("Enter a name or extension.", "Informe um nome ou extensão."),
            Self::Size => tr(
                "Invalid size. Try >5GB, size:<=20MiB, or size:0B.",
                "Tamanho inválido. Use >5GB, size:<=20MiB ou size:0B.",
            ),
            Self::Age => tr(
                "Invalid age. Try age:1y or age:<30d.",
                "Idade inválida. Use age:1y ou age:<30d.",
            ),
            Self::Field => tr(
                "Unknown field. Use name:, ext:, size: or age:.",
                "Campo desconhecido. Use name:, ext:, size: ou age:.",
            ),
        }
    }
}

// Decimal arithmetic is checked and exact down to the underlying unit.
fn quantity(value: &str, units: &[(&str, u64)]) -> Option<u64> {
    let split = value
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
        .unwrap_or(value.len());
    let (digits, suffix) = value.split_at(split);
    let factor = u128::from(units.iter().find(|(u, _)| *u == suffix)?.1);
    let (whole, fraction) = digits.split_once(['.', ',']).unwrap_or((digits, ""));
    let integral = whole.parse::<u128>().ok()?.checked_mul(factor)?;
    let nanos = if fraction.is_empty() {
        0
    } else {
        let scale = 10u128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
        fraction.parse::<u128>().ok()?.checked_mul(factor)? / scale
    };
    u64::try_from(integral.checked_add(nanos)?).ok()
}

fn glob(pattern: &[char], text: &str) -> bool {
    let mut unread = text.chars();
    let mut p = 0;
    let mut wildcard = None;
    loop {
        if pattern.get(p) == Some(&'*') {
            p += 1;
            wildcard = Some((p, unread.clone()));
            continue;
        }
        match (pattern.get(p), unread.clone().next()) {
            (None, None) => return true,
            (Some(pattern_c), Some(c)) if *pattern_c == '?' || *pattern_c == c => {
                p += 1;
                unread.next();
                continue;
            }
            _ => {}
        }
        let Some((restart, remaining)) = &mut wildcard else {
            return false;
        };
        if remaining.next().is_none() {
            return false;
        }
        p = *restart;
        unread.clone_from(remaining);
    }
}

impl Query {
    fn parse(s: &str) -> Result<Self, Syntax> {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        for c in s.chars() {
            if c == '"' {
                quoted = !quoted;
            } else if c.is_whitespace() && !quoted {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            } else {
                word.push(c);
            }
        }
        if quoted {
            return Err(Syntax::Quote);
        }
        if !word.is_empty() {
            words.push(word);
        }
        let mut rules = Vec::new();
        for entry in words {
            let lower = entry.to_lowercase();
            let (field, value) = lower.split_once(':').unwrap_or(("", lower.as_str()));
            let rule = match field {
                "age" => {
                    let (op, value) = Op::parse(value, Op::Ge);
                    let age = quantity(
                        value,
                        &[
                            ("h", 3600),
                            ("d", 86400),
                            ("w", 604800),
                            ("m", 2592000),
                            ("y", 31536000),
                        ],
                    )
                    .ok_or(Syntax::Age)?;
                    Rule::Age(op, age)
                }
                "size" | "" if field == "size" || value.starts_with(['<', '>', '=']) => {
                    let (op, value) = Op::parse(value, Op::Eq);
                    let bytes = quantity(
                        value,
                        &[
                            ("", 1),
                            ("b", 1),
                            ("kb", 1000),
                            ("mb", 1000000),
                            ("gb", 1000000000),
                            ("tb", 1000000000000),
                            ("kib", 1024),
                            ("mib", 1048576),
                            ("gib", 1073741824),
                            ("tib", 1099511627776),
                        ],
                    )
                    .ok_or(Syntax::Size)?;
                    Rule::Size(op, bytes)
                }
                "ext" => {
                    let value = value.trim_start_matches('.');
                    if value.is_empty() {
                        return Err(Syntax::Name);
                    }
                    Rule::Extension(value.to_owned())
                }
                "" | "name" => {
                    if value.is_empty() || value.contains(':') {
                        return Err(Syntax::Name);
                    }
                    if value.contains(['*', '?']) {
                        Rule::Glob(value.chars().collect())
                    } else {
                        Rule::Name(value.to_owned())
                    }
                }
                _ => return Err(Syntax::Field),
            };
            rules.push(rule);
        }
        Ok(Self(rules))
    }

    fn matches(&self, node: &Node, reference: i64) -> bool {
        let mut lower = None;
        self.0.iter().all(|r| match r {
            Rule::Name(text) => lower
                .get_or_insert_with(|| node.name.to_lowercase())
                .contains(text),
            Rule::Glob(pattern) => glob(
                pattern,
                lower.get_or_insert_with(|| node.name.to_lowercase()),
            ),
            Rule::Extension(ext) => {
                node.dir == 0
                    && Path::new(
                        lower
                            .get_or_insert_with(|| node.name.to_lowercase())
                            .as_str(),
                    )
                    .extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|suffix| suffix == ext)
            }
            Rule::Size(op, limit) => op.test(
                if node.dir == 0 {
                    node.allocated
                } else {
                    node.size
                },
                *limit,
            ),
            Rule::Age(op, limit) => {
                node.modified > 0
                    && op.test(
                        (reference.saturating_sub(node.modified).max(0) / SECOND) as u64,
                        *limit,
                    )
            }
        })
    }
}

const SEARCH_CHUNK: usize = 512;

enum TreeView<'a> {
    Live(&'a Shared),
    #[cfg(test)]
    Fixture(&'a Tree),
}
impl TreeView<'_> {
    fn read<T>(&self, f: impl FnOnce(&Tree) -> T) -> Option<T> {
        match self {
            Self::Live(data) => {
                let tree = data.read().ok()?;
                Some(f(&tree))
            }
            #[cfg(test)]
            Self::Fixture(tree) => Some(f(tree)),
        }
    }
}

pub struct Matches {
    pub rows: Vec<Entry>,
    related: BTreeSet<Entry>,
    weighted: BTreeSet<Entry>,
}
impl Matches {
    fn build(
        view: TreeView<'_>,
        query: &Query,
        reference: i64,
        cancelled: &AtomicBool,
    ) -> Option<Self> {
        let mut out = Self {
            rows: Vec::new(),
            related: BTreeSet::new(),
            weighted: BTreeSet::new(),
        };
        let branches = view.read(|t| t.branches.len())?;
        for d in 0..branches {
            let mut slot = 0;
            loop {
                if cancelled.load(Relaxed) {
                    return None;
                }
                // Branch/slot identities are stable within one job. Drop the
                // lock between chunks so scanning can publish progressive batches.
                let done = view.read(|t| {
                    let branch = t.branches.get(d)?;
                    let end = (slot + SEARCH_CHUNK).min(branch.nodes.len());
                    for index in slot..end {
                        let node = &branch.nodes[index];
                        if query.matches(node, reference) {
                            out.rows.push((d, index));
                            out.mark((d, index), node.size);
                            let mut up = branch.parent;
                            while let Some(k) = up {
                                let Some(parent) = entry(t, k) else {
                                    break;
                                };
                                if !out.mark(k, parent.size) {
                                    break;
                                }
                                up = t.branches[k.0].parent;
                            }
                        }
                    }
                    slot = end;
                    Some(end == branch.nodes.len())
                })??;
                if done {
                    break;
                }
            }
        }
        Some(out)
    }
    fn mark(&mut self, k: Entry, size: u64) -> bool {
        if size > 0 {
            self.weighted.insert(k);
        }
        self.related.insert(k)
    }
    pub fn related(&self, key: Entry) -> bool {
        self.related.contains(&key)
    }
    pub fn omitted(&self, branch: usize, visible: impl Fn(usize) -> bool) -> bool {
        self.weighted
            .range((branch, 0)..(branch, usize::MAX))
            .any(|&(_, slot)| !visible(slot))
    }
}

fn entry(tree: &Tree, (d, slot): Entry) -> Option<&Node> {
    tree.branches.get(d)?.nodes.get(slot)
}

fn totals(
    view: TreeView<'_>,
    selected: &BTreeSet<Entry>,
    cancelled: &AtomicBool,
) -> Option<(u64, usize)> {
    enum Pending {
        Item(Entry),
        Group(usize, std::ops::Range<usize>),
    }
    let mut folders = HashSet::new();
    let mut ids = HashSet::new();
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut stack: Vec<Pending> = selected.iter().copied().map(Pending::Item).collect();
    // Explicit files can also be reached through a selected ancestor.
    let mut visited = HashSet::new();
    while !stack.is_empty() {
        if cancelled.load(Relaxed) {
            return None;
        }
        view.read(|t| {
            for _ in 0..SEARCH_CHUNK {
                let Some(next) = stack.pop() else {
                    break;
                };
                let k = match next {
                    Pending::Item(k) => k,
                    Pending::Group(dir, mut slots) => {
                        let Some(slot) = slots.next() else {
                            continue;
                        };
                        if !slots.is_empty() {
                            stack.push(Pending::Group(dir, slots));
                        }
                        (dir, slot)
                    }
                };
                if !visited.insert(k) {
                    continue;
                }
                let Some(n) = entry(t, k) else {
                    continue;
                };
                if n.dir > 0 {
                    if folders.insert(n.dir) {
                        if let Some(b) = t.branches.get(n.dir) {
                            stack.push(Pending::Group(n.dir, 0..b.nodes.len()));
                        }
                    }
                } else if n.identity == 0 || ids.insert(n.identity) {
                    bytes = bytes.saturating_add(n.allocated);
                    files += 1;
                }
            }
        })?;
    }
    Some((bytes, files))
}

struct Task<T> {
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<T>,
}
impl<T: Send + 'static> Task<T> {
    fn start(f: impl FnOnce(&AtomicBool) -> Option<T> + Send + 'static) -> Self {
        let (send, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        std::thread::spawn(move || {
            if let Some(value) = f(&signal) {
                let _ = send.send(value);
            }
        });
        Self { cancel, receiver }
    }
}
impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

pub struct Search {
    pub open: bool,
    input: String,
    applied: String,
    focus: bool,
    edit: Instant,
    started: Instant,
    revision: Option<(usize, bool)>,
    task: Option<Task<Matches>>,
    pub matches: Option<Matches>,
    pub selected: BTreeSet<Entry>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    scroll_to: Option<usize>,
    pub summary: Option<(u64, usize)>,
    aggregate: Option<Task<(u64, usize)>>,
    needs_total: bool,
    syntax: Option<Syntax>,
}
impl Default for Search {
    fn default() -> Self {
        Self {
            open: false,
            input: String::new(),
            applied: String::new(),
            focus: false,
            edit: Instant::now(),
            started: Instant::now(),
            revision: None,
            task: None,
            matches: None,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            scroll_to: None,
            summary: None,
            aggregate: None,
            needs_total: false,
            syntax: None,
        }
    }
}
impl Search {
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn update(
        &mut self,
        ctx: &Context,
        data: &Arc<Shared>,
        reference: i64,
        revision: (usize, bool),
    ) {
        if !self.open {
            return;
        }
        if self.input != self.applied && self.edit.elapsed() >= Duration::from_millis(180) {
            self.applied.clone_from(&self.input);
            self.revision = None;
            self.task = None;
            self.matches = None;
            self.syntax = None;
            self.clear();
        }
        if let Some(task) = &self.task {
            match task.receiver.try_recv() {
                Ok(found) => {
                    if let Some(old) = &self.matches {
                        let locate = |index: usize| {
                            let key = old.rows.get(index)?;
                            found.rows.binary_search(key).ok()
                        };
                        self.cursor = self.cursor.and_then(locate);
                        self.anchor = self.anchor.and_then(locate);
                    }
                    self.selected
                        .retain(|k| found.rows.binary_search(k).is_ok());
                    self.changed_selection();
                    self.matches = Some(found);
                    self.task = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.task = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let pending_revision = self.task.is_none()
            && self.revision != Some(revision)
            && self.applied == self.input
            && !self.applied.trim().is_empty();
        let cooldown = if self.revision.is_some() && revision.1 {
            Duration::from_millis(450).saturating_sub(self.started.elapsed())
        } else {
            // A final batch (including a stopped scan) may be the last UI
            // event. Apply it immediately instead of waiting for input.
            Duration::ZERO
        };
        if pending_revision && !cooldown.is_zero() {
            ctx.request_repaint_after(cooldown);
        }
        if pending_revision && cooldown.is_zero() {
            self.revision = Some(revision);
            match Query::parse(&self.applied) {
                Ok(query) => {
                    let data = data.clone();
                    self.started = Instant::now();
                    self.task = Some(Task::start(move |cancel| {
                        Matches::build(TreeView::Live(&data), &query, reference, cancel)
                    }));
                }
                Err(err) => self.syntax = Some(err),
            }
        }
        if self.needs_total {
            self.needs_total = false;
            if !self.selected.is_empty() {
                let set = self.selected.clone();
                let data = data.clone();
                self.aggregate = Some(Task::start(move |cancel| {
                    totals(TreeView::Live(&data), &set, cancel)
                }));
            }
        }
        if let Some(task) = &self.aggregate {
            match task.receiver.try_recv() {
                Ok(total) => {
                    self.summary = Some(total);
                    self.aggregate = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.aggregate = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.task.is_some() || self.aggregate.is_some() || self.input != self.applied {
            ctx.request_repaint_after(Duration::from_millis(55));
        }
    }

    fn changed_selection(&mut self) {
        self.aggregate = None;
        self.summary = None;
        self.needs_total = !self.selected.is_empty();
    }

    fn clear(&mut self) {
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.scroll_to = None;
        self.changed_selection();
    }

    fn pick(&mut self, row: usize, modifiers: Modifiers) {
        let Some(m) = &self.matches else {
            return;
        };
        let Some(&item) = m.rows.get(row) else {
            return;
        };
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(row).min(m.rows.len() - 1);
            if !modifiers.command && !modifiers.ctrl {
                self.selected.clear();
            }
            self.selected
                .extend(m.rows[anchor.min(row)..=anchor.max(row)].iter().copied());
        } else {
            if modifiers.command || modifiers.ctrl {
                if !self.selected.remove(&item) {
                    self.selected.insert(item);
                }
            } else {
                self.selected.clear();
                self.selected.insert(item);
            }
            self.anchor = Some(row);
        }
        self.cursor = Some(row);
        self.changed_selection();
    }

    pub fn pick_map(&mut self, k: Entry, modifiers: Modifiers) {
        if let Some(i) = self
            .matches
            .as_ref()
            .and_then(|m| m.rows.binary_search(&k).ok())
        {
            self.pick(i, modifiers);
            self.scroll_to = Some(i);
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        data: &Arc<Shared>,
        base: &Path,
        reference: i64,
        running: bool,
    ) {
        let mut open = self.open;
        let max_width = (ctx.screen_rect().width() - 54.).clamp(250., 640.);
        let max_height = (ctx.screen_rect().height() - 190.).clamp(145., 480.);
        Window::new(tr("Search entire scan", "Buscar em toda a análise"))
            .id(Id::new("atlas_global_search"))
            .default_pos(pos2(24., 70.))
            .default_width(max_width)
            .max_width(max_width)
            .open(&mut open)
            .show(ctx, |ui| {
                let response = ui.add(TextEdit::singleline(&mut self.input).desired_width(f32::INFINITY)
                    .hint_text(tr("Name, *.mp4 >5GB, age:1y", "Nome, *.mp4 >5GB, age:1y")));
                if self.focus {
                    self.focus = false;
                    response.request_focus();
                }
                if response.changed() {
                    self.task = None;
                    self.matches = None;
                    self.applied.clear();
                    self.clear();
                    self.edit = Instant::now();
                    self.syntax = None;
                    ctx.request_repaint_after(Duration::from_millis(180));
                }
                ui.collapsing(tr("Search syntax", "Sintaxe da busca"), |ui| {
                    ui.label(tr("Terms combine. Use quotes for a phrase, * and ? for wildcards; ext:mp4, size:<=20MiB and age:1y are supported.",
                        "Os termos se combinam. Use aspas para frases e * ou ? como curingas; ext:mp4, size:<=20MiB e age:1y são aceitos."));
                    ui.label(tr("Size uses allocated bytes. GB is 1,000,000,000 B; GiB is 1,073,741,824 B.",
                        "Tamanho usa bytes alocados. GB vale 1.000.000.000 B; GiB vale 1.073.741.824 B."));
                    ui.label(tr("Age is time since modification at scan start: age:1y means at least 365 days; age:<30d means newer than 30 days.",
                        "Idade é o tempo desde a modificação na data inicial da análise: age:1y indica pelo menos 365 dias; age:<30d, menos de 30 dias."));
                    ui.label(reference_label(reference));
                });
                if let Some(error) = &self.syntax {
                    ui.label(error.label());
                }
                let len = self.matches.as_ref().map_or(0, |found| found.rows.len());
                if self.task.is_some() {
                    ui.spinner();
                }
                if let Some(found) = &self.matches {
                    ui.label(format!("{} · {}", group(found.rows.len() as u64), if running {
                        tr("matches so far", "resultados até agora")
                    } else { tr("matches", "resultados") }));
                }
                if len == 0 {
                    if !self.input.trim().is_empty() && self.task.is_none() && self.matches.is_some() {
                        ui.label(tr("No matching items.", "Nenhum item correspondente."));
                    }
                    return;
                }

                let mut pick = None;
                let mods = ctx.input(|i| i.modifiers);
                let direction = if ctx.input_mut(|i| i.consume_key(mods, Key::ArrowDown)) { Some(1) }
                    else if ctx.input_mut(|i| i.consume_key(mods, Key::ArrowUp)) { Some(-1) } else { None };
                if let Some(step) = direction {
                    let row = self.cursor.map_or(0, |v| v.saturating_add_signed(step)).min(len - 1);
                    if mods.ctrl && !mods.shift {
                        self.cursor = Some(row);
                    } else {
                        pick = Some((row, mods));
                    }
                    self.scroll_to = Some(row);
                    ctx.memory_mut(|m| m.surrender_focus(response.id));
                } else if !response.has_focus() && ctx.input_mut(|i| i.consume_key(mods, Key::Space)) {
                    if let Some(row) = self.cursor { pick = Some((row, Modifiers { ctrl: true, ..mods })); }
                }

                let Ok(t) = data.try_read() else { ctx.request_repaint(); return; };
                let mut area = ScrollArea::vertical().id_salt("global_result_rows").max_height(max_height);
                if let Some(row) = self.scroll_to.take() {
                    area = area.vertical_scroll_offset((row as f32 * (23. + ui.spacing().item_spacing.y) - max_height / 2.).max(0.));
                }
                area.show_rows(ui, 23., len, |ui, range| {
                    let m = self.matches.as_ref().expect("results present");
                    for index in range {
                        let k = m.rows[index];
                        let Some(n) = entry(&t, k) else { continue; };
                        let path = path_of(&t, base, k.0).join(&*n.name);
                        let prefix = if self.cursor == Some(index) { "› " } else { "" };
                        let label = format!("{prefix}{}   ·   {}", n.name,
                            size(if n.dir > 0 { n.size } else { n.allocated }));
                        if ui.selectable_label(self.selected.contains(&k), label)
                            .on_hover_text(path.display().to_string()).clicked() {
                            pick = Some((index, mods));
                            ctx.memory_mut(|m| m.surrender_focus(response.id));
                        }
                    }
                });
                if let Some((row, mods)) = pick { self.pick(row, mods); ctx.request_repaint(); }
                ui.separator();
                ui.label(tr("Ctrl toggles · Shift selects a range · arrows and Space work from the results.",
                    "Ctrl alterna · Shift seleciona um intervalo · setas e Espaço funcionam nos resultados."));
                if let Some(k) = self.cursor.and_then(|i| self.matches.as_ref()?.rows.get(i)).copied() {
                    if let Some(n) = entry(&t, k) {
                        ui.add(Label::new(path_of(&t, base, k.0).join(&*n.name).display().to_string()).wrap());
                    }
                }
                if !self.selected.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let message = self.summary.map_or_else(
                            || tr("Calculating…", "Calculando…").to_owned(),
                            |(bytes, files)| format!("{} · {} {}", size(bytes), group(files as u64), tr("unique files", "arquivos únicos")));
                        ui.label(format!("{} · {message}", self.selected.len()));
                        if ui.button(tr("Copy paths", "Copiar caminhos")).clicked() {
                            let paths = self.selected.iter().filter_map(|&k| {
                                let n = entry(&t, k)?;
                                Some(path_of(&t, base, k.0).join(&*n.name).display().to_string())
                            }).collect::<Vec<_>>();
                            ctx.copy_text(paths.join("\n"));
                        }
                        if ui.button(tr("Clear", "Limpar")).clicked() { self.clear(); }
                    });
                    ui.label(tr("Folder totals include scanned descendants. Selection never removes items.",
                        "O total de uma pasta inclui descendentes analisados. A seleção não exclui itens."));
                }
            });
        if !open {
            self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Branch;
    fn file(name: &str, allocated: u64, identity: u64) -> Node {
        Node {
            name: name.into(),
            allocated,
            size: allocated,
            identity,
            modified: EPOCH,
            ..Node::default()
        }
    }

    #[test]
    fn combinations_units_and_age_use_same_reference() {
        let now = EPOCH + 366 * 86400 * SECOND;
        let movie = file("Vídeo de família.MP4", 5_100_000_000, 3);
        assert!(
            Query::parse("\"VÍDEO de família\" *.mp4 ext:MP4 >5GB age:1y")
                .unwrap()
                .matches(&movie, now)
        );
        assert!(!Query::parse("size:>5GiB").unwrap().matches(&movie, now));
        assert!(!Query::parse("age:<30d").unwrap().matches(&movie, now));
        assert!(Query::parse(">=5,1GB").unwrap().matches(&movie, now));
        assert!(Query::parse("age:").is_err());
        assert!(Query::parse("\"incomplete").is_err());
        assert_eq!(reference_label(EPOCH), "1970-01-01 00:00 UTC");
    }

    #[test]
    fn exact_zero_group_and_ancestor_context_are_distinct() {
        let mut t = Tree::default();
        t.branches.resize_with(3, Branch::default);
        t.branches[1].nodes = vec![
            file("unrelated", 20, 1),
            Node {
                dir: 2,
                ..file("folder", 100, 2)
            },
            file("hidden.dat", 7, 3),
        ];
        t.branches[2].parent = Some((1, 1));
        t.branches[2].nodes = vec![file("nested.dat", 100, 5), file("zero.dat", 0, 6)];
        let no = AtomicBool::new(false);
        let q = Query::parse("*.dat").unwrap();
        let m = Matches::build(TreeView::Fixture(&t), &q, EPOCH, &no).unwrap();
        assert_eq!(m.rows, [(1, 2), (2, 0), (2, 1)]);
        assert!(m.related((1, 1)));
        assert!(m.omitted(1, |slot| slot != 2));
        assert!(!m.omitted(2, |slot| slot == 0));
        assert!(Matches::build(TreeView::Fixture(&t), &q, EPOCH, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn final_scan_revision_refreshes_results_without_keyboard_or_pointer_input() {
        let mut t = Tree::default();
        t.branches.resize_with(3, Branch::default);
        t.branches[2].nodes.push(file("final.txt", 10, 8));
        let data = Arc::new(Shared::new(t));
        let mut search = Search {
            open: true,
            input: "*.txt".into(),
            applied: "*.txt".into(),
            revision: Some((1, true)),
            started: Instant::now(),
            matches: Some(Matches {
                rows: Vec::new(),
                related: BTreeSet::new(),
                weighted: BTreeSet::new(),
            }),
            ..Search::default()
        };
        let context = Context::default();
        let _ = context.run(RawInput::default(), |ctx| {
            search.update(ctx, &data, EPOCH, (2, false))
        });
        assert_eq!(search.revision, Some((2, false)));
        let completion = search
            .task
            .as_ref()
            .unwrap()
            .receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(completion.rows, [(2, 0)]);
    }

    #[test]
    fn ctrl_and_shift_selection_keep_expected_entries() {
        let mut search = Search {
            matches: Some(Matches {
                rows: vec![(1, 0), (1, 1), (1, 2), (2, 3)],
                related: BTreeSet::new(),
                weighted: BTreeSet::new(),
            }),
            ..Search::default()
        };
        search.pick(0, Modifiers::NONE);
        search.pick(2, Modifiers::SHIFT);
        assert_eq!(
            search.selected,
            [(1, 0), (1, 1), (1, 2)].into_iter().collect()
        );
        search.pick(1, Modifiers::CTRL);
        search.pick_map((2, 3), Modifiers::CTRL);
        assert_eq!(
            search.selected,
            [(1, 0), (1, 2), (2, 3)].into_iter().collect()
        );
        search.close();
        assert!(search.selected.is_empty() && search.matches.is_none());
    }

    #[test]
    fn selection_counts_neither_descendants_nor_hard_links_twice() {
        let mut tree = Tree::default();
        tree.branches.resize_with(3, Branch::default);
        tree.branches[1].nodes = vec![
            Node {
                dir: 2,
                ..file("folder", 32, 3)
            },
            file("linked", 24, 5),
        ];
        tree.branches[2].nodes = vec![file("child", 24, 5), file("unique", 8, 0)];
        let selected = [(1, 0), (1, 1), (2, 0), (2, 1)].into_iter().collect();
        assert_eq!(
            totals(TreeView::Fixture(&tree), &selected, &AtomicBool::new(false)),
            Some((32, 2))
        );
    }
}
