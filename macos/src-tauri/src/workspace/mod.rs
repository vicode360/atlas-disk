//! Modular native macOS Atlas workspace. Uses the shared `Map` renderer, not a WebView.
mod details;
mod drives;
mod listing;
mod live;

pub use drives::volume_used;

use crate::{
    cache::Cache,
    duplicates::Duplicates,
    file_ui::{self, FileDialog as ItemDialog, Next},
    history::History,
    lang,
    map::{path_of, Action, Layer, Map},
    removal::Target,
    reveal,
    scan::{identity, Shared, ROOT},
    search::{self, Search},
    ui::*,
};
use details::Job;
use drives::drives;
use eframe::egui::*;
use listing::Listing;
use std::{
    io::{BufRead, Write},
    path::PathBuf,
    process::Command,
    sync::{atomic::Ordering::Relaxed, mpsc, Arc},
    time::Instant,
};

fn tools(action: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{action}");
    let _ = out.flush();
}

fn animations() -> bool {
    Command::new("/usr/bin/defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .output()
        .is_ok_and(|r| !r.stdout.starts_with(b"1"))
}

struct Atlas {
    job: Option<Job>,
    picking: bool,
    drives: Vec<Drive>,
    list: Option<Listing>,
    search: Search,
    cache: Cache,
    history: History,
    duplicates: Duplicates,
    map_panel: bool,
    live: Option<live::Session>,
    live_manual_stale: bool,
    action: Option<ItemDialog>,
    notice: Option<(&'static str, Instant)>,
    motion: bool,
    control: Option<mpsc::Receiver<String>>,
}

impl Atlas {
    fn new(ctx: &Context, control: Option<mpsc::Receiver<String>>) -> Self {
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
            search: Search::default(),
            cache: Cache::default(),
            history: History::default(),
            duplicates: Duplicates::default(),
            map_panel: false,
            live: None,
            live_manual_stale: false,
            action: None,
            notice: None,
            motion,
            control,
        }
    }

    fn start(&mut self, d: Drive, ctx: &Context, previous: Option<identity::Anchor>) {
        self.live = None;
        self.duplicates.discard();
        self.live_manual_stale = false;
        self.action = None;
        let drive = if self.drives.iter().any(|v| v.path == d.path) {
            drives().into_iter().find(|v| v.path == d.path).unwrap_or(d)
        } else {
            d
        };
        let mut next = Job::begin(drive, previous, Some(ctx.clone()));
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
        let canonical = path.canonicalize().unwrap_or(path);
        if let Some(d) = self.drives.iter().find(|v| v.path == canonical) {
            return d.clone();
        }
        Drive {
            title: canonical.display().to_string(),
            path: canonical,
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

    fn poll_control(&mut self, ctx: &Context) {
        let Some(rx) = &self.control else {
            return;
        };
        while let Ok(action) = rx.try_recv() {
            if action == "focus" {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            if action == "quit" {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn after_removal(&mut self, used: Option<u64>) {
        self.duplicates.discard();
        self.search.close();
        if let Some(job) = self.job.as_mut() {
            if let Some(used) = used.filter(|_| job.drive.capacity > 0) {
                job.drive.used = used;
                if let Some(d) = self.drives.iter_mut().find(|d| d.path == job.drive.path) {
                    d.used = used;
                }
            }
            if let Ok(tree) = job.data.read() {
                job.map.after_removal(&tree);
                if let Some(ls) = &mut self.list {
                    if !ls.refresh_after_removal(&tree, &job.drive.path) {
                        self.list = None;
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

    fn header(&mut self, ui: &mut Ui, ctx: &Context, start: &mut Option<Drive>) {
        let c = colors(ui.visuals().dark_mode);
        let full = ui.max_rect();
        ui.painter()
            .hline(full.x_range(), full.bottom(), Stroke::new(1.0_f32, c.line));

        let mut open_list = false;
        let stale = self.live_manual_stale
            || self
                .live
                .as_ref()
                .is_some_and(|w| w.status != live::Status::Watching);

        ui.horizontal_centered(|ui| {
            ui.add_space(12.);
            ui.spacing_mut().item_spacing.x = 6.;

            // Right-to-left controls reserve exact widths first so narrow windows never overlap.
            let right_w = ui.available_width();
            let content = Rect::from_min_size(ui.cursor().min, vec2(right_w - 12., 36.));
            ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let new_label = tr("New scan", "Nova análise");
                    let btn_w = (ui
                        .painter()
                        .layout_no_wrap(new_label.to_owned(), font(14., true), WHITE)
                        .size()
                        .x
                        + 50.)
                        .max(118.);
                    let (btn_r, _) = ui.allocate_exact_size(vec2(btn_w, 34.), Sense::hover());
                    if button(ui, btn_r, "drive", new_label, true) {
                        self.picking = true;
                        if let Some(j) = self.job.as_mut() {
                            j.details = false;
                        }
                        self.search.close();
                        self.list = None;
                        self.drives = drives();
                    }

                    ui.add_space(2.);
                    let (div_r, _) = ui.allocate_exact_size(vec2(1., 22.), Sense::hover());
                    ui.painter().vline(
                        div_r.center().x,
                        div_r.y_range(),
                        Stroke::new(1.0_f32, c.line),
                    );
                    ui.add_space(2.);

                    let (theme_r, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                    if switch_theme(ui, theme_r, c.dark) {
                        Self::change_theme(ctx, !c.dark);
                    }

                    let (lang_r, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                    if tool(ui, lang_r, "language", "EN / PT") {
                        lang::toggle();
                        self.drives = drives();
                        if let Some(job) = self.job.as_mut() {
                            job.map.relabel();
                            if let Some(d) = self.drives.iter().find(|d| d.path == job.drive.path) {
                                job.drive.title.clone_from(&d.title);
                            }
                        }
                        self.notice = None;
                        ctx.request_repaint();
                    }

                    if let Some(j) = self.job.as_mut() {
                        let active = j.worker.is_some();
                        if self.action.is_none() {
                            let (info_r, _) =
                                ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                            if tool(
                                ui,
                                info_r,
                                "info",
                                tr("Layers and live updates", "Camadas e mapa ao vivo"),
                            ) {
                                self.map_panel = !self.map_panel;
                            }
                        }

                        let (ref_r, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                        let glyph = if active { "stop" } else { "refresh" };
                        let tip = if active {
                            tr("Stop scan", "Parar análise")
                        } else {
                            tr("Rescan   ·   ⌘R", "Atualizar   ·   ⌘R")
                        };
                        if tool(ui, ref_r, glyph, tip) {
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

                        if !stale {
                            let (list_r, _) =
                                ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                            if tool(
                                ui,
                                list_r,
                                "list",
                                tr("Files   ·   ⌘F", "Conteúdo   ·   ⌘F"),
                            ) {
                                open_list = true;
                            }
                        }

                        if self.action.is_none() && !stale {
                            let (srch_r, _) =
                                ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                            if tool(
                                ui,
                                srch_r,
                                "search",
                                tr("Global search   ·   ⌘K", "Busca global   ·   ⌘K"),
                            ) {
                                self.search.open();
                                ctx.request_repaint();
                            }
                        }
                    }

                    // Left side takes strictly the remaining space and truncates safely.
                    let rem = ui.available_width();
                    if rem > 40. {
                        let left_rect = Rect::from_min_size(
                            pos2(content.left(), content.top()),
                            vec2((rem - 8.).max(0.), content.height()),
                        );
                        ui.scope_builder(UiBuilder::new().max_rect(left_rect), |ui| {
                            ui.set_clip_rect(left_rect);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.;
                                let (brand_r, _) =
                                    ui.allocate_exact_size(vec2(22., 22.), Sense::hover());
                                icon(ui.painter(), brand_r, "brand", c.blue);
                                ui.label(RichText::new("Atlas").font(font(18., true)).color(c.ink));

                                if let Some(j) = self.job.as_mut() {
                                    let (sep_r, _) =
                                        ui.allocate_exact_size(vec2(1., 22.), Sense::hover());
                                    ui.painter().vline(
                                        sep_r.center().x,
                                        sep_r.y_range(),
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
                                    let size_text = size(j.bytes);
                                    let size_w = ui
                                        .painter()
                                        .layout_no_wrap(size_text.clone(), font(14., false), c.sub)
                                        .size()
                                        .x;
                                    let max_title = (ui.available_width() - size_w - 18.).max(24.);
                                    let title_resp = ui
                                        .add_sized(
                                            [
                                                ui.painter()
                                                    .layout_no_wrap(
                                                        name.to_owned(),
                                                        font(15., true),
                                                        c.ink,
                                                    )
                                                    .size()
                                                    .x
                                                    .min(max_title),
                                                32.,
                                            ],
                                            Label::new(
                                                RichText::new(name)
                                                    .font(font(15., true))
                                                    .color(c.ink),
                                            )
                                            .truncate()
                                            .sense(Sense::click()),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{}\n{}",
                                            j.drive.path.display(),
                                            tr("Scan details", "Detalhes da análise")
                                        ));
                                    let size_resp = ui
                                        .add(
                                            Label::new(
                                                RichText::new(size_text)
                                                    .font(font(14., false))
                                                    .color(c.sub),
                                            )
                                            .sense(Sense::click()),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(tr("Scan details", "Detalhes da análise"));
                                    if title_resp.clicked() || size_resp.clicked() {
                                        j.details = true;
                                        self.list = None;
                                    }
                                }
                            });
                        });
                    }
                });
            });
        });

        if open_list && !stale {
            self.search.close();
            if let Some(j) = self.job.as_mut() {
                j.details = false;
            }
            self.list = Some(Listing::for_dir(ROOT, true));
        }
    }

    fn tools_strip(&mut self, ui: &mut Ui) {
        let c = colors(ui.visuals().dark_mode);
        let full = ui.max_rect();
        ui.painter()
            .hline(full.x_range(), full.bottom(), Stroke::new(1.0_f32, c.line));

        let complete = self
            .job
            .as_ref()
            .is_some_and(|j| j.worker.is_none() && j.data.try_read().is_ok_and(|t| t.complete));
        let stale = self.live_manual_stale
            || self
                .live
                .as_ref()
                .is_some_and(|w| w.status != live::Status::Watching);

        let content = full.shrink2(vec2(12., 0.));
        ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let map_active = !self.duplicates.open
                    && !self.history.open
                    && !self.list.as_ref().is_some_and(Listing::is_large);
                let pill = |ui: &mut Ui, label_text: &str, active: bool| -> bool {
                    let text_col = if active { c.blue } else { c.sub };
                    let fill = if active {
                        c.raised
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.add(
                        Button::new(
                            RichText::new(label_text)
                                .font(font(13., active))
                                .color(text_col),
                        )
                        .fill(fill)
                        .stroke(if active {
                            Stroke::new(1.0_f32, c.line)
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(12.)
                        .min_size(vec2(0., 23.)),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                };

                if pill(ui, tr("Map", "Mapa"), map_active) {
                    self.list = None;
                    self.duplicates.open = false;
                    self.history.open = false;
                    self.search.close();
                }

                ui.add_enabled_ui(complete && !stale, |ui| {
                    let large_active = self.list.as_ref().is_some_and(Listing::is_large);
                    if pill(ui, tr("Large files", "Arquivos grandes"), large_active) {
                        if let Some(j) = &self.job {
                            if let Ok(t) = j.data.read() {
                                self.list = Some(Listing::for_large(&t, &j.drive.path));
                                self.duplicates.open = false;
                                self.history.open = false;
                                self.search.close();
                            }
                        }
                    }
                    if pill(ui, tr("History", "Histórico"), self.history.open) {
                        self.history.open = !self.history.open;
                    }
                    if pill(ui, tr("Duplicates", "Duplicados"), self.duplicates.open) {
                        self.duplicates.open = !self.duplicates.open;
                        if self.duplicates.open {
                            self.list = None;
                        }
                    }
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.;
                    for (title, key) in [
                        (tr("Settings", "Ajustes"), "settings"),
                        (tr("Apps", "Apps"), "uninstaller"),
                        (tr("Developer", "Desenvolvedor"), "developer"),
                        (tr("Cleanup", "Limpeza"), "cleanup"),
                    ] {
                        let resp = ui
                            .add(
                                Label::new(
                                    RichText::new(title).font(font(12.5, false)).color(c.sub),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if resp.hovered() {
                            ui.painter().hline(
                                resp.rect.x_range(),
                                resp.rect.bottom() - 1.,
                                Stroke::new(1.0_f32, c.blue),
                            );
                        }
                        if resp.clicked() {
                            tools(key);
                        }
                    }
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        let Some(j) = self.job.as_mut() else {
            return;
        };
        let c = colors(ui.visuals().dark_mode);
        let full = ui.max_rect();
        ui.painter()
            .hline(full.x_range(), full.top(), Stroke::new(1.0_f32, c.line));

        let active = j.worker.is_some();
        let stopped = j.stats.cancel.load(Relaxed);
        let used = j.drive.used;
        let y = full.center().y;
        let p = ui.painter().clone();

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
                pos2(full.left() + 18., y),
                ring_r,
                Stroke::new(
                    1.4_f32,
                    Color32::from_rgba_unmultiplied(c.blue.r(), c.blue.g(), c.blue.b(), ring_a),
                ),
            );
            ctx.request_repaint();
        }
        p.circle_filled(pos2(full.left() + 18., y), 3.6, state_color);
        let mut end = label(
            &p,
            pos2(full.left() + 30., y - 1.),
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
        } else {
            end = label(
                &p,
                pos2(end + 12., y - 1.),
                Align2::LEFT_CENTER,
                files(j.files),
                13.,
                false,
                c.sub,
            )
            .right();
        }

        let summary = ui
            .interact(
                Rect::from_min_max(
                    pos2(full.left() + 8., full.top() + 1.),
                    pos2(end + 6., full.bottom() - 1.),
                ),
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
        let mut edge = full.right() - 44.;
        let mut open_details = tool(
            ui,
            rect(full.right() - 38., y - 14., 28., 28.),
            "info",
            tr("Scan details and controls", "Detalhes e controles"),
        );
        if errors > 0 {
            let count = group(errors as u64);
            let width = 30.
                + p.layout_no_wrap(count.clone(), font(13., true), c.sub)
                    .size()
                    .x;
            let hit = rect(edge - width, y - 13., width, 26.);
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
            icon(&p, rect(hit.left() + 4., y - 7., 14., 14.), "warning", warn);
            label(
                &p,
                pos2(hit.right() - 5., y - 1.),
                Align2::RIGHT_CENTER,
                count,
                13.,
                true,
                warn,
            );
            open_details |= res.clicked();
            res.on_hover_text(tr("Read errors", "Falhas de leitura"));
            edge = hit.left() - 6.;
        }
        if open_details {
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
        if !context.is_empty() && edge > end + 40. {
            fit(
                &p,
                rect(end + 20., y - 12., edge - end - 30., 24.),
                &context,
                13.,
                false,
                c.sub,
                false,
            );
        }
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
        let mut open = self.map_panel;
        Window::new(tr("Map layers and live updates", "Camadas e mapa ao vivo"))
            .id(Id::new("atlas_layers_live"))
            .open(&mut open)
            .default_width(345.)
            .show(ctx, |ui| {
                ComboBox::from_id_salt("atlas_palette")
                    .selected_text(job.map.layer.label())
                    .show_ui(ui, |ui| {
                        for layer in Layer::ALL {
                            ui.selectable_value(&mut job.map.layer, layer, layer.label());
                        }
                    });
                job.map.layer.legend(ui);
                ui.checkbox(&mut self.motion, tr("Animations", "Animações"));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr("Storage history", "Histórico de uso")).clicked() {
                        history.open = true;
                    }
                    if ui
                        .button(tr("Duplicate review", "Revisão de duplicatas"))
                        .clicked()
                    {
                        duplicates.open = true;
                    }
                });
                if job.map.layer == Layer::Age {
                    ui.label(tr(
                        "Age uses last modification relative to the analysis.",
                        "Idade usa a última modificação em relação à análise.",
                    ));
                }
                ui.separator();
                let mut enabled = self.live.is_some();
                let supported = enabled
                    || (job.worker.is_none()
                        && live::current_anchor(&job.drive.path, &job.data).is_some());
                if ui
                    .add_enabled(
                        supported,
                        Checkbox::new(
                            &mut enabled,
                            tr("Watch this location", "Acompanhar esta origem"),
                        ),
                    )
                    .changed()
                {
                    if enabled {
                        if let Some(anchor) = live::current_anchor(&job.drive.path, &job.data) {
                            self.live_manual_stale = false;
                            self.live = Some(live::Session::start(
                                job.drive.path.clone(),
                                anchor,
                                ctx,
                            ));
                            self.action = None;
                            self.list = None;
                            self.search.close();
                        }
                    } else {
                        self.live_manual_stale = self.live.take().is_some();
                        self.action = None;
                        self.list = None;
                        self.search.close();
                    }
                }
                if let Some(watch) = &self.live {
                    ui.label(watch.status.label());
                }
                ui.label(tr(
                    "Optional incremental updates using FSEvents. ⌘R always requests a fresh read.",
                    "Atualizações incrementais opcionais via FSEvents. ⌘R sempre solicita nova leitura.",
                ));
            });
        self.map_panel = open;
    }

    fn handle_shortcuts(&mut self, ctx: &Context, start: &mut Option<Drive>) {
        let stale = self.live_manual_stale
            || self
                .live
                .as_ref()
                .is_some_and(|w| w.status != live::Status::Watching);
        if self.action.is_some() || self.picking {
            return;
        }
        let Some(j) = self.job.as_mut() else {
            return;
        };
        let active = j.worker.is_some();

        if !stale && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            if self.search.open {
                self.search.close();
            } else {
                self.search.open();
            }
            ctx.request_repaint();
        }
        if self.search.open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.search.close();
        }
        if !stale && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.search.close();
            j.details = false;
            if let Some(panel) = self.list.as_mut() {
                panel.focus = true;
            } else {
                self.list = Some(Listing::for_dir(ROOT, true));
            }
        }
        let rescan_pressed = ctx.input_mut(|i| {
            i.consume_key(Modifiers::COMMAND, Key::R) || i.consume_key(Modifiers::NONE, Key::F5)
        });
        if rescan_pressed && !active {
            if let Some(watch) = self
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
    }

    fn handle_map_action(&mut self, ctx: &Context, action: Action) {
        let Some(j) = self.job.as_mut() else {
            return;
        };
        match action {
            Action::Pick(d, slot, modifiers) => {
                self.search.pick_map((d, slot), modifiers);
                ctx.request_repaint();
            }
            Action::Menu(d, slot) => {
                if let Ok(t) = j.data.read() {
                    if let Some(n) = t.branches.get(d).and_then(|b| b.nodes.get(slot)) {
                        let parent = path_of(&t, &j.drive.path, d);
                        self.action = Some(ItemDialog::menu(
                            Target::from_entry(&parent, n, &j.data),
                            n.dir,
                            ctx,
                        ));
                    }
                }
            }
            Action::List(d) => {
                j.details = false;
                self.list = Some(Listing::for_dir(d, false));
            }
            Action::File(d, i) => {
                if let Ok(t) = j.data.read() {
                    if let Some(n) = t.branches.get(d).and_then(|b| b.nodes.get(i)) {
                        reveal(&path_of(&t, &j.drive.path, d).join(&*n.name), true);
                    }
                }
            }
            Action::Toggle(d, on) => {
                ctx.request_repaint();
                if let Ok(t) = j.data.read() {
                    let mut ancestor = d;
                    while let Some(Some((above, _))) = t.branches.get(ancestor).map(|b| b.parent) {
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
        self.poll_control(ctx);
        let c = colors(ctx.style().visuals.dark_mode);
        let mut start = None;
        let mut previous = None;
        self.live_update(ctx);
        self.handle_shortcuts(ctx, &mut start);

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
                    start = Some(self.folder(p));
                }
            }
        }

        if !self.picking {
            TopBottomPanel::top("atlas_header")
                .frame(Frame::NONE.fill(c.panel))
                .exact_height(54.)
                .show(ctx, |ui| self.header(ui, ctx, &mut start));
            TopBottomPanel::top("atlas_tools")
                .frame(Frame::NONE.fill(c.panel))
                .exact_height(34.)
                .show(ctx, |ui| self.tools_strip(ui));
            TopBottomPanel::bottom("atlas_status")
                .frame(Frame::NONE.fill(c.panel))
                .exact_height(32.)
                .show(ctx, |ui| self.status_bar(ui, ctx));
        } else {
            TopBottomPanel::top("atlas_picker_bar")
                .frame(
                    Frame::NONE
                        .fill(c.paper)
                        .inner_margin(Margin::symmetric(14, 10)),
                )
                .exact_height(52.)
                .show(ctx, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        let (theme_r, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                        if switch_theme(ui, theme_r, c.dark) {
                            Self::change_theme(ctx, !c.dark);
                        }
                        let (lang_r, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
                        if tool(ui, lang_r, "language", "EN / PT") {
                            lang::toggle();
                            self.drives = drives();
                            ctx.request_repaint();
                        }
                    });
                });
        }

        CentralPanel::default()
            .frame(Frame::NONE.fill(c.paper).inner_margin(if self.picking {
                Margin::ZERO
            } else {
                Margin::symmetric(8, 1)
            }))
            .show(ctx, |ui| {
                if self.picking {
                    if let Some(choice) = chooser(ui, &self.drives, self.job.is_some()) {
                        match choice {
                            Some(Pick::Disk(v)) => start = Some(v),
                            Some(Pick::Folder) => {
                                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                    start = Some(self.folder(p));
                                }
                            }
                            None => self.picking = false,
                        }
                    }
                    return;
                }

                let stale = self.live_manual_stale
                    || self
                        .live
                        .as_ref()
                        .is_some_and(|w| w.status != live::Status::Watching);
                let mut hit = None;
                if let Some(j) = self.job.as_mut() {
                    let active = j.worker.is_some();
                    let r = ui.max_rect();
                    if j.bytes > 0 {
                        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.set_clip_rect(r);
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
                        });
                        border(ui.painter(), r, 0, c.line);
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(if active {
                                tr("Scanning…", "Analisando…")
                            } else {
                                tr(
                                    "No allocated files found. Check access or choose another folder.",
                                    "Sem arquivos alocados. Verifique o acesso ou escolha outra pasta.",
                                )
                            });
                        });
                    }
                    if self.live.is_some() || self.live_manual_stale {
                        let note = self.live.as_ref().map_or(
                            tr(
                                "Map may be outdated. Press ⌘R to refresh.",
                                "O mapa pode estar desatualizado. Use ⌘R.",
                            ),
                            |w| w.status.label(),
                        );
                        let status = Rect::from_min_size(
                            pos2(r.left() + 9., r.bottom() - 38.),
                            vec2((r.width() - 18.).min(500.), 30.),
                        );
                        ui.painter().rect_filled(status, 8., c.panel);
                        border(ui.painter(), status, 8, c.line);
                        let dot_col = if self.live_manual_stale {
                            if c.dark {
                                rgb(245, 158, 11)
                            } else {
                                rgb(217, 119, 6)
                            }
                        } else {
                            c.blue
                        };
                        ui.painter().circle_filled(
                            pos2(status.left() + 13., status.center().y),
                            3.5,
                            dot_col,
                        );
                        fit(
                            ui.painter(),
                            Rect::from_min_max(status.min + vec2(24., 0.), status.max - vec2(8., 0.)),
                            note,
                            12.5,
                            true,
                            c.ink,
                            false,
                        );
                    }
                    // Floating zoom reset pill inside the macOS map viewport.
                    if j.map.zoom > 1.02 && self.action.is_none() && !self.search.open {
                        let zoom_txt =
                            format!("{:.0}% · {}", j.map.zoom * 100., tr("Reset", "Ajustar"));
                        let zw = ui
                            .painter()
                            .layout_no_wrap(zoom_txt.clone(), font(12.5, true), c.ink)
                            .size()
                            .x
                            + 22.;
                        let pill = Rect::from_min_size(
                            pos2(r.right() - zw - 10., r.bottom() - 38.),
                            vec2(zw, 30.),
                        );
                        let resp = ui
                            .interact(pill, Id::new("zoom_reset_pill"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let zhot = resp.hovered() || resp.has_focus();
                        ui.painter()
                            .rect_filled(pill, 8., if zhot { c.hover } else { c.panel });
                        border(ui.painter(), pill, 8, if zhot { c.blue } else { c.line });
                        label(
                            ui.painter(),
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
                    hit = j.map.hit.take().filter(|_| !stale);
                }
                if let Some(action) = hit {
                    self.handle_map_action(ctx, action);
                }
            });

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
            && self
                .job
                .as_ref()
                .is_some_and(|j| j.worker.is_none() && !j.failed && !j.stats.cancel.load(Relaxed));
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
                    self.list = Some(Listing::for_dir(dir, false));
                }
                Next::Updated(msg, used) => {
                    self.after_removal(used);
                    self.notice = Some((msg, Instant::now()));
                }
                Next::Review => {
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
                    .filter(|j| current && j.worker.is_none())
                    .and_then(|j| {
                        let t = j.data.read().ok()?;
                        t.complete.then(|| t.anchor.clone()).flatten()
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

fn brand_icon_rgba() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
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
    rgba
}

pub fn run() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1100., 740.])
            .with_min_inner_size([760., 500.])
            .with_icon(IconData {
                rgba: brand_icon_rgba(),
                width: 64,
                height: 64,
            }),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Atlas",
        opts,
        Box::new(|cc| {
            let (send, control) = mpsc::channel();
            let wake = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    if send.send(line).is_err() {
                        return;
                    }
                    wake.request_repaint();
                }
                wake.send_viewport_cmd(ViewportCommand::Close);
            });
            Ok(Box::new(Atlas::new(&cc.egui_ctx, Some(control))))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::removal::Mode;
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let id = TEST_SEQ.fetch_add(1, Relaxed);
            let path =
                std::env::temp_dir().join(format!("atlas-ws-{label}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }
        fn canonical(&self) -> PathBuf {
            self.0.canonicalize().expect("canonical temp dir")
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_fixture(tmp: &TempDir) -> PathBuf {
        let root = tmp.canonical();
        std::fs::write(root.join("alpha.bin"), vec![1u8; 8192]).expect("write alpha");
        std::fs::write(root.join("beta.bin"), vec![2u8; 16384]).expect("write beta");
        let sub = root.join("sub");
        std::fs::create_dir(&sub).expect("create sub");
        std::fs::write(sub.join("gamma.bin"), vec![3u8; 4096]).expect("write gamma");
        root
    }

    #[test]
    fn confirmed_removal_updates_job_in_place_without_rescan() {
        let tmp = TempDir::new("confirmed-removal");
        let root = make_fixture(&tmp);
        let ctx = Context::default();
        let mut app = Atlas::new(&ctx, None);
        let d = app.folder(root);
        let mut job = Job::begin(d, None, None);
        job.worker
            .take()
            .expect("worker receiver")
            .recv_timeout(Duration::from_secs(10))
            .expect("scan completed");
        job.sync();

        let data = job.data.clone();
        let before = job.files;
        let start = job.start;
        job.map.zoom = 2.5;
        job.map.open.insert(ROOT, true);

        let mut tree = data.write().expect("lock tree");
        let node = tree.branches[ROOT].nodes[0].clone();
        let file = job.drive.path.join(node.name.as_ref());
        assert!(tree
            .detach(&file, node.identity, node.dir != 0, None)
            .is_some());
        drop(tree);

        app.job = Some(job);
        app.picking = false;
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(None)).expect("send result");
        app.action = Some(ItemDialog::Working(rx, Target::default(), Mode::Erase));

        let _ = ctx.run(
            RawInput {
                screen_rect: Some(rect(0., 0., 1000., 680.)),
                ..Default::default()
            },
            |c| app.render(c),
        );

        let job = app.job.as_ref().expect("job still present");
        assert!(Arc::ptr_eq(&job.data, &data), "must not reallocate/rescan");
        assert_eq!(job.start, start, "scan start timestamp must not change");
        assert!(job.worker.is_none() && !app.picking);
        assert_eq!(job.map.zoom, 2.5);
        assert_eq!(job.map.open.get(&ROOT), Some(&true));
        assert!(job.files < before);
    }

    #[test]
    fn rejected_removal_keeps_map_interactive_without_rescan() {
        let tmp = TempDir::new("rejected-removal");
        let root = make_fixture(&tmp);
        let ctx = Context::default();
        let mut app = Atlas::new(&ctx, None);
        let d = app.folder(root);
        let mut job = Job::begin(d, None, None);
        job.worker
            .take()
            .expect("worker receiver")
            .recv_timeout(Duration::from_secs(10))
            .expect("scan completed");
        job.sync();

        let data = job.data.clone();
        let files = job.files;
        job.map.zoom = 1.7;
        app.job = Some(job);
        app.picking = false;
        app.action = Some(ItemDialog::Error(
            Target::default(),
            Mode::Erase,
            "File in use".into(),
        ));

        for key in [Key::Escape, Key::K] {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 1000., 680.)),
                    events: vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: if key == Key::K {
                            Modifiers::COMMAND
                        } else {
                            Modifiers::NONE
                        },
                    }],
                    ..Default::default()
                },
                |c| app.render(c),
            );
        }

        let job = app.job.as_ref().expect("job present");
        assert!(Arc::ptr_eq(&data, &job.data));
        assert_eq!(job.files, files);
        assert_eq!(job.map.zoom, 1.7);
        assert!(
            !app.live_manual_stale
                && app.action.is_none()
                && job.worker.is_none()
                && app.search.open
        );
    }

    #[test]
    fn workspace_renders_cleanly_at_min_viewport_760x500() {
        let tmp = TempDir::new("min-viewport");
        let root = make_fixture(&tmp);
        let ctx = Context::default();
        let mut app = Atlas::new(&ctx, None);

        // Picker view at 760x500.
        for _ in 0..2 {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 760., 500.)),
                    ..Default::default()
                },
                |c| app.render(c),
            );
        }

        // Active workspace view at 760x500 with completed scan + details + listing open.
        let d = app.folder(root);
        let mut job = Job::begin(d, None, None);
        job.worker
            .take()
            .expect("worker receiver")
            .recv_timeout(Duration::from_secs(10))
            .expect("scan completed");
        job.sync();
        job.details = true;
        app.job = Some(job);
        app.picking = false;
        app.list = Some(Listing::for_dir(ROOT, false));

        for _ in 0..2 {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 760., 500.)),
                    ..Default::default()
                },
                |c| app.render(c),
            );
        }
        assert!(app.job.is_some());
    }
}
