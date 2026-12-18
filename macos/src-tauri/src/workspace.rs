//! Native map workspace. Both platforms use the same Map, not a WebView renderer.
use crate::{
    duplicates::Duplicates,
    map::{self, Action, Layer, Map},
    scan::{self, Shared, Stats, ROOT},
    search::{self, Search},
    ui::{self, tr, Drive, Pick},
};
use eframe::egui::*;
use notify::{RecursiveMode, Watcher};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

fn tools(action: &str) {
    let _ = writeln!(std::io::stdout().lock(), "{action}");
}

fn volume_space(path: &Path) -> (u64, u64) {
    let Ok(p) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return (0, 0);
    };
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: p is NUL terminated, the buffer is sized for statvfs and
    // initialized by the OS only on a successful call.
    let v = unsafe {
        if libc::statvfs(p.as_ptr(), info.as_mut_ptr()) != 0 {
            return (0, 0);
        }
        info.assume_init()
    };
    let unit = v.f_frsize as u64;
    let capacity = (v.f_blocks as u64).saturating_mul(unit);
    (
        capacity,
        capacity.saturating_sub((v.f_bavail as u64).saturating_mul(unit)),
    )
}

fn drives() -> Vec<Drive> {
    let mut out = Vec::new();
    let mut add = |p: PathBuf, title: String| {
        if let Ok(path) = p.canonicalize() {
            if path.is_dir() && !out.iter().any(|d: &Drive| d.path == path) {
                let (capacity, used) = volume_space(&path);
                out.push(Drive {
                    path,
                    title,
                    capacity,
                    used,
                });
            }
        }
    };
    if let Some(home) = dirs::home_dir() {
        add(home, tr("Home folder", "Pasta pessoal").into());
    }
    add("/System/Volumes/Data".into(), "Macintosh HD · Data".into());
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                add(e.path(), e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    out
}

struct Work {
    result: mpsc::Receiver<Arc<Shared>>,
    stats: Arc<Stats>,
}
impl Drop for Work {
    fn drop(&mut self) {
        self.stats.cancel.store(true, Relaxed)
    }
}
struct Target {
    fresh: bool,
    path: PathBuf,
    identity: u64,
    dir: usize,
    size: u64,
    pos: Pos2,
    confirm: bool,
}
struct Atlas {
    cache: crate::cache::Cache,
    history: crate::history::History,
    drives: Vec<Drive>,
    source: Option<Drive>,
    choosing: bool,
    job: Option<Work>,
    data: Arc<Shared>,
    map: Map,
    animate: bool,
    layers: bool,
    search: Search,
    duplicates: Duplicates,
    list: Option<usize>,
    filter: String,
    menu: Option<Target>,
    message: String,
    large: Option<Vec<(u64, usize, usize)>>,
    live: bool,
    watcher: Option<notify::RecommendedWatcher>,
    changed: Arc<AtomicBool>,
    last: Instant,
    revision: usize,
    control: mpsc::Receiver<String>,
}

impl Atlas {
    fn new(ctx: &Context) -> Self {
        ui::fonts(ctx);
        crate::lang::load();
        let (send, control) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            for s in std::io::stdin().lock().lines().map_while(Result::ok) {
                if send.send(s).is_err() {
                    return;
                }
                wake.request_repaint();
            }
            wake.send_viewport_cmd(ViewportCommand::Close);
        });
        let reduced = Command::new("/usr/bin/defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .output()
            .is_ok_and(|r| r.stdout.starts_with(b"1"));
        Self {
            cache: Default::default(),
            history: Default::default(),
            drives: drives(),
            source: None,
            choosing: true,
            job: None,
            data: Arc::default(),
            map: Map::default(),
            animate: !reduced,
            layers: false,
            search: Search::default(),
            duplicates: Duplicates::default(),
            list: None,
            filter: String::new(),
            menu: None,
            message: String::new(),
            large: None,
            live: false,
            watcher: None,
            changed: Arc::default(),
            last: Instant::now(),
            revision: 0,
            control,
        }
    }
    fn watch(&mut self, ctx: &Context) {
        self.watcher = None;
        self.changed = Arc::default();
        let Some(src) = self.source.as_ref().filter(|_| self.live) else {
            return;
        };
        let dirty = self.changed.clone();
        let ctx = ctx.clone();
        let watch = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| !e.kind.is_access()) {
                dirty.store(true, Relaxed);
                ctx.request_repaint();
            }
        })
        .and_then(|mut w| {
            w.watch(&src.path, RecursiveMode::Recursive)?;
            Ok(w)
        });
        match watch {
            Ok(w) => self.watcher = Some(w),
            Err(e) => {
                self.live = false;
                self.message = e.to_string()
            }
        }
    }
    fn start(&mut self, ctx: &Context, drive: Drive) {
        let root = drive.path.clone();
        if self.source.as_ref().is_none_or(|s| s.path != root) {
            self.list = None;
            self.large = None;
            self.duplicates = Default::default();
            self.search.close();
            self.history.open = false;
            let old = std::mem::take(&mut self.data);
            std::thread::spawn(move || drop(old));
            self.map = Map::default();
            self.source = Some(drive);
            self.watch(ctx);
        }
        self.choosing = false;
        self.changed.store(false, Relaxed);
        self.menu = None;
        let (tx, result) = mpsc::channel();
        let stats = Arc::new(Stats::default());
        self.job = Some(Work {
            result,
            stats: stats.clone(),
        });
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let t = Arc::new(Shared::default());
            scan::scan(&root, &stats, 1, &t);
            let _ = tx.send(t);
            wake.request_repaint();
        });
    }
    fn rescan(&mut self, ctx: &Context) {
        if let Some(d) = self.source.clone() {
            self.start(ctx, d)
        }
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(action) = self.control.try_recv() {
            if action == "focus" {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus)
            }
            if action == "quit" {
                ctx.send_viewport_cmd(ViewportCommand::Close)
            }
        }
        let Some(work) = &self.job else {
            if self.live
                && self.changed.load(Relaxed)
                && !self.choosing
                && self.menu.is_none()
                && !self.search.open
                && self.list.is_none()
                && self.large.is_none()
                && !self.history.open
                && !self.duplicates.open
            {
                if self.last.elapsed() > Duration::from_secs(4) {
                    self.rescan(ctx)
                } else {
                    ctx.request_repaint_after(Duration::from_millis(500))
                }
            }
            return;
        };
        let count = work.stats.processed.load(Relaxed);
        let result = match work.result.try_recv() {
            Ok(t) => Some(t),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(120));
                self.message = format!(
                    "{} · {}",
                    tr("Scanning", "Analisando"),
                    ui::group(count as u64)
                );
                return;
            }
            Err(_) => None,
        };
        let errors = work.stats.errors.load(Relaxed);
        let skipped = work.stats.skipped.load(Relaxed);
        self.job = None;
        self.last = Instant::now();
        let Some(data) = result.filter(|t| t.read().is_ok_and(|t| t.complete)) else {
            self.message = tr(
                "Could not read this location",
                "Não foi possível ler esta pasta",
            )
            .into();
            return;
        };
        let mut next = Map::default();
        let old = self.data.read().unwrap();
        let tree = data.read().unwrap();
        if old.anchor == tree.anchor {
            next.reconnect_view(&self.map, &old, self.animate)
        }
        next.reference = search::reference_time();
        next.snapshot(&tree);
        self.message = format!(
            "{} · {} · {} {} · {} {}",
            tr("Done", "Concluída"),
            ui::files(tree.files),
            errors,
            tr("errors", "erros"),
            skipped,
            tr("skipped", "ignorados")
        );
        drop(old);
        drop(tree);
        self.map = next;
        self.duplicates.discard();
        self.search.close();
        self.list = None;
        self.menu = None;
        self.large = None;
        self.revision += 1;
        let old = std::mem::replace(&mut self.data, data);
        std::thread::spawn(move || drop(old));
    }
    fn target(&mut self, ctx: &Context, d: usize, s: usize) {
        let Some(src) = &self.source else { return };
        let t = self.data.read().unwrap();
        if let Some(n) = t.branches.get(d).and_then(|b| b.nodes.get(s)) {
            self.menu = Some(Target {
                fresh: true,
                path: map::path_of(&t, &src.path, d).join(&*n.name),
                identity: n.identity,
                dir: n.dir,
                size: n.size,
                pos: ctx
                    .pointer_latest_pos()
                    .unwrap_or(ctx.screen_rect().center()),
                confirm: false,
            });
        }
    }
    fn action(&mut self, ctx: &Context, a: Action) {
        match a {
            Action::Toggle(d, on) => {
                self.map.toggle(d, on, self.animate);
                self.map.snapshot(&self.data.read().unwrap());
                ctx.request_repaint();
            }
            Action::List(d) => self.list = Some(d),
            Action::Menu(d, i) | Action::File(d, i) => self.target(ctx, d, i),
            Action::Pick(d, i, m) => self.search.pick_map((d, i), m),
        }
    }
    fn context_menu(&mut self, ctx: &Context) {
        let Some(mut item) = self.menu.take() else {
            return;
        };
        let path = &item.path;
        let mut close = false;
        let mut refresh = false;
        let mut keep = true;
        let resp = Window::new("atlas.item")
            .title_bar(false)
            .resizable(false)
            .fixed_pos(item.pos)
            .constrain(true)
            .show(ctx, |ui| {
                ui.set_width(260.);
                ui.strong(path.file_name().unwrap_or_default().to_string_lossy());
                ui.label(ui::size(item.size));
                ui.separator();
                if item.confirm {
                    ui.label(tr(
                        "Move this item to the Trash?",
                        "Mover este item para a Lixeira?",
                    ));
                    ui.colored_label(
                        ui::colors(ui.visuals().dark_mode).danger,
                        path.display().to_string(),
                    );
                    if ui.button(tr("Cancel", "Cancelar")).clicked() {
                        close = true
                    }
                    if ui
                        .button(tr("Move to Trash", "Mover para a Lixeira"))
                        .clicked()
                    {
                        let ok = self
                            .data
                            .read()
                            .unwrap()
                            .anchor
                            .as_ref()
                            .is_some_and(|a| a.matches(path, item.identity));
                        if ok && trash_allowed(path) {
                            match trash::delete(path) {
                                Ok(()) => refresh = true,
                                Err(e) => self.message = e.to_string(),
                            }
                        } else {
                            self.message =
                                tr("Item changed or protected", "Item alterado ou protegido").into()
                        }
                        close = true;
                    }
                    return;
                }
                if item.dir > 0 && ui.button(tr("Browse folder", "Explorar pasta")).clicked() {
                    self.list = Some(item.dir);
                    close = true
                }
                if ui
                    .button(tr("Show in Finder", "Mostrar no Finder"))
                    .clicked()
                {
                    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
                    close = true
                }
                if ui.button(tr("Copy path", "Copiar caminho")).clicked() {
                    ctx.copy_text(path.display().to_string());
                    close = true
                }
                ui.separator();
                if ui
                    .add_enabled(
                        trash_allowed(path),
                        Button::new(tr("Move to Trash…", "Mover para a Lixeira…")),
                    )
                    .clicked()
                {
                    item.confirm = true
                }
                if ui.button(tr("Close", "Fechar")).clicked() {
                    close = true
                }
            });
        if let Some(w) = resp {
            keep = !w.response.clicked_elsewhere() || ctx.input(|i| i.pointer.secondary_clicked())
        }
        keep |= item.fresh;
        item.fresh = false;
        if keep && !close && !ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.menu = Some(item)
        }
        if refresh {
            self.rescan(ctx)
        }
    }
    fn file_list(&mut self, ctx: &Context) {
        if self.large.is_none() && self.list.is_none() {
            return;
        }
        let d = self.list.unwrap_or(ROOT);
        let mut open = true;
        let mut hit = None;
        let mut next = None;
        let t = self.data.read().unwrap();
        let Some(b) = t.branches.get(d) else { return };
        let large = self.large.as_ref();

        Window::new(if large.is_some() {
            tr("Large files", "Arquivos grandes")
        } else {
            tr("Contents", "Conteúdo")
        })
        .id(Id::new("files"))
        .open(&mut open)
        .default_width(540.)
        .show(ctx, |ui| {
            if large.is_none() {
                if let Some((parent, _)) = b.parent {
                    if ui
                        .button(tr("↑ Parent folder", "↑ Pasta anterior"))
                        .clicked()
                    {
                        next = Some(parent)
                    }
                }
                if let Some(src) = &self.source {
                    ui.label(map::path_of(&t, &src.path, d).display().to_string());
                }
            }
            let field = ui.add(
                TextEdit::singleline(&mut self.filter)
                    .hint_text(tr("Filter names", "Filtrar nomes"))
                    .desired_width(f32::INFINITY),
            );
            if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
                field.request_focus();
            }
            let query = self.filter.trim().to_lowercase();
            let entry = |i: usize| large.map_or((d, i), |a| (a[i].1, a[i].2));
            let count = large.map_or(b.nodes.len(), Vec::len);
            let matches = (!query.is_empty()).then(|| {
                (0..count)
                    .filter(|i| {
                        let (dir, slot) = entry(*i);
                        t.branches[dir].nodes[slot]
                            .name
                            .to_lowercase()
                            .contains(&query)
                    })
                    .collect::<Vec<_>>()
            });
            let len = matches.as_ref().map_or(count, Vec::len);
            ScrollArea::vertical()
                .max_height(410.)
                .show_rows(ui, 28., len, |ui, range| {
                    for i in range {
                        let (dir, slot) = entry(matches.as_ref().map_or(i, |v| v[i]));
                        let n = &t.branches[dir].nodes[slot];
                        ui.horizontal(|ui| {
                            ui.label(ui::size(n.size));
                            let row = ui.selectable_label(false, &*n.name);
                            if row.clicked() && n.dir > 0 {
                                next = Some(n.dir)
                            } else if row.clicked() || row.secondary_clicked() {
                                hit = Some((dir, slot))
                            }
                        });
                    }
                });
        });
        drop(t);
        if !open {
            self.large = None;
            self.list = None
        }
        if !open || next.is_some() {
            self.filter.clear();
        }
        if let Some(dir) = next {
            self.list = Some(dir)
        }
        if let Some((d, i)) = hit {
            self.target(ctx, d, i)
        }
    }

    fn header(&mut self, ui: &mut Ui, ctx: &Context) {
        let c = ui::colors(ui.visuals().dark_mode);
        let w = ui.available_width();
        let p = ui.painter();
        ui::icon(p, ui::rect(16., 16., 22., 22.), "brand", c.blue);
        ui::label(
            p,
            pos2(47., 26.),
            Align2::LEFT_CENTER,
            "Atlas",
            18.,
            true,
            c.ink,
        );
        p.vline(111., 16. ..=38., Stroke::new(1.0_f32, c.line));
        if let Some(src) = &self.source {
            let total = self.data.read().unwrap().size;
            ui::fit(
                p,
                ui::rect(128., 10., w - 515., 34.),
                &format!("{}   {}", src.title, ui::size(total)),
                14.,
                true,
                c.ink,
                false,
            );
        }
        if ui::tool(
            ui,
            ui::rect(w - 370., 9., 36., 36.),
            "search",
            tr("Search", "Buscar"),
        ) {
            self.search.open()
        }
        if ui::tool(
            ui,
            ui::rect(w - 332., 9., 36., 36.),
            "list",
            tr("Contents", "Conteúdo"),
        ) {
            self.large = None;
            self.list = Some(ROOT)
        }
        if ui::tool(
            ui,
            ui::rect(w - 294., 9., 36., 36.),
            if self.job.is_some() {
                "stop"
            } else {
                "refresh"
            },
            tr("Refresh or stop", "Atualizar ou parar"),
        ) {
            if self.job.take().is_some() {
                self.changed.store(false, Relaxed);
                self.message = tr("Stopped", "Interrompida").into()
            } else {
                self.rescan(ctx)
            }
        }
        if ui::tool(
            ui,
            ui::rect(w - 256., 9., 36., 36.),
            "info",
            tr("Layers and live updates", "Camadas e atualizações"),
        ) {
            self.layers = !self.layers
        }
        if ui::tool(ui, ui::rect(w - 218., 9., 36., 36.), "language", "EN / PT") {
            crate::lang::toggle();
            self.map.relabel()
        }
        if ui::switch_theme(ui, ui::rect(w - 180., 9., 36., 36.), c.dark) {
            ui::apply_theme(ctx, !c.dark);
            if let Some(p) = ui::settings_path() {
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(p, if c.dark { "light" } else { "dark" });
            }
        }
        if ui::button(
            ui,
            ui::rect(w - 138., 10., 124., 34.),
            "drive",
            tr("New scan", "Nova análise"),
            true,
        ) {
            self.choosing = true;
            self.drives = drives();
            self.menu = None;
        }
    }
}
impl eframe::App for Atlas {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        let c = ui::colors(ctx.style().visuals.dark_mode);
        TopBottomPanel::top("header")
            .frame(Frame::NONE.fill(c.panel))
            .exact_height(54.)
            .show(ctx, |ui| self.header(ui, ctx));
        TopBottomPanel::top("actions")
            .frame(
                Frame::NONE
                    .fill(c.panel)
                    .inner_margin(Margin::symmetric(10, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().button_padding = vec2(8., 5.);
                    if ui
                        .selectable_label(
                            !self.choosing && !self.duplicates.open && self.large.is_none(),
                            tr("Map", "Mapa"),
                        )
                        .clicked()
                    {
                        self.choosing = self.source.is_none();
                        self.list = None;
                        self.large = None;
                        self.duplicates.open = false;
                        self.history.open = false;
                        self.search.close()
                    }
                    let complete = self.data.read().unwrap().complete;
                    ui.add_enabled_ui(complete, |ui| {
                        if ui.button(tr("Large files", "Arquivos grandes")).clicked() {
                            let t = self.data.read().unwrap();
                            let mut rows = std::collections::BinaryHeap::new();
                            for (d, b) in t.branches.iter().enumerate() {
                                for (slot, n) in b.nodes.iter().enumerate() {
                                    if n.dir == 0 && n.size > 0 {
                                        let row = std::cmp::Reverse((n.size, d, slot));
                                        if rows.len() < 1000 {
                                            rows.push(row);
                                        } else if rows.peek().is_some_and(|min| *min > row) {
                                            rows.pop();
                                            rows.push(row);
                                        }
                                    }
                                }
                            }
                            self.filter.clear();
                            self.large =
                                Some(rows.into_sorted_vec().into_iter().map(|r| r.0).collect());
                            self.list = None;
                            self.choosing = false;
                            self.duplicates.open = false
                        }
                        if ui.button(tr("History", "Histórico")).clicked() {
                            self.history.open = true;
                            self.choosing = false;
                        }
                        if ui.button(tr("Duplicates", "Duplicados")).clicked() {
                            self.choosing = false;
                            self.duplicates.open = true;
                            self.large = None;
                            self.list = None
                        }
                    });
                    ui.separator();
                    for (title, key) in [
                        (tr("Cleanup", "Limpeza"), "cleanup"),
                        (tr("Developer", "Desenvolvedor"), "developer"),
                        (tr("Applications", "Aplicativos"), "uninstaller"),
                        (tr("Settings", "Ajustes"), "settings"),
                    ] {
                        if ui.button(title).clicked() {
                            tools(key)
                        }
                    }
                });
            });
        TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.job.is_some() {
                    ui.spinner();
                } else {
                    ui.colored_label(Color32::from_rgb(82, 216, 170), "●");
                }
                ui.label(&self.message);
                if self.live {
                    ui.label(tr("Live", "Ao vivo"));
                }
            });
        });
        CentralPanel::default().frame(Frame::NONE.fill(c.paper).inner_margin(Margin::symmetric(8,1))).show(ctx,|ui|{
            if self.choosing{
                if let Some(choice)=ui::chooser(ui,&self.drives,self.source.is_some()){
                    match choice{
                        Some(Pick::Disk(d))=>self.start(ctx,d),
                        Some(Pick::Folder)=>{
                            if let Some(path)=rfd::FileDialog::new().pick_folder().and_then(|p|p.canonicalize().ok()){
                                self.start(ctx,Drive{title:path.display().to_string(),path,..Default::default()})
                            }
                        },
                        None=>self.choosing=false,
                    }
                }
            }else{
                let actual=self.data.read().unwrap().size;
                if actual>0{
                    let r=ui.max_rect();
                    self.map.draw(ui,r,actual,false,self.animate,self.search.open.then_some(&self.search));
                    if let Some(a)=self.map.hit.take(){self.action(ctx,a)}
                }else{
                    ui.centered_and_justified(|ui|ui.label(if self.job.is_some(){tr("Scanning…","Analisando…")}else{tr("No allocated files found. Check access or choose another folder.","Sem arquivos alocados. Verifique o acesso ou escolha outra pasta.")}));
                }
            }
        });
        if self.layers {
            let mut visible = true;
            Window::new(tr("Map options", "Opções do mapa"))
                .open(&mut visible)
                .show(ctx, |ui| {
                    for layer in Layer::ALL {
                        ui.radio_value(&mut self.map.layer, layer, layer.label());
                    }
                    self.map.layer.legend(ui);
                    ui.checkbox(&mut self.animate, tr("Animations", "Animações"));
                    if ui
                        .checkbox(
                            &mut self.live,
                            tr(
                                "Refresh after filesystem changes",
                                "Atualizar após mudanças no disco",
                            ),
                        )
                        .changed()
                    {
                        self.watch(ctx)
                    }
                });
            self.layers = visible;
        }
        if self.choosing {
            return;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F))
            && self.list.is_none()
            && self.large.is_none()
        {
            self.list = Some(ROOT)
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::K)) {
            self.search.open()
        }
        if let Some(src) = &self.source {
            self.search
                .update(ctx, &self.data, self.map.reference, (self.revision, false));
            if self.search.open {
                self.search.show(
                    ctx,
                    &self.data,
                    &src.path,
                    self.map.reference,
                    self.job.is_some(),
                )
            }
            self.duplicates
                .show(ctx, &self.data, &src.path, self.job.is_none());
        }
        let anchor = self.data.read().unwrap().anchor.clone();
        self.history.show(
            ctx,
            &self.cache,
            anchor
                .as_ref()
                .filter(|_| self.job.is_none())
                .map(|a| (&self.data, a, 0)),
        );
        self.file_list(ctx);
        self.context_menu(ctx);
    }
}

// Restrict general-purpose Trash to ordinary personal documents. System and
// developer cleanup use the existing, more specific Macleaner review flows.
fn trash_allowed(path: &Path) -> bool {
    let Some(home) = dirs::home_dir().and_then(|h| h.canonicalize().ok()) else {
        return false;
    };
    [
        "Desktop",
        "Documents",
        "Downloads",
        "Movies",
        "Music",
        "Pictures",
    ]
    .iter()
    .any(|dir| {
        let base = home.join(dir);
        path != base
            && path.strip_prefix(base).is_ok_and(|rest| {
                rest.components().all(|part| {
                    let s = part.as_os_str().to_string_lossy().to_lowercase();
                    !s.starts_with('.') && !s.ends_with(".app") && !s.ends_with(".photoslibrary")
                })
            })
    })
}
pub fn run() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1100., 750.])
            .with_min_inner_size([755., 505.]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Atlas",
        opts,
        Box::new(|cc| Ok(Box::new(Atlas::new(&cc.egui_ctx)))),
    )
}
