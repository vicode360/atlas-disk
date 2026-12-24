//! Background scan job state and the `Scan details` diagnostic window.
use crate::{
    lang,
    map::{tint, Map},
    scan::{identity, scan_bound, Shared, Stats, ISSUE_LIMIT},
    search,
    ui::*,
};
use eframe::egui::*;
use std::{
    process::Command,
    sync::{atomic::Ordering::Relaxed, mpsc, Arc},
    time::{Duration, Instant},
};

const FULL_DISK_ACCESS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

pub struct Job {
    pub drive: Drive,
    pub stats: Arc<Stats>,
    pub data: Arc<Shared>,
    pub worker: Option<mpsc::Receiver<f64>>,
    pub start: Instant,
    pub reference: i64,
    pub last: Instant,
    pub elapsed: f64,
    pub files: u64,
    pub bytes: u64,
    pub dirs: usize,
    pub map: Map,
    pub failed: bool,
    pub details: bool,
    pub coverage: f32,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stats.cancel.store(true, Relaxed);
        let tree = std::mem::take(&mut self.data);
        std::thread::spawn(move || drop(tree));
    }
}

impl Job {
    pub fn begin(drive: Drive, previous: Option<identity::Anchor>, wake: Option<Context>) -> Self {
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
                .clamp(4, 12);
            if scan_bound(&path, &s, threads, &tree, previous.as_ref()) {
                let _ = tx.send(start.elapsed().as_secs_f64());
            }
            if let Some(ctx) = wake {
                ctx.request_repaint();
            }
        });
        Self {
            drive,
            stats,
            data,
            worker: Some(rx),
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

    pub fn sync(&mut self) {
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

    pub fn update(&mut self, ctx: &Context) {
        if let Some(rx) = &self.worker {
            // Keep the clicked tile still between pointer down and pointer up.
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
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.failed = true;
                    self.sync();
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.elapsed = self.start.elapsed().as_secs_f64();
                    if self.last.elapsed().as_millis() > 90 || self.bytes == 0 {
                        self.sync();
                    }
                    ctx.request_repaint_after(Duration::from_millis(45));
                }
            }
        }
    }

    pub fn details_window(&mut self, ctx: &Context) {
        let mut open = self.details;
        let max_h = (ctx.screen_rect().height() - 137.).clamp(240., 460.);
        Window::new(tr("Scan details", "Detalhes da análise"))
            .id(Id::new("atlas_scan_details"))
            .open(&mut open)
            .collapsible(false)
            .default_pos(pos2((ctx.screen_rect().width() - 570.).max(10.) / 2., 48.))
            .default_width(535.)
            .default_height(max_h)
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
                "{} {} {}",
                size(self.drive.capacity.saturating_sub(used)),
                tr("free of", "livres de"),
                size(self.drive.capacity),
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
                    tr("items skipped", "itens ignorados")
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
        ui.add_space(6.);
        ui.separator();
        let items = self
            .stats
            .issues
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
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
                if ui
                    .button(tr("Open Full Disk Access", "Abrir Acesso Total ao Disco"))
                    .on_hover_text(tr(
                        "Grant access in System Settings to read protected folders",
                        "Conceda acesso nos Ajustes do Sistema para ler pastas protegidas",
                    ))
                    .clicked()
                {
                    let _ = Command::new("/usr/bin/open")
                        .arg(FULL_DISK_ACCESS_URL)
                        .spawn();
                }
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
        ui.add_space(4.);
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
}
