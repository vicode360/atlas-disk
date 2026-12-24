#![windows_subsystem = "windows"]
mod cache;
mod duplicates;
mod file_ui;
mod history;
mod lang;
mod live;
mod map;
mod removal;
use file_ui::{FileDialog as ItemDialog, Next};
use removal::Target;
mod scan;
mod search;
mod ui;
#[cfg(test)]
mod validation;
use crate::{
    map::{path_of, tint, Action, Layer, Map},
    scan::*,
    ui::*,
};
use eframe::egui::*;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering::Relaxed, mpsc, Arc},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
};
fn animations() -> bool {
    let mut ok = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut ok as *mut i32).cast(),
            0,
        );
    }
    ok != 0
}
fn reveal(path: &Path, file: bool) {
    let mut cmd = std::process::Command::new("explorer.exe");
    if file {
        cmd.arg("/select,");
    }
    let _ = cmd.arg(path).spawn();
}
struct Job {
    drive: Drive,
    stats: Arc<Stats>,
    data: Arc<Shared>,
    worker: Option<mpsc::Receiver<f64>>,
    cached: Option<mpsc::Receiver<Option<cache::Preview>>>,
    preview: Option<cache::Preview>,
    start: Instant,
    reference: i64,
    last: Instant,
    elapsed: f64,
    files: u64,
    bytes: u64,
    dirs: usize,
    map: Map,
    failed: bool,
    details: bool,
    coverage: f32,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stats.cancel.store(true, Relaxed);
        let tree = std::mem::take(&mut self.data);
        std::thread::spawn(move || drop(tree));
    }
}
impl Job {
    fn begin(drive: Drive, previous: Option<identity::Anchor>, cache: cache::Cache) -> Self {
        let stats = Arc::new(Stats::default());
        let data = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        let s = stats.clone();
        let tree = data.clone();
        let path = drive.path.clone();
        let ticket = cache.ticket();
        let cached = ticket.map(|ticket| {
            let (publish, result) = mpsc::channel();
            let cache = cache.clone();
            let path = path.clone();
            let previous = previous.clone();
            std::thread::spawn(move || {
                let _ = publish.send(cache.load(ticket, &path, previous.as_ref()));
            });
            result
        });
        std::thread::spawn(move || {
            let threads = std::thread::available_parallelism()
                .map_or(6, usize::from)
                .min(10);
            if let Some(previous) = previous {
                // A path may now be another volume. A failed guarded refresh
                // leaves an error state; it does not start a fresh scan.
                if !scan_bound(&path, &s, threads, &tree, Some(&previous)) {
                    return;
                }
            } else {
                scan(&path, &s, threads, &tree);
            }
            let _ = tx.send(start.elapsed().as_secs_f64());
            if let Some(ticket) =
                ticket.filter(|_| s.errors.load(Relaxed) == 0 && !s.cancel.load(Relaxed))
            {
                if let Ok(complete) = tree.read() {
                    let _ = cache.save(ticket, &complete, || s.cancel.load(Relaxed));
                }
            }
        });
        Self {
            drive,
            stats,
            data,
            worker: Some(rx),
            cached,
            preview: None,
            start,
            reference: search::reference_time(),
            last: start - Duration::from_secs(1),
            elapsed: 0.,
            files: 0,
            bytes: 0,
            dirs: 0,
            map: Map::default(),
            failed: false,
            details: false,
            coverage: 0.,
        }
    }
    fn details_window(&mut self, ctx: &Context) {
        let mut open = self.details;
        Window::new(tr("Scan details", "Detalhes da análise"))
            .open(&mut open)
            .collapsible(false)
            .default_pos(pos2((ctx.screen_rect().width() - 570.).max(10.) / 2., 42.))
            .default_width(535.)
            .default_height((ctx.screen_rect().height() - 137.).min(410.))
            .min_width(384.)
            .show(ctx, |ui| self.details_body(ui));
        self.details = open && !ctx.input(|i| i.key_pressed(Key::Escape));
    }
    fn details_body(&self, ui: &mut Ui) {
        let c = colors(ui.visuals().dark_mode);
        let errors = self.stats.errors.load(Relaxed);
        let skipped = self.stats.skipped.load(Relaxed);
        let used = self.drive.used;
        ui.add(
            Label::new(RichText::new(self.drive.title.clone()).font(font(16., true))).truncate(),
        )
        .on_hover_text(self.drive.path.display().to_string());
        ui.add_space(5.);
        ui.label(
            RichText::new(format!("{} {}", size(self.bytes), tr("mapped", "mapeados")))
                .font(font(21., true))
                .color(c.blue),
        );
        if used > 0 {
            ui.label(format!(
                "{} {} {}   ·   {} {}",
                percent(self.bytes, used),
                tr("of", "de"),
                size(used),
                size(used.saturating_sub(self.bytes)),
                tr("unmapped", "sem atribuição")
            ));
            ui.label(format!(
                "{} {} {}   ·   {}",
                size(self.drive.capacity.saturating_sub(used)),
                tr("free of", "livres de"),
                size(self.drive.capacity),
                self.drive.fs
            ));
        }
        ui.add_space(7.);
        ui.label(format!(
            "{}    ·    {} {}    ·    {} s",
            files(self.files),
            group(self.dirs as u64),
            tr("folders", "pastas"),
            decimal(&format!("{:.2}", self.elapsed))
        ));
        if skipped > 0 {
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    group(skipped as u64),
                    tr("reparse points skipped", "pontos de reanálise ignorados")
                ))
                .color(c.sub),
            );
        }
        ui.add_space(6.);
        ui.horizontal(|ui| {
            for n in [1, 2, 10, 100, 1000, 10000, 100000, 1000000] {
                let (r, _) = ui.allocate_exact_size(vec2(12., 12.), Sense::hover());
                ui.painter().rect_filled(r, 1., tint(n, c.dark).0);
            }
            ui.label(
                RichText::new(tr(
                    "Darker blue = more files",
                    "Azul mais escuro = mais arquivos",
                ))
                .color(c.sub),
            );
        });
        ui.label(
            RichText::new(tr(
                "Click to expand or collapse. Scroll to zoom. Right-click for options.",
                "Clique para expandir ou recolher. Role para ampliar. Botão direito para opções.",
            ))
            .color(c.sub),
        );
        if errors == 0 {
            return;
        }
        ui.add_space(5.);
        ui.separator();
        let items = self.stats.issues.lock().unwrap().clone();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if errors > ISSUE_LIMIT {
                    format!(
                        "{} {ISSUE_LIMIT} {} {errors}",
                        tr("First", "Primeiras"),
                        tr("of", "de")
                    )
                } else if errors == 1 {
                    tr("1 read error", "1 falha de leitura").into()
                } else {
                    format!("{errors} {}", tr("read errors", "falhas de leitura"))
                })
                .font(font(15., true)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let id = ui.id().with("copied");
                let now = ui.input(|i| i.time);
                let copied = ui
                    .data(|m| m.get_temp::<f64>(id))
                    .is_some_and(|v| now - v < 1.4);
                if ui
                    .button(if copied {
                        tr("Copied", "Lista copiada")
                    } else {
                        tr("Copy list", "Copiar lista")
                    })
                    .clicked()
                {
                    ui.ctx().copy_text(
                        items
                            .iter()
                            .map(|(p, e)| format!("{} — {}", p.display(), lang::reason(e)))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                    ui.data_mut(|m| m.insert_temp(id, now));
                    ui.ctx().request_repaint_after(Duration::from_millis(1450));
                }
            });
        });
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, 46., items.len(), |ui, range| {
                for i in range {
                    let (path, reason) = &items[i];
                    let name = path.display().to_string();
                    let reason = lang::reason(reason);
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::click());
                    if resp.hovered() || resp.has_focus() {
                        ui.painter().rect_filled(r, 4., c.paper);
                    }
                    if resp.clicked() {
                        ui.ctx().copy_text(name.clone());
                    }
                    fit(
                        ui.painter(),
                        rect(r.left() + 5., r.top(), r.width() - 10., 22.),
                        &name,
                        14.,
                        true,
                        c.ink,
                        false,
                    );
                    fit(
                        ui.painter(),
                        rect(r.left() + 5., r.top() + 21., r.width() - 10., 21.),
                        reason,
                        13.,
                        false,
                        c.sub,
                        false,
                    );
                    resp.on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{name}\n{reason}\n{}",
                            tr("Click to copy path", "Clique para copiar o caminho")
                        ));
                }
            });
    }
    fn sync(&mut self) {
        if let Ok(t) = self.data.try_read() {
            self.files = t.files;
            self.bytes = t.size;
            self.dirs = t.dirs;
            if self.dirs > 0 {
                self.preview = None;
                self.cached = None;
                self.map.snapshot(&t);
            }
            self.last = Instant::now();
        }
    }
    fn update(&mut self, ctx: &Context) {
        if self.stats.cancel.load(Relaxed) {
            self.preview = None;
            self.cached = None;
        }
        if let Some(rx) = &self.cached {
            match rx.try_recv() {
                Ok(Some(mut preview))
                    if self.dirs == 0
                        && self.worker.is_some()
                        && !self.stats.cancel.load(Relaxed) =>
                {
                    preview.map.relabel();
                    self.preview = Some(preview);
                    self.cached = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                _ => self.cached = None,
            }
        }
        if let Some(rx) = &self.worker {
            // Keep the clicked target still between mouse down and mouse up.
            if self.bytes > 0
                && ctx.input(|i| i.pointer.any_down() && !i.pointer.is_decidedly_dragging())
            {
                ctx.request_repaint_after(Duration::from_millis(70));
                return;
            }
            match rx.try_recv() {
                Ok(t) => {
                    self.worker = None;
                    self.preview = None;
                    self.cached = None;
                    self.elapsed = t;
                    self.sync();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.preview = None;
                    self.cached = None;
                    self.failed = true;
                    self.sync();
                }
                _ => {
                    self.elapsed = self.start.elapsed().as_secs_f64();
                    if self.last.elapsed().as_millis() > 105 || self.bytes == 0 {
                        self.sync();
                    }
                    ctx.request_repaint_after(Duration::from_millis(45));
                }
            }
        }
    }
}
#[derive(Default)]
struct Listing {
    dir: usize,
    query: String,
    order: Vec<usize>,
    cached: String,
    rev: usize,
    entries: Vec<Node>,
    parent: Option<usize>,
    path: PathBuf,
    focus: bool,
}
impl Listing {
    fn show(&mut self, ctx: &Context, job: &mut Job, menu: &mut Option<ItemDialog>) -> bool {
        let c = colors(ctx.style().visuals.dark_mode);
        let mut showing = true;
        let mut dest = None;
        let mut act = None;
        let d = self.dir;
        // A stable read-only snapshot keeps sorting and rendering off the scanner lock.
        let mut changed = false;
        if self.rev != job.dirs || self.path.as_os_str().is_empty() {
            if let Ok(t) = job.data.try_read() {
                let Some(branch) = t.branches.get(d) else {
                    return job.worker.is_some();
                };
                self.path = path_of(&t, &job.drive.path, d);
                self.parent = branch.parent.map(|p| p.0);
                if self.entries.len() != branch.nodes.len() {
                    self.entries.clone_from(&branch.nodes);
                    changed = true;
                } else {
                    for (old, n) in self.entries.iter_mut().zip(&branch.nodes) {
                        if old.size != n.size || old.files != n.files {
                            changed = true;
                            old.size = n.size;
                            old.files = n.files;
                        }
                    }
                }
                self.rev = job.dirs;
            } else {
                ctx.request_repaint_after(Duration::from_millis(35));
            }
        }
        let path = &self.path;
        let list = &self.entries;
        Window::new(tr("Files", "Conteúdo"))
            .id(Id::new("items"))
            .open(&mut showing)
            .collapsible(false)
            .default_pos(pos2((ctx.screen_rect().width() - 550.).max(10.) / 2., 42.))
            .default_width(490.)
            .default_height((ctx.screen_rect().height() - 137.).min(420.))
            .min_width(340.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(up) = self.parent {
                        if ui.button(tr("Up", "Pasta acima")).clicked() {
                            dest = Some(up);
                        }
                    }
                    ui.add(
                        Label::new(RichText::new(path.display().to_string()).font(font(15., true)))
                            .truncate(),
                    )
                    .on_hover_text(path.display().to_string());
                });
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if ui.button(tr("Open in Explorer", "Explorador")).clicked() {
                        reveal(path, false);
                    }
                    if ui.button(tr("Copy path", "Copiar caminho")).clicked() {
                        ctx.copy_text(path.display().to_string());
                    }
                });
                ui.add_space(4.);
                let search = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .margin(Margin::symmetric(10, 7))
                        .background_color(c.paper)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr(
                            "Filter by name   ·   Ctrl+F",
                            "Filtrar nesta pasta   ·   Ctrl+F",
                        )),
                );
                border(
                    ui.painter(),
                    search.rect,
                    5,
                    if self.focus || search.has_focus() {
                        c.blue
                    } else {
                        c.line
                    },
                );
                if self.focus {
                    search.request_focus();
                    self.focus = false;
                }
                ui.add_space(5.);
                if changed || self.query != self.cached {
                    self.cached = self.query.clone();

                    let q = self.query.to_lowercase();
                    self.order = (0..list.len())
                        .filter(|&i| q.is_empty() || list[i].name.to_lowercase().contains(&q))
                        .collect();
                    self.order
                        .sort_unstable_by_key(|&i| std::cmp::Reverse(list[i].size));
                }
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        group(self.order.len() as u64),
                        if self.order.len() == 1 {
                            tr("item", "item")
                        } else {
                            tr("items", "itens")
                        }
                    ))
                    .color(c.sub),
                );
                if self.order.is_empty() {
                    if self.query.is_empty() {
                        ui.label(tr("No items.", "Nenhum item disponível."));
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(tr("No matches.", "Nenhum nome corresponde ao filtro."));
                            if ui.link(tr("Clear filter", "Limpar filtro")).clicked() {
                                self.query.clear();
                            }
                        });
                    }
                }
                ScrollArea::vertical()
                    .id_salt((d, &self.cached))
                    .auto_shrink([false, false])
                    .show_rows(ui, 29., self.order.len(), |ui, range| {
                        for j in range {
                            let slot = self.order[j];
                            let n = &list[slot];
                            let (r, rs) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 29.),
                                Sense::click(),
                            );
                            if rs.hovered() || rs.has_focus() {
                                ui.painter().rect_filled(r, 4., c.hover);
                            }
                            if rs.secondary_clicked() {
                                *menu = Some(ItemDialog::menu(
                                    Target::from_entry(path, n, &job.data),
                                    n.dir,
                                    ctx,
                                ));
                            }
                            if rs.clicked() {
                                if n.dir > 0 {
                                    dest = Some(n.dir);
                                } else {
                                    act = Some(path.join(&*n.name));
                                }
                            }
                            if n.dir > 0 {
                                icon(
                                    ui.painter(),
                                    Rect::from_center_size(
                                        r.left_center() + vec2(12., 0.),
                                        Vec2::splat(16.),
                                    ),
                                    "folder",
                                    c.blue,
                                );
                            }
                            fit(
                                ui.painter(),
                                rect(r.left() + 28., r.top(), r.width() - 125., 29.),
                                &n.name,
                                14.,
                                false,
                                c.ink,
                                false,
                            );
                            label(
                                ui.painter(),
                                r.right_center() - vec2(5., 0.),
                                Align2::RIGHT_CENTER,
                                size(n.size),
                                14.,
                                true,
                                c.sub,
                            );
                            rs.on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!("{}\n{} bytes", n.name, group(n.size)));
                        }
                    });
            });
        if let Some(file) = act {
            reveal(&file, true);
        }
        if let Some(dir) = dest {
            *self = Self {
                dir,
                ..Default::default()
            };
        }
        showing && !ctx.input(|i| i.key_pressed(Key::Escape))
    }
}
struct Atlas {
    job: Option<Job>,
    picking: bool,
    drives: Vec<Drive>,
    list: Option<Listing>,
    search: search::Search,
    cache: cache::Cache,
    history: history::History,
    duplicates: duplicates::Duplicates,
    cache_panel: bool,
    map_panel: bool,
    live: Option<live::Session>,
    live_manual_stale: bool,
    cache_message: Option<&'static str>,
    action: Option<ItemDialog>,
    notice: Option<(&'static str, Instant)>,
    motion: bool,
}
impl Atlas {
    fn new(ctx: &Context) -> Self {
        lang::load();
        fonts(ctx);
        let motion = animations();
        if !motion {
            ctx.style_mut(|s| s.animation_time = 0.);
        }
        Self {
            job: None,
            picking: true,
            drives: drives(),
            list: None,
            search: search::Search::default(),
            cache: cache::Cache::new(),
            history: history::History::default(),
            duplicates: duplicates::Duplicates::default(),
            cache_panel: false,
            map_panel: false,
            live: None,
            live_manual_stale: false,
            cache_message: None,
            action: None,
            notice: None,
            motion,
        }
    }
    fn start(&mut self, d: Drive, ctx: &Context, previous: Option<identity::Anchor>) {
        self.live = None;
        self.duplicates.discard();
        self.live_manual_stale = false;
        if self.job.is_none() {
            let monitor = ctx.input(|i| i.viewport().monitor_size.unwrap_or(vec2(1400., 900.)));
            let size = (monitor * 0.86)
                .min(vec2(1380., 900.))
                .max(vec2(740., 490.));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            if let Some(old) = ctx.input(|i| i.viewport().outer_rect) {
                let shift = (size - old.size()) / 2.;
                let mut next = old.min - shift;
                if old.min.x >= 0.
                    && old.min.x < monitor.x
                    && old.min.y >= 0.
                    && old.min.y < monitor.y
                {
                    next.x = next.x.clamp(0., (monitor.x - size.x - 12.).max(0.));
                    next.y = next.y.clamp(0., (monitor.y - size.y - 65.).max(0.));
                }
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(next));
            }
        }
        let drive = if d.path.parent().is_none() {
            drives().into_iter().find(|v| v.path == d.path).unwrap_or(d)
        } else {
            d
        };
        let mut next = Job::begin(drive, previous, self.cache.clone());
        if let Some(prev) = &self.job {
            if prev.drive.path == next.drive.path {
                if let Ok(tree) = prev.data.read() {
                    next.map.reconnect_view(&prev.map, &tree, self.motion);
                }
            }
        }
        self.job = Some(next);
        self.list = None;
        self.search.close();
        self.picking = false;
        ctx.request_repaint();
    }
    fn folder(&self, path: PathBuf) -> Drive {
        if let Some(d) = self.drives.iter().find(|v| v.path == path) {
            return d.clone();
        }
        Drive {
            title: path.display().to_string(),
            path,
            ..Default::default()
        }
    }
    fn change_theme(ctx: &Context, dark: bool) {
        apply_theme(ctx, dark);
        if let Some(p) = settings_path() {
            if let Some(parent) = p.parent() {
                if std::fs::create_dir_all(parent).is_ok() {
                    let _ = std::fs::write(p, if dark { "dark" } else { "light" });
                }
            }
        }
        ctx.request_repaint();
    }
    fn workspace(&mut self, ui: &mut Ui, ctx: &Context, start: &mut Option<Drive>) {
        let c = colors(ui.visuals().dark_mode);
        let w = ui.max_rect().width();
        let p = ui.painter().clone();
        if !self.picking {
            p.rect_filled(rect(0., 0., w, 55.), 0, c.panel);
            p.line_segment([pos2(0., 55.), pos2(w, 55.)], Stroke::new(1.0_f32, c.line));
        }
        let right = if self.picking { w - 16. } else { w - 146. };
        let top = if self.picking { 12. } else { 9. };
        if switch_theme(ui, rect(right - 36., top, 36., 36.), c.dark) {
            Self::change_theme(ctx, !c.dark);
        }
        if tool(
            ui,
            rect(right - 77., top, 38., 36.),
            "language",
            tr("Switch to Portuguese", "Mudar para inglês"),
        ) {
            lang::toggle();
            self.drives = drives();
            if let Some(job) = self.job.as_mut() {
                job.map.relabel();
                if let Some(preview) = &mut job.preview {
                    preview.map.relabel();
                }
                if let Some(d) = self.drives.iter().find(|d| d.path == job.drive.path) {
                    job.drive.title.clone_from(&d.title);
                }
            }
            self.notice = None;
            ctx.request_repaint();
        }
        if self.action.is_none()
            && tool(
                ui,
                rect(
                    right - if self.picking { 119. } else { 255. },
                    top,
                    36.,
                    36.,
                ),
                "drive",
                tr("Local cache settings", "Configurações do cache local"),
            )
        {
            self.cache_panel = !self.cache_panel;
        }
        if !self.picking
            && self.action.is_none()
            && tool(
                ui,
                rect(right - 297., top, 36., 36.),
                "info",
                tr("Map layers and live updates", "Camadas e mapa ao vivo"),
            )
        {
            self.map_panel = !self.map_panel;
        }
        let mut select = false;

        if self.picking {
            if let Some(result) = chooser(ui, &self.drives, self.job.is_some()) {
                match result {
                    Some(Pick::Disk(v)) => *start = Some(v),
                    Some(Pick::Folder) => {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            *start = Some(self.folder(p));
                        }
                    }
                    None => self.picking = false,
                }
            }
            return;
        }
        let Some(j) = &mut self.job else { return };
        let stale = self.live_manual_stale
            || self
                .live
                .as_ref()
                .is_some_and(|w| w.status != live::Status::Watching);
        let shortcut = self.action.is_none()
            && !stale
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F));
        if shortcut {
            self.search.close();
            if let Some(panel) = self.list.as_mut() {
                panel.focus = true;
            } else {
                select = true;
            }
            j.details = false;
        }
        let active = j.worker.is_some();
        let stopped = j.stats.cancel.load(Relaxed);
        let h = ui.max_rect().height();
        let x = w - 14.;
        icon(&p, rect(16., 16., 22., 22.), "brand", c.blue);
        label(
            &p,
            pos2(47., 25.5),
            Align2::LEFT_CENTER,
            "Atlas",
            19.,
            true,
            c.ink,
        );
        p.line_segment(
            [pos2(111., 16.), pos2(111., 38.)],
            Stroke::new(1.0_f32, c.line),
        );
        let name = if j.drive.capacity == 0 {
            j.drive
                .path
                .file_name()
                .and_then(|x| x.to_str())
                .unwrap_or(&j.drive.title)
        } else {
            &j.drive.title
        };
        let text = font(15., true);
        let width = p
            .layout_no_wrap(name.to_owned(), text, c.ink)
            .size()
            .x
            .min(w - 655.);
        let title = rect(128., 8., width + 1., 36.);
        fit(&p, title, name, 15., true, c.ink, false);
        let sz = label(
            &p,
            pos2(title.right() + 12., 26.),
            Align2::LEFT_CENTER,
            size(j.bytes),
            14.,
            false,
            c.sub,
        );
        let title_hit = ui
            .interact(
                title.union(sz).expand2(vec2(6., 2.)),
                Id::new("root_info"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if title_hit.hovered() || title_hit.has_focus() {
            p.rect_filled(title.union(sz).expand2(vec2(6., 2.)), 7., c.raised);
            fit(&p, title, name, 15., true, c.blue, false);
            label(
                &p,
                pos2(title.right() + 12., 26.),
                Align2::LEFT_CENTER,
                size(j.bytes),
                14.,
                false,
                c.sub,
            );
        }
        if title_hit.clicked() {
            j.details = true;
            self.list = None;
        }
        title_hit.on_hover_text(format!(
            "{}\n{}",
            j.drive.path.display(),
            tr("Scan details", "Detalhes da análise")
        ));
        if button(
            ui,
            rect(x - 122., 10., 122., 34.),
            "drive",
            tr("New scan", "Nova análise"),
            true,
        ) {
            self.picking = true;
            j.details = false;
            self.search.close();
            self.list = None;
            self.drives = drives();
        }
        let glyph = if active { "stop" } else { "refresh" };
        let tip = if active {
            tr("Stop scan", "Parar análise")
        } else {
            tr("Rescan   ·   F5", "Atualizar   ·   F5")
        };
        if tool(ui, rect(right - 128., 9., 36., 36.), glyph, tip)
            || (!active && self.action.is_none() && ctx.input(|i| i.key_pressed(Key::F5)))
        {
            if active {
                j.stats.cancel.store(true, Relaxed);
            } else if let Some(watch) = self
                .live
                .as_mut()
                .filter(|w| w.status != live::Status::Unavailable)
            {
                watch.request_full();
                ctx.request_repaint();
            } else {
                *start = Some(j.drive.clone());
            }
        }
        if tool(
            ui,
            rect(right - 169., 9., 36., 36.),
            "list",
            tr("Files   ·   Ctrl+F", "Conteúdo   ·   Ctrl+F"),
        ) {
            select = true;
        }
        if self.action.is_none()
            && !stale
            && j.preview.is_none()
            && tool(
                ui,
                rect(right - 213., 9., 38., 36.),
                "search",
                tr("Global search · Ctrl+K", "Busca global · Ctrl+K"),
            )
        {
            self.search.open();
            ctx.request_repaint();
        }
        p.line_segment(
            [pos2(right - 85., 17.), pos2(right - 85., 37.)],
            Stroke::new(1.0_f32, c.line),
        );
        let r = rect(8., 55., w - 16., h - 91.);
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
            ui.set_clip_rect(r);
            if let Some(preview) = &mut j.preview {
                ui.disable();
                preview.map.draw(ui, r, preview.bytes, false, false, None);
            } else {
                if stale {
                    ui.disable();
                }
                j.map.reference = j.reference;
                j.map.draw(
                    ui,
                    r,
                    j.bytes,
                    active,
                    self.motion,
                    self.search.open.then_some(&self.search),
                );
            }
        });
        border(&p, r, 0, c.line);
        if let Some(preview) = &j.preview {
            let banner = rect(
                r.left() + 9.,
                r.top() + 9.,
                (r.width() - 18.).min(485.),
                32.,
            );
            p.rect_filled(banner, 8., c.panel);
            border(&p, banner, 8, c.line);
            p.circle_filled(pos2(banner.left() + 13., banner.center().y), 3.5, c.blue);
            fit(
                &p,
                Rect::from_min_max(banner.min + vec2(24., 0.), banner.max - vec2(8., 0.)),
                &format!(
                    "{} · {}",
                    tr(
                        "Read-only cached map; refreshing",
                        "Mapa do cache, só leitura; atualizando"
                    ),
                    search::reference_label(preview.saved)
                ),
                12.5,
                true,
                c.ink,
                false,
            );
        }
        if self.live.is_some() || self.live_manual_stale {
            let note = self.live.as_ref().map_or(
                tr(
                    "Map may be outdated. Press F5 to refresh.",
                    "O mapa pode estar desatualizado. Use F5.",
                ),
                |w| w.status.label(),
            );
            let status = Rect::from_min_size(
                pos2(r.left() + 9., r.bottom() - 38.),
                vec2((r.width() - 18.).min(500.), 30.),
            );
            p.rect_filled(status, 8., c.panel);
            border(&p, status, 8, c.line);
            let dot_col = if self.live_manual_stale {
                if c.dark {
                    rgb(245, 158, 11)
                } else {
                    rgb(217, 119, 6)
                }
            } else {
                c.blue
            };
            p.circle_filled(pos2(status.left() + 13., status.center().y), 3.5, dot_col);
            fit(
                &p,
                Rect::from_min_max(status.min + vec2(24., 0.), status.max - vec2(8., 0.)),
                note,
                12.5,
                true,
                c.ink,
                false,
            );
        }
        // Floating zoom pill inside map viewport with one-click animated reset.
        if j.map.zoom > 1.02 && self.action.is_none() && j.preview.is_none() && !self.search.open {
            let zoom_txt = format!("{:.0}% · {}", j.map.zoom * 100., tr("Reset", "Ajustar"));
            let zw = p
                .layout_no_wrap(zoom_txt.clone(), font(12.5, true), c.ink)
                .size()
                .x
                + 22.;
            let pill =
                Rect::from_min_size(pos2(r.right() - zw - 10., r.bottom() - 38.), vec2(zw, 30.));
            let resp = ui
                .interact(pill, Id::new("zoom_reset_pill"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let zhot = resp.hovered() || resp.has_focus();
            p.rect_filled(pill, 8., if zhot { c.hover } else { c.panel });
            border(&p, pill, 8, if zhot { c.blue } else { c.line });
            label(
                &p,
                pill.center(),
                Align2::CENTER_CENTER,
                zoom_txt,
                12.5,
                true,
                if zhot { c.blue } else { c.ink },
            );
            if resp.clicked() {
                j.map.reset_view();
                ctx.request_repaint();
            }
        }
        let y = h - 18.;
        let used = j.drive.used;
        let state = if j.failed {
            tr("Error", "Erro")
        } else if stopped {
            tr("Stopped", "Interrompida")
        } else if active {
            tr("Scanning", "Analisando")
        } else {
            tr("Done", "Concluída")
        };
        let state_color = if stopped || j.failed {
            c.danger
        } else if active {
            c.blue
        } else if c.dark {
            rgb(52, 211, 153)
        } else {
            rgb(5, 150, 105)
        };
        if active && self.motion {
            let phase = (ctx.input(|i| i.time) * 1.35).fract() as f32;
            let ring_r = 3.6 + phase * 6.8;
            let ring_a = ((1. - phase) * 120.) as u8;
            p.circle_stroke(
                pos2(19., y),
                ring_r,
                Stroke::new(
                    1.4_f32,
                    Color32::from_rgba_unmultiplied(c.blue.r(), c.blue.g(), c.blue.b(), ring_a),
                ),
            );
            ctx.request_repaint();
        }
        p.circle_filled(pos2(19., y), 3.6, state_color);
        let mut end = label(
            &p,
            pos2(31., y - 1.),
            Align2::LEFT_CENTER,
            state,
            13.,
            true,
            c.sub,
        )
        .right();
        if used > 0 {
            let target = (j.bytes as f64 / used as f64).min(1.) as f32;
            if self.motion && (target - j.coverage).abs() > 0.003 {
                let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.06);
                j.coverage += (target - j.coverage) * (1. - (-dt * 22.).exp());
                ctx.request_repaint();
            } else {
                j.coverage = target;
            }
            if active {
                let rail = rect(end + 12., y - 3., 104., 6.);
                p.rect_filled(rail, 3., c.line);
                if j.coverage > 0. {
                    p.rect_filled(
                        Rect::from_min_size(rail.min, vec2(rail.width() * j.coverage, 6.)),
                        3.,
                        c.blue,
                    );
                }
                end = rail.right();
            }
            end = label(
                &p,
                pos2(end + 12., y - 1.),
                Align2::LEFT_CENTER,
                format!("{} {}", percent(j.bytes, used), tr("mapped", "mapeados")),
                13.,
                false,
                c.sub,
            )
            .right();
        }
        let summary = ui
            .interact(
                rect(9., h - 33., end, 30.),
                Id::new("coverage"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if summary.clicked() {
            j.details = true;
            self.list = None;
        }
        summary.on_hover_text(if used > 0 {
            format!(
                "{} {} {} {}",
                size(j.bytes),
                tr("of", "de"),
                size(used),
                tr("used space mapped", "de espaço usado mapeados")
            )
        } else {
            files(j.files)
        });
        let errors = j.stats.errors.load(Relaxed);
        let mut edge = w - 50.;
        let mut details = tool(
            ui,
            rect(w - 42., y - 16., 32., 32.),
            "info",
            tr("Scan details and controls", "Detalhes e controles"),
        );
        if errors > 0 {
            let count = group(errors as u64);
            let width = 31.
                + p.layout_no_wrap(count.clone(), font(13., true), c.sub)
                    .size()
                    .x;
            let hit = rect(edge - width, y - 15., width, 30.);
            let res = ui
                .interact(hit, Id::new("read_issues"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let warn = if c.dark {
                rgb(245, 158, 11)
            } else {
                rgb(180, 83, 9)
            };
            if res.hovered() || res.has_focus() {
                p.rect_filled(hit, 5., c.raised);
            }
            icon(&p, rect(hit.left() + 4., y - 8., 16., 16.), "warning", warn);
            label(
                &p,
                pos2(hit.right() - 5., y - 1.),
                Align2::RIGHT_CENTER,
                count,
                13.,
                true,
                warn,
            );
            details |= res.clicked();
            res.on_hover_text(tr("Read errors", "Falhas de leitura"));
            edge = hit.left() - 6.;
        }
        if details {
            j.details = true;
            self.list = None;
        }
        let mut context = String::new();
        if let Some((d, slot)) = j.map.hover {
            if let Ok(t) = j.data.try_read() {
                if let Some(n) = t.branches.get(d).and_then(|v| v.nodes.get(slot)) {
                    context = path_of(&t, &j.drive.path, d)
                        .join(&*n.name)
                        .display()
                        .to_string();
                }
            }
        }
        if context.is_empty() && j.map.zoom > 1.01 {
            context = format!(
                "{:.0}%   ·   {}",
                j.map.zoom * 100.,
                tr("Esc to fit", "Esc para ajustar")
            );
        }
        if !context.is_empty() {
            fit(
                &p,
                rect(end + 22., y - 14., edge - end - 38., 28.),
                &context,
                13.,
                false,
                c.sub,
                false,
            );
        }
        if select && !stale {
            self.search.close();
            j.details = false;
            self.list = Some(Listing {
                dir: ROOT,
                focus: true,
                ..Default::default()
            });
        }
        if let Some(action) = j.map.hit.take().filter(|_| !stale && j.preview.is_none()) {
            match action {
                Action::Pick(d, slot, modifiers) => {
                    self.search.pick_map((d, slot), modifiers);
                    ctx.request_repaint();
                }
                Action::Menu(d, slot) => {
                    let t = j.data.read().unwrap();
                    if let Some(n) = t.branches.get(d).and_then(|b| b.nodes.get(slot)) {
                        let parent = path_of(&t, &j.drive.path, d);
                        self.action = Some(ItemDialog::menu(
                            Target::from_entry(&parent, n, &j.data),
                            n.dir,
                            ctx,
                        ));
                    }
                }
                Action::List(d) => {
                    j.details = false;
                    self.list = Some(Listing {
                        dir: d,
                        ..Default::default()
                    })
                }
                Action::File(d, i) => {
                    let t = j.data.read().unwrap();
                    reveal(
                        &path_of(&t, &j.drive.path, d).join(&*t.branches[d].nodes[i].name),
                        true,
                    );
                }
                Action::Toggle(d, on) => {
                    ctx.request_repaint();
                    let t = j.data.read().unwrap();
                    let mut ancestor = d;
                    while let Some((above, _)) = t.branches[ancestor].parent {
                        if above != ROOT {
                            j.map.open.insert(above, true);
                        }
                        ancestor = above;
                    }
                    j.map.toggle(d, on, self.motion);
                    j.map.snapshot(&t);
                }
            }
        }
    }
    fn cache_controls(&mut self, ctx: &Context) {
        if !self.cache_panel {
            return;
        }
        Window::new(tr("Local scan cache", "Cache local da análise"))
            .id(Id::new("atlas_cache_controls"))
            .open(&mut self.cache_panel)
            .default_width(340.)
            .show(ctx, |ui| {
                let mut enabled = self.cache.ticket().is_some();
                if ui.checkbox(&mut enabled, tr("Keep a local preview of the most recent scan", "Guardar uma prévia local da última análise")).changed() {
                    self.cache_message = if self.cache.set_enabled(enabled).is_ok() {
                        Some(tr("Changes apply to the next scan.", "A mudança vale na próxima análise."))
                    } else { Some(tr("Could not update the cache. Check the local NTFS folder and close any other Atlas window.", "Não foi possível alterar o cache. Confira a pasta NTFS local e feche outras janelas do Atlas.")) };
                    if !enabled { if let Some(j) = &mut self.job { j.preview = None; j.cached = None; } }
                }
                ui.label(tr("Off by default. Stores file names, sizes and NTFS location identifiers locally in plaintext. Only one Atlas process can use it. Turning it off also clears snapshots.",
                    "Desativado por padrão. Guarda nomes, tamanhos e identificadores da origem em texto simples. Só um processo do Atlas pode usá-lo. Desativar também apaga as prévias."));
                if ui.button(tr("Clear cached scan", "Apagar análise do cache")).clicked() {
                    self.cache_message = Some(if self.cache.clear().is_ok() {
                        tr("Cache cleared.", "Cache apagado.")
                    } else { tr("Could not clear the cache.", "Não foi possível apagar o cache.") });
                    if let Some(j) = &mut self.job { j.preview = None; j.cached = None; }
                }
                if let Some(msg) = self.cache_message { ui.label(msg); }
                if ui.button(tr("Storage history","Histórico de uso")).clicked() { self.history.open=true; }
            });
    }
    fn map_controls(&mut self, ctx: &Context) {
        let Some(job) = &mut self.job else {
            return;
        };
        if !self.map_panel || self.picking {
            return;
        }
        let history = &mut self.history;
        let duplicates = &mut self.duplicates;
        Window::new(tr("Map layers and live updates", "Camadas e mapa ao vivo"))
            .id(Id::new("atlas_layers_live")).open(&mut self.map_panel)
            .default_width(345.).show(ctx, |ui| {
                ComboBox::from_id_salt("atlas_palette").selected_text(job.map.layer.label())
                    .show_ui(ui, |ui| for layer in Layer::ALL {
                        ui.selectable_value(&mut job.map.layer, layer, layer.label());
                    });
                job.map.layer.legend(ui);
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr("Storage history","Histórico de uso")).clicked() { history.open=true; }
                    if ui.button(tr("Duplicate review","Revisão de duplicatas")).clicked() { duplicates.open=true; }
                });
                if job.map.layer == Layer::Age {
                    ui.label(tr("Age uses last modification relative to the analysis.", "Idade usa a última modificação em relação à análise."));
                }
                ui.separator();
                let mut enabled = self.live.is_some();
                let supported = enabled || job.worker.is_none() && live::current_anchor(&job.drive.path, &job.data).is_some();
                if ui.add_enabled(supported, Checkbox::new(&mut enabled,
                    tr("Watch this location", "Acompanhar esta origem"))).changed() {
                    if enabled {
                        if let Some(anchor) = live::current_anchor(&job.drive.path, &job.data) {
                            self.live_manual_stale = false;
                            self.live = Some(live::Session::start(job.drive.path.clone(), anchor, ctx));
                            self.action = None;
                            self.list = None;
                            self.search.close();
                        }
                    } else {
                        // A paused watcher is not evidence that the map is current.
                        self.live_manual_stale = self.live.take().is_some();
                        self.action = None;
                        self.list = None;
                        self.search.close();
                    }
                }
                if let Some(watch) = &self.live { ui.label(watch.status.label()); }
                ui.label(tr("Optional, for this fixed local NTFS location only. F5 always requests a fresh read.",
                    "Opcional, só para esta origem NTFS local fixa. F5 sempre solicita nova leitura."));
            });
    }
    fn retire_preview(&self) {
        let cache = self.cache.clone();
        if let Some(ticket) = cache.ticket() {
            std::thread::spawn(move || cache.expire(ticket));
        }
    }

    fn after_removal(&mut self, used: Option<u64>) {
        self.duplicates.discard();
        self.search.close();
        self.retire_preview();
        if let Some(job) = self.job.as_mut() {
            if let Some(used) = used.filter(|_| job.drive.path.parent().is_none()) {
                job.drive.used = used;
                if let Some(d) = self.drives.iter_mut().find(|d| d.path == job.drive.path) {
                    d.used = used;
                }
            }
            if let Ok(tree) = job.data.read() {
                job.map.after_removal(&tree);
                if let Some(ls) = &mut self.list {
                    if ls.dir != ROOT
                        && tree.branches.get(ls.dir).is_none_or(|b| b.parent.is_none())
                    {
                        self.list = None;
                    } else {
                        ls.entries.clear();
                        ls.order.clear();
                        ls.rev = usize::MAX;
                    }
                }
            }
            job.sync();
        }
    }
    fn live_update(&mut self, ctx: &Context) {
        let (Some(job), Some(watch)) = (&mut self.job, &mut self.live) else {
            return;
        };
        watch.collect();
        if watch.status != live::Status::Watching {
            self.duplicates.discard();
            self.list = None;
            self.search.close();
            if self
                .action
                .as_ref()
                .is_some_and(|a| !matches!(a, ItemDialog::Working(..) | ItemDialog::Error(..)))
            {
                self.action = None;
            }
        }
        if !self.picking && self.action.is_none() && job.worker.is_none() {
            if let Some((tree, stats)) = watch.update(&job.data, ctx) {
                self.duplicates.discard();
                let mut map = Map::default();
                if let Ok(old) = job.data.read() {
                    map.reconnect_view(&job.map, &old, self.motion);
                }
                job.map = map;
                job.data = Arc::new(Shared::new(tree));
                job.stats = stats;
                job.reference = search::reference_time();
                job.sync();
                self.list = None;
                self.search.close();
                ctx.request_repaint();
            }
        }
    }
    fn render(&mut self, ctx: &Context) {
        let c = colors(ctx.style().visuals.dark_mode);
        let mut start = None;
        let mut previous = None;
        self.live_update(ctx);
        if !self.live_manual_stale
            && self
                .live
                .as_ref()
                .is_none_or(|w| w.status == live::Status::Watching)
            && self.action.is_none()
            && !self.picking
            && self.job.is_some()
        {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::K)) {
                self.search.open();
            }
            if self.search.open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.search.close();
            }
        }
        let escape =
            self.action.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(j) = &mut self.job {
            j.update(ctx);
            self.search.update(
                ctx,
                &j.data,
                j.reference,
                (j.dirs, j.worker.is_some() && !j.stats.cancel.load(Relaxed)),
            );
        }
        if self.action.is_none() {
            if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
            {
                if p.is_dir() {
                    start = Some(self.folder(p))
                }
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(c.paper))
            .show(ctx, |ui| self.workspace(ui, ctx, &mut start));
        if let Some(j) = &mut self.job {
            if j.details && !self.picking && !self.search.open {
                j.details_window(ctx);
            }
        }
        if self.search.open && !self.picking {
            if let Some(j) = &self.job {
                self.search.show(
                    ctx,
                    &j.data,
                    &j.drive.path,
                    j.reference,
                    j.worker.is_some() || j.stats.cancel.load(Relaxed),
                );
            }
        } else if let (Some(ls), Some(job)) = (&mut self.list, &mut self.job) {
            if !ls.show(ctx, job, &mut self.action) {
                self.list = None;
            }
        }
        let allow_removal = !self.live_manual_stale
            && self.live.is_none()
            && self.job.as_ref().is_some_and(|j| {
                j.preview.is_none()
                    && j.worker.is_none()
                    && !j.failed
                    && !j.stats.cancel.load(Relaxed)
            });
        if let Some(action) = &mut self.action {
            start = None;
            let next = if escape && !matches!(action, ItemDialog::Working(..)) {
                action.dismiss()
            } else {
                action.show(ctx, allow_removal)
            };
            if !matches!(next, Next::Keep) {
                self.action = None;
                ctx.request_repaint();
            }
            match next {
                Next::List(dir) => {
                    self.list = Some(Listing {
                        dir,
                        ..Default::default()
                    });
                }
                Next::Updated(msg, used) => {
                    self.after_removal(used);
                    self.notice = Some((msg, Instant::now()));
                }
                Next::Review => {
                    // A denied action is not a lost live-update stream. The
                    // worker applies only confirmed removals, even on partial
                    // failure. Future actions always verify the original IDs.
                    if self.job.as_ref().is_some_and(|j| {
                        j.data.read().is_ok_and(|tree| {
                            (j.files, j.bytes, j.dirs) != (tree.files, tree.size, tree.dirs)
                        })
                    }) {
                        self.after_removal(None);
                    }
                }
                Next::Replace(d) => self.action = Some(d),
                Next::Close | Next::Keep => {}
            }
        }
        if self.action.is_none() {
            self.cache_controls(ctx);
            self.map_controls(ctx);
            if !self.picking {
                let current = !self.live_manual_stale
                    && self
                        .live
                        .as_ref()
                        .is_none_or(|w| w.status == live::Status::Watching);
                let anchor = self
                    .job
                    .as_ref()
                    .filter(|j| current && j.worker.is_none() && j.preview.is_none())
                    .and_then(|j| {
                        let t = j.data.read().ok()?;
                        if !t.complete {
                            return None;
                        }
                        t.anchor.clone()
                    });
                if anchor.is_none() {
                    self.duplicates.discard();
                }
                let root = self
                    .job
                    .as_ref()
                    .zip(anchor.as_ref())
                    .map(|(j, a)| (&j.data, a, j.drive.used));
                self.history.show(ctx, &self.cache, root);
                if let Some(j) = &self.job {
                    self.duplicates
                        .show(ctx, &j.data, &j.drive.path, anchor.is_some());
                }
            } else {
                self.duplicates.discard();
                self.history.show(ctx, &self.cache, None);
            }
        }
        if let Some((msg, when)) = self.notice {
            file_ui::notice(ctx, msg, when);
        }
        if let Some(d) = start {
            if previous.is_none()
                && self
                    .live
                    .as_ref()
                    .is_some_and(|w| w.status == live::Status::Unavailable)
                && self.job.as_ref().is_some_and(|j| j.drive.path == d.path)
            {
                previous = self.live.as_ref().map(|w| w.anchor.clone());
            }
            if previous.is_none() && self.live_manual_stale {
                previous = self
                    .job
                    .as_ref()
                    .filter(|j| j.drive.path == d.path)
                    .and_then(|j| j.data.read().ok()?.anchor.clone());
            }
            self.start(d, ctx, previous);
        }
    }
}
impl eframe::App for Atlas {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}
fn main() -> eframe::Result {
    let mut rgba = Vec::new();
    for y in 0..64 {
        for x in 0..64 {
            let col = if (28..34).contains(&x) || (x >= 34 && (27..33).contains(&y)) {
                Color32::TRANSPARENT
            } else if x < 28 {
                BLUE
            } else if y < 27 {
                rgb(94, 160, 255)
            } else {
                rgb(30, 64, 175)
            };
            rgba.extend(col.to_array());
        }
    }
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([748., 530.])
            .with_min_inner_size([700., 470.])
            .with_icon(IconData {
                rgba,
                width: 64,
                height: 64,
            }),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Atlas",
        opts,
        Box::new(|cc| Ok(Box::new(Atlas::new(&cc.egui_ctx)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ten_percent_still_covers_the_right_edge_and_ctrl_f_works() {
        let ctx = Context::default();
        let mut a = Atlas::new(&ctx);
        a.picking = false;
        let (_tx, rx) = mpsc::channel();
        let mut t = Tree {
            size: 100,
            files: 2,
            dirs: 1,
            ..Default::default()
        };
        t.branches.resize_with(2, Branch::default);
        for (name, size) in [("Alfa", 60), ("Beta", 40)] {
            t.branches[ROOT].nodes.push(Node {
                identity: 0,
                name: name.into(),
                size,
                files: 1,
                dir: 0,
                ..Node::default()
            });
        }
        let mut map = Map::default();
        map.snapshot(&t);
        a.job = Some(Job {
            drive: Drive {
                title: "Test".into(),
                path: "C:\\".into(),
                capacity: 1500,
                used: 1000,
                fs: "NTFS".into(),
            },
            stats: Arc::default(),
            data: Arc::new(Shared::new(t)),
            worker: Some(rx),
            cached: None,
            preview: None,
            start: Instant::now(),
            reference: search::reference_time(),
            last: Instant::now(),
            elapsed: 0.,
            files: 2,
            bytes: 100,
            dirs: 1,
            map,
            failed: false,
            details: false,
            coverage: 0.,
        });
        let draw = |app: &mut Atlas, events: Vec<Event>| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 1000., 600.)),
                    events,
                    ..Default::default()
                },
                |c| app.render(c),
            );
        };
        for _ in 0..3 {
            draw(&mut a, vec![Event::PointerMoved(pos2(980., 540.))]);
        }
        let job = a.job.as_ref().unwrap();
        assert_eq!(percent(job.bytes, job.drive.used), "10%");
        assert_eq!(job.map.hover, Some((ROOT, 1)));
        draw(
            &mut a,
            vec![Event::Key {
                key: Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            }],
        );
        draw(&mut a, vec![]);
        a.list.as_mut().unwrap().query = "BET".to_string();
        draw(&mut a, vec![]);
        assert_eq!(a.list.as_ref().unwrap().order, vec![1]);
        a.job.as_mut().unwrap().map.zoom = 2.;
        a.job.as_mut().unwrap().map.open.insert(2, true);
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        draw(&mut a, vec![key(Key::K, Modifiers::CTRL)]);
        assert!(a.search.open);
        draw(&mut a, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!a.search.open);
        assert_eq!(a.job.as_ref().unwrap().map.zoom, 2.);
        assert_eq!(a.job.as_ref().unwrap().map.open.get(&2), Some(&true));
        assert_eq!(a.list.as_ref().unwrap().query, "BET");
    }
    #[test]
    fn confirmed_update_keeps_scan_zoom_and_selection() {
        let ctx = Context::default();
        let mut a = Atlas::new(&ctx);
        a.cache = cache::Cache::new();
        let path = std::env::current_dir().unwrap().join("src/scan");
        let d = a.folder(path);
        let mut job = Job::begin(d, None, a.cache.clone());
        job.worker
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        job.sync();
        let data = job.data.clone();
        let before = job.files;
        let start = job.start;
        job.map.zoom = 2.5;
        job.map.open.insert(ROOT, true);
        let mut t = data.write().unwrap();
        let node = t.branches[ROOT].nodes[0].clone();
        let file = job.drive.path.join(node.name.as_ref());
        t.detach(&file, node.identity, false, None).unwrap();
        drop(t);
        a.job = Some(job);
        a.picking = false;
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(None)).unwrap();
        a.action = Some(ItemDialog::Working(
            rx,
            Target::default(),
            removal::Mode::Erase,
        ));
        let _ = ctx.run(RawInput::default(), |c| a.render(c));
        let job = a.job.as_ref().unwrap();
        assert!(Arc::ptr_eq(&job.data, &data));
        assert_eq!(job.start, start);
        assert!(job.worker.is_none() && !a.picking);
        assert_eq!(job.map.zoom, 2.5);
        assert_eq!(job.files + 1, before);
        assert_eq!(job.map.open.get(&ROOT), Some(&true));
    }
    #[test]
    fn rejected_removal_keeps_the_map_interactive_without_f5() {
        let ctx = Context::default();
        let mut a = Atlas::new(&ctx);
        a.cache = cache::Cache::new();
        let d = a.folder(std::env::current_dir().unwrap().join("src/scan"));
        let mut job = Job::begin(d, None, a.cache.clone());
        job.worker
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        job.sync();
        let tree = job.data.clone();
        let files = job.files;
        job.map.zoom = 1.7;
        a.job = Some(job);
        a.picking = false;
        a.action = Some(ItemDialog::Error(
            Target::default(),
            removal::Mode::Erase,
            "File in use".into(),
        ));
        for key in [Key::Escape, Key::K] {
            let _ = ctx.run(
                RawInput {
                    events: vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: if key == Key::K {
                            Modifiers::CTRL
                        } else {
                            Modifiers::NONE
                        },
                    }],
                    ..Default::default()
                },
                |c| a.render(c),
            );
        }
        let job = a.job.as_ref().unwrap();
        assert!(Arc::ptr_eq(&tree, &job.data));
        assert_eq!(job.files, files);
        assert_eq!(job.map.zoom, 1.7);
        assert!(
            !a.live_manual_stale && a.action.is_none() && job.worker.is_none() && a.search.open
        );
    }
    #[test]
    fn startup_requires_choice() {
        let ctx = Context::default();
        let mut app = Atlas::new(&ctx);
        for _ in 0..3 {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 748., 530.)),
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        }
        assert!(app.job.is_none() && app.picking);
        assert!(app.drives.iter().any(|d| d.path == Path::new("C:\\")));
    }
}
