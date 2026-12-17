#![windows_subsystem = "windows"]
mod file_ui;
mod map;
mod removal;
use file_ui::{FileDialog as ItemDialog, Next};
use removal::Target;
mod scan;
mod ui;
use crate::{
    map::{path_of, tint, Action, Map},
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
    start: Instant,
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
    fn begin(drive: Drive) -> Self {
        let stats = Arc::new(Stats::default());
        let data = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        let s = stats.clone();
        let tree = data.clone();
        let path = drive.path.clone();
        std::thread::spawn(move || {
            let threads = std::thread::available_parallelism()
                .map_or(6, usize::from)
                .min(10);
            scan(&path, &s, threads, &tree);
            let _ = tx.send(start.elapsed().as_secs_f64());
        });
        Self {
            drive,
            stats,
            data,
            worker: Some(rx),
            start,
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
        Window::new("Detalhes da análise")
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
        ui.add_space(3.);
        ui.label(
            RichText::new(format!("{} mapeados", size(self.bytes)))
                .font(font(21., true))
                .color(c.blue),
        );
        if used > 0 {
            ui.label(format!(
                "{} de {} usados   ·   {} sem atribuição",
                percent(self.bytes, used),
                size(used),
                size(used.saturating_sub(self.bytes))
            ));
        }
        ui.add_space(7.);
        ui.label("Os blocos dividem todo o mapa entre os itens encontrados. A porcentagem em cada bloco indica sua parcela desse total.");
        ui.add_space(5.);
        ui.label(RichText::new(format!("{} pontos de reanálise ignorados. Permissões e metadados também podem afetar a contagem.",group(skipped as u64))).color(c.sub));
        if errors == 0 {
            return;
        }
        ui.add_space(5.);
        ui.separator();
        let items = self.stats.issues.lock().unwrap().clone();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if errors > ISSUE_LIMIT {
                    format!("Primeiras {ISSUE_LIMIT} de {errors} falhas")
                } else if errors == 1 {
                    "1 falha de leitura".into()
                } else {
                    format!("{errors} falhas de leitura")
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
                        "Lista copiada"
                    } else {
                        "Copiar lista"
                    })
                    .clicked()
                {
                    ui.ctx().copy_text(
                        items
                            .iter()
                            .map(|(p, e)| format!("{} — {e}", p.display()))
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
                        .on_hover_text(format!("{name}\n{reason}\nClique para copiar o caminho"));
                }
            });
    }
    fn sync(&mut self) {
        if let Ok(t) = self.data.try_read() {
            self.files = t.files;
            self.bytes = t.size;
            self.dirs = t.dirs;
            if self.dirs > 0 {
                self.map.snapshot(&t);
            }
            self.last = Instant::now();
        }
    }
    fn update(&mut self, ctx: &Context) {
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
                    self.elapsed = t;
                    self.sync();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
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
        Window::new("Conteúdo")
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
                        if ui.button("Pasta acima").clicked() {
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
                    if ui.button("Explorador").clicked() {
                        reveal(path, false);
                    }
                    if ui.button("Copiar caminho").clicked() {
                        ctx.copy_text(path.display().to_string());
                    }
                });
                ui.add_space(4.);
                let search = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .margin(Margin::symmetric(10, 7))
                        .background_color(c.paper)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filtrar nesta pasta   ·   Ctrl+F"),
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
                    RichText::new(format!("{} itens", group(self.order.len() as u64))).color(c.sub),
                );
                if self.order.is_empty() {
                    if self.query.is_empty() {
                        ui.label("Nenhum item disponível.");
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("Nenhum nome corresponde ao filtro.");
                            if ui.link("Limpar filtro").clicked() {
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
                                *menu =
                                    Some(ItemDialog::menu(Target::from_entry(path, n), n.dir, ctx));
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
    action: Option<ItemDialog>,
    notice: Option<(&'static str, Instant)>,
    motion: bool,
}
impl Atlas {
    fn new(ctx: &Context) -> Self {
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
            action: None,
            notice: None,
            motion,
        }
    }
    fn start(&mut self, d: Drive, ctx: &Context) {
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
        let mut next = Job::begin(drive);
        if let Some(prev) = &self.job {
            if prev.drive.path == next.drive.path {
                if let Ok(tree) = prev.data.read() {
                    next.map.remember(&prev.map, &tree);
                }
            }
        }
        self.job = Some(next);
        self.list = None;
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
        let tr = if self.picking {
            rect(w - 55., 14., 36., 36.)
        } else {
            rect(w - 430., 14., 36., 34.)
        };
        let change = if self.picking {
            switch_theme(ui, tr, c.dark)
        } else {
            false
        };
        if change {
            Self::change_theme(ctx, !c.dark);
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
        let shortcut =
            self.action.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F));
        if shortcut {
            if let Some(panel) = self.list.as_mut() {
                panel.focus = true;
            } else {
                select = true;
            }
            j.details = false;
        }
        let active = j.worker.is_some();
        let stopped = j.stats.cancel.load(Relaxed);
        let screen = ui.max_rect();
        let w = screen.width();
        let h = screen.height();
        let p = ui.painter().clone();
        let compact = w < 940.;
        p.rect_filled(rect(0., 0., w, 62.), 0, c.panel);
        if switch_theme(ui, tr, c.dark) {
            Self::change_theme(ctx, !c.dark);
        }
        icon(&p, rect(18., 19., 24., 24.), "brand", c.blue);
        label(
            &p,
            pos2(51., 29.),
            Align2::LEFT_CENTER,
            "Atlas",
            20.,
            true,
            c.ink,
        );
        p.line_segment(
            [pos2(116., 17.), pos2(116., 45.)],
            Stroke::new(1.0_f32, c.line),
        );
        let x = w - 16.;
        if button(
            ui,
            rect(x - 134., 14., 134., 34.),
            "drive",
            "Nova análise",
            true,
        ) {
            j.details = false;
            self.picking = true;
            self.drives = drives();
            self.list = None;
        }
        if button(
            ui,
            rect(x - 247., 14., 105., 34.),
            if active { "stop" } else { "refresh" },
            if active { "Parar" } else { "Atualizar" },
            false,
        ) || (ctx.input(|i| i.key_pressed(Key::F5)) && !active)
        {
            if active {
                j.stats.cancel.store(true, Relaxed);
            } else {
                *start = Some(j.drive.clone());
            }
        }
        if button(
            ui,
            rect(x - 369., 14., 114., 34.),
            "list",
            "Conteúdo",
            false,
        ) {
            select = true;
        }
        let title = rect(134., 6., x - 415. - 147., 25.);
        let folder_name = if j.drive.capacity == 0 {
            j.drive
                .path
                .file_name()
                .and_then(|x| x.to_str())
                .unwrap_or(&j.drive.title)
        } else {
            &j.drive.title
        };
        fit(&p, title, folder_name, 17., true, c.ink, false);
        let summary = if j.drive.capacity > 0 && w < 765. {
            format!("{} livres", size(j.drive.capacity - j.drive.used))
        } else if j.drive.capacity > 0 && compact {
            format!(
                "{} livres de {}",
                size(j.drive.capacity - j.drive.used),
                size(j.drive.capacity)
            )
        } else if j.drive.capacity > 0 {
            format!(
                "{} livres de {}  ·  {}",
                size(j.drive.capacity - j.drive.used),
                size(j.drive.capacity),
                j.drive.fs
            )
        } else {
            j.drive.path.display().to_string()
        };
        fit(
            &p,
            rect(134., 31., title.width(), 22.),
            &summary,
            13.,
            false,
            c.sub,
            false,
        );
        ui.interact(title, Id::new("root_info"), Sense::hover())
            .on_hover_text(j.drive.path.display().to_string());
        let y = 85.;
        let status = if j.failed {
            "Erro"
        } else if stopped {
            "Interrompida"
        } else if active {
            "Analisando"
        } else {
            "Concluída"
        };
        let status_color = if j.failed || stopped {
            if c.dark {
                rgb(255, 191, 124)
            } else {
                rgb(157, 70, 20)
            }
        } else if active {
            c.blue
        } else {
            if c.dark {
                rgb(119, 237, 197)
            } else {
                rgb(9, 110, 82)
            }
        };
        let pill = rect(14., y - 13., if stopped { 122. } else { 108. }, 26.);
        p.rect_filled(
            pill,
            13.,
            if !active && !stopped && !j.failed {
                if c.dark {
                    rgb(21, 58, 51)
                } else {
                    rgb(215, 244, 233)
                }
            } else if j.failed || stopped {
                if c.dark {
                    rgb(65, 44, 30)
                } else {
                    rgb(255, 233, 208)
                }
            } else {
                if c.dark {
                    rgb(29, 54, 92)
                } else {
                    rgb(220, 234, 255)
                }
            },
        );
        if active {
            let a = if self.motion {
                (ctx.input(|i| i.time as f32) * 5.).sin() * 0.85
            } else {
                0.
            };
            p.circle_filled(pill.left_center() + vec2(15., 0.), 4. + a, status_color);
        } else if !stopped && !j.failed {
            icon(&p, rect(23., y - 7., 14., 14.), "check", status_color);
        }
        label(
            &p,
            pill.left_center() + vec2(27., -1.),
            Align2::LEFT_CENTER,
            status,
            13.,
            true,
            status_color,
        );
        let start_x = pill.right() + 12.;
        let used = j.drive.used;
        let mapped = label(
            &p,
            pos2(start_x, y - 1.),
            Align2::LEFT_CENTER,
            format!("{} mapeados", size(j.bytes)),
            14.,
            true,
            c.ink,
        );
        let mut end_x = mapped.right();
        if used > 0 {
            let target = (j.bytes as f64 / used as f64).min(1.) as f32;
            let rail_w = if compact {
                68.
            } else {
                (w * 0.125).clamp(105., 208.)
            };
            let rail = rect(mapped.right() + 13., y - 3., rail_w, 6.);
            let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.06);
            if self.motion && (target - j.coverage).abs() * rail_w > 0.3 {
                j.coverage += (target - j.coverage) * (1. - (-dt * 22.).exp());
                ctx.request_repaint();
            } else {
                j.coverage = target;
            }
            p.rect_filled(rail, 3., c.line);
            if j.coverage > 0. {
                p.rect_filled(
                    Rect::from_min_size(rail.min, vec2(j.coverage * rail_w, 6.)),
                    3.,
                    c.blue,
                );
            }
            let ratio = percent(j.bytes, used);
            end_x = label(
                &p,
                pos2(rail.right() + 11., y - 1.),
                Align2::LEFT_CENTER,
                format!("{ratio} do espaço usado"),
                14.,
                false,
                c.sub,
            )
            .right();
        }
        let summary = rect(12., y - 18., end_x + 22., 36.);
        let link = ui
            .interact(summary, Id::new("details"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let high = link.hovered() || link.has_focus();
        icon(
            &p,
            rect(end_x + 6., y - 7., 14., 14.),
            "close",
            if high { c.blue } else { c.sub },
        );
        if high {
            border(&p, summary, 6, c.line);
        }
        if link.clicked() {
            j.details = true;
            self.list = None;
        }
        link.on_hover_text(if used>0{format!("{} de {} ocupados já identificados.\nO percentual mede o espaço mapeado, não o tempo da varredura.\nClique para ver detalhes.",size(j.bytes),size(used))}else{"Clique para ver detalhes da leitura".into()});
        let info = if compact {
            format!("{} arquivos", group(j.files))
        } else {
            format!(
                "{} arquivos    /    {} pastas    /    {} s",
                group(j.files),
                group(j.dirs as u64),
                format!("{:.2}", j.elapsed).replace('.', ",")
            )
        };
        label(
            &p,
            pos2(w - 17., y - 1.),
            Align2::RIGHT_CENTER,
            info,
            14.,
            false,
            c.sub,
        );

        let r = rect(12., 108., w - 24., h - 149.);
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
            ui.set_clip_rect(r);
            j.map.draw(ui, r, j.bytes, active, self.motion);
        });
        border(
            &p,
            r,
            0,
            if c.dark {
                rgb(56, 89, 129)
            } else {
                rgb(121, 154, 198)
            },
        );
        let bottom = h - 21.;
        let mut hint = if j.map.zoom > 1.01 {
            format!(
                "{:.0}%   ·   Arraste para mover   ·   Esc para ajustar",
                j.map.zoom * 100.
            )
        } else if compact {
            "Clique para expandir ou recolher".into()
        } else {
            "Clique para expandir ou recolher     /     Role para ampliar     /     Botão direito para opções".into()
        };
        if let Some((d, slot)) = j.map.hover {
            if let Ok(t) = j.data.try_read() {
                if let Some(n) = t.branches.get(d).and_then(|v| v.nodes.get(slot)) {
                    hint = format!(
                        "{}   ·   {}   ·   {} do mapa",
                        path_of(&t, &j.drive.path, d).join(&*n.name).display(),
                        size(n.size),
                        percent(n.size, j.bytes)
                    );
                }
            }
        }
        let errors = j.stats.errors.load(Relaxed);
        let skipped = j.stats.skipped.load(Relaxed);
        let extras = if errors > 0 || skipped > 0 { 165. } else { 0. };
        let end = w - 16.;
        if extras > 0. {
            let status = rect(end - extras + 6., bottom - 13., extras - 6., 26.);
            let msg = if errors > 0 {
                format!(
                    "{errors} {}",
                    if errors == 1 {
                        "falha de leitura"
                    } else {
                        "falhas de leitura"
                    }
                )
            } else {
                format!("{skipped} ignorados")
            };
            let info = ui
                .interact(status, Id::new("errors"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let high = info.hovered() || info.has_focus();
            let fg = if errors > 0 {
                if c.dark {
                    rgb(255, 200, 132)
                } else {
                    rgb(136, 66, 12)
                }
            } else {
                c.sub
            };
            p.rect_filled(
                status,
                6.,
                if errors > 0 {
                    if c.dark {
                        rgb(64, 46, 29)
                    } else {
                        rgb(255, 238, 213)
                    }
                } else {
                    c.raised
                },
            );
            if high {
                border(&p, status, 6, fg);
            }
            fit(&p, status.shrink2(vec2(13., 0.)), &msg, 13., true, fg, true);
            icon(
                &p,
                rect(status.right() - 18., bottom - 7., 14., 14.),
                "close",
                fg,
            );
            if info.clicked() {
                j.details = true;
                self.list = None;
            }
            info.on_hover_text("Ver detalhes e caminhos com falhas de leitura");
        }
        let lx = end - extras - 197.;
        label(
            &p,
            pos2(lx, bottom),
            Align2::LEFT_CENTER,
            "Arquivos",
            13.,
            true,
            c.sub,
        );
        for (i, n) in [1, 2, 10, 100, 1000, 10000, 100000].into_iter().enumerate() {
            p.rect_filled(
                rect(lx + 64. + i as f32 * 17., bottom - 5., 16., 11.),
                1.,
                tint(n, c.dark).0,
            );
        }
        ui.interact(rect(lx,bottom-13.,193.,26.),Id::new("legend"),Sense::hover()).on_hover_text("Área = espaço alocado em base 1024\nAzul mais escuro = mais arquivos\n1  /  2–9  /  10–99  /  100–999  /  1 mil  /  10 mil  /  100 mil ou mais\nAs porcentagens dentro dos blocos usam o total mapeado.");
        fit(
            &p,
            rect(16., bottom - 14., lx - 28., 28.),
            &hint,
            13.,
            false,
            c.sub,
            false,
        );
        if select {
            j.details = false;
            self.list = Some(Listing {
                dir: ROOT,
                focus: true,
                ..Default::default()
            });
        }
        if let Some(action) = j.map.hit.take() {
            match action {
                Action::Menu(d, slot) => {
                    let t = j.data.read().unwrap();
                    if let Some(n) = t.branches.get(d).and_then(|b| b.nodes.get(slot)) {
                        let parent = path_of(&t, &j.drive.path, d);
                        self.action =
                            Some(ItemDialog::menu(Target::from_entry(&parent, n), n.dir, ctx));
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
    fn render(&mut self, ctx: &Context) {
        let c = colors(ctx.style().visuals.dark_mode);
        let mut start = None;
        let escape =
            self.action.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(j) = &mut self.job {
            j.update(ctx);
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
            if j.details && !self.picking {
                j.details_window(ctx);
            }
        }
        if let (Some(ls), Some(job)) = (&mut self.list, &mut self.job) {
            if !ls.show(ctx, job, &mut self.action) {
                self.list = None;
            }
        }
        if let Some(action) = &mut self.action {
            start = None;
            let next = if escape && !matches!(action, ItemDialog::Working(..)) {
                Next::Close
            } else {
                action.show(ctx)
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
                Next::Refresh(msg) => {
                    self.notice = Some((msg, Instant::now()));
                    start = self.job.as_ref().map(|j| j.drive.clone());
                }
                Next::Replace(d) => self.action = Some(d),
                Next::Close | Next::Keep => {}
            }
        }
        if let Some((msg, when)) = self.notice {
            file_ui::notice(ctx, msg, when);
        }
        if let Some(d) = start {
            self.start(d, ctx);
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
                rgb(85, 150, 255)
            } else {
                rgb(31, 61, 134)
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
            start: Instant::now(),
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
        assert_eq!(a.list.unwrap().order, vec![1]);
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
