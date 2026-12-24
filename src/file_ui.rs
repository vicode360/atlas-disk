use crate::{
    removal::{Mode, Target},
    reveal,
    ui::*,
};
use eframe::egui::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub enum FileDialog {
    Menu { item: Target, dir: usize, at: Pos2 },
    Confirm(Target, Mode),
    Working(mpsc::Receiver<Result<Option<u64>, String>>, Target, Mode),
    Error(Target, Mode, String),
}
pub enum Next {
    Keep,
    Close,
    Replace(FileDialog),
    List(usize),
    Updated(&'static str, Option<u64>),
    Review,
}
fn row(ui: &mut Ui, label: &str, glyph: &str, danger: bool) -> bool {
    let c = colors(ui.visuals().dark_mode);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let selected = resp.hovered() || resp.has_focus();
    let hover_t = ui.ctx().animate_bool_with_time(
        resp.id.with("row_hover"),
        selected,
        ui.style().animation_time.min(0.11),
    );
    let fg = if danger { c.danger } else { c.ink };
    if hover_t > 0.01 {
        let base_bg = if danger {
            if c.dark {
                rgb(68, 30, 38)
            } else {
                rgb(254, 226, 226)
            }
        } else {
            c.hover
        };
        let fill = Color32::from_rgba_unmultiplied(
            base_bg.r(),
            base_bg.g(),
            base_bg.b(),
            (base_bg.a() as f32 * hover_t) as u8,
        );
        ui.painter().rect_filled(r, 6., fill);
    }
    icon(
        ui.painter(),
        Rect::from_center_size(r.left_center() + vec2(17., 0.), Vec2::splat(17.)),
        glyph,
        if danger { fg } else { c.sub },
    );
    label_text(ui.painter(), r.left_center() + vec2(36., -1.), label, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
fn label_text(p: &Painter, at: Pos2, title: &str, col: Color32) {
    label(p, at, Align2::LEFT_CENTER, title, 14., true, col);
}
fn button_for(ui: &mut Ui, title: &str, danger: bool) -> bool {
    let c = colors(ui.visuals().dark_mode);
    let fill = if danger { rgb(220, 38, 38) } else { c.accent };
    ui.add(
        Button::new(RichText::new(title).color(WHITE).font(font(13.5, true)))
            .min_size(vec2(124., 36.))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(32)))
            .corner_radius(8.),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
fn path_card(ui: &mut Ui, t: &Target) {
    let c = colors(ui.visuals().dark_mode);
    Frame::NONE
        .fill(c.raised)
        .stroke(Stroke::new(1.0_f32, c.line))
        .corner_radius(8.)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let full = t.path.display().to_string();
            ScrollArea::vertical().max_height(94.).show(ui, |ui| {
                ui.add(
                    Label::new(RichText::new(&full).font(font(15., true)).color(c.ink))
                        .wrap()
                        .selectable(true),
                );
            });
            ui.add_space(4.);
            if t.bin_container() {
                return;
            }
            let kind = if t.is_dir {
                format!("{}   ·   {}", tr("Folder", "Pasta"), files(t.count))
            } else {
                tr("File", "Arquivo").into()
            };
            ui.label(RichText::new(format!("{kind}   ·   {}", size(t.size))).color(c.sub));
        });
}
impl FileDialog {
    pub fn menu(item: Target, dir: usize, ctx: &Context) -> Self {
        Self::Menu {
            item,
            dir,
            at: ctx
                .pointer_interact_pos()
                .unwrap_or_else(|| ctx.screen_rect().center()),
        }
    }
    pub fn dismiss(&self) -> Next {
        match self {
            Self::Error(..) => Next::Review,
            Self::Working(..) => Next::Keep,
            _ => Next::Close,
        }
    }
    fn begin(t: Target, mode: Mode) -> Self {
        t.progress
            .can_retry
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let item = t.clone();
        let portuguese = pt();
        std::thread::spawn(move || {
            crate::lang::set(portuguese);
            let result = item.apply(mode).map(|()| {
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStrExt;
                    let root = item.path.ancestors().last()?;
                    let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
                    let (mut capacity, mut free) = (0, 0);
                    // SAFETY: terminated root string, independent writable counters.
                    let ok = unsafe {
                        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                            wide.as_ptr(),
                            std::ptr::null_mut(),
                            &mut capacity,
                            &mut free,
                        )
                    };
                    (ok != 0).then(|| capacity.saturating_sub(free))
                }
                #[cfg(target_os = "macos")]
                {
                    crate::workspace::volume_used(&item.path)
                }
            });
            let _ = tx.send(result);
        });
        Self::Working(rx, t, mode)
    }
    pub fn show(&mut self, ctx: &Context, allow_removal: bool) -> Next {
        let c = colors(ctx.style().visuals.dark_mode);
        match self {
            Self::Menu { item, dir, at } => {
                let id = Id::new("context_actions");
                let p = at.clamp(
                    ctx.screen_rect().min + vec2(6., 6.),
                    ctx.screen_rect().max - vec2(297., if *dir > 0 { 272. } else { 234. }),
                );
                let area = Area::new(id)
                    .fixed_pos(p)
                    .order(Order::Foreground)
                    .sense(Sense::hover())
                    .interactable(true);
                let mut next = Next::Keep;
                let response = Modal::new(id)
                    .area(area)
                    .backdrop_color(Color32::TRANSPARENT)
                    .frame(
                        Frame::popup(&ctx.style())
                            .inner_margin(7)
                            .fill(c.panel)
                            .stroke(Stroke::new(1.0_f32, c.line))
                            .corner_radius(10.),
                    )
                    .show(ctx, |ui| {
                        ui.set_width(270.);
                        ui.spacing_mut().item_spacing.y = 2.;
                        let (header, _) = ui.allocate_exact_size(vec2(270., 49.), Sense::hover());
                        let title = item.path.file_name().unwrap_or_default().to_string_lossy();
                        fit(
                            ui.painter(),
                            rect(header.left() + 9., header.top() + 1., 252., 23.),
                            &title,
                            15.,
                            true,
                            c.ink,
                            false,
                        );
                        label(
                            ui.painter(),
                            header.left_bottom() + vec2(9., -4.),
                            Align2::LEFT_BOTTOM,
                            format!(
                                "{}   ·   {}",
                                if item.is_dir {
                                    tr("Folder", "Pasta")
                                } else {
                                    tr("File", "Arquivo")
                                },
                                size(item.size)
                            ),
                            13.,
                            false,
                            c.sub,
                        );
                        ui.separator();
                        if *dir > 0 && row(ui, tr("Browse folder", "Ver conteúdo"), "list", false)
                        {
                            next = Next::List(*dir);
                        }
                        if row(
                            ui,
                            if item.is_dir {
                                #[cfg(windows)]
                                {
                                    tr("Open in Explorer", "Abrir no Explorador")
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    tr("Open in Finder", "Abrir no Finder")
                                }
                            } else {
                                #[cfg(windows)]
                                {
                                    tr("Show in Explorer", "Localizar no Explorador")
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    tr("Show in Finder", "Mostrar no Finder")
                                }
                            },
                            "folder",
                            false,
                        ) {
                            reveal(&item.path, !item.is_dir);
                            next = Next::Close;
                        }
                        if row(ui, tr("Copy path", "Copiar caminho"), "copy", false) {
                            ctx.copy_text(item.path.display().to_string());
                            next = Next::Close;
                        }
                        ui.separator();
                        if !allow_removal {
                            #[cfg(windows)]
                            ui.label(tr(
                                "Finish the scan or stop live updates and refresh with F5.",
                                "Conclua a leitura ou pare o mapa ao vivo e atualize com F5.",
                            ));
                            #[cfg(target_os = "macos")]
                            ui.label(tr(
                                "Finish the scan or stop live updates and refresh with ⌘R.",
                                "Conclua a leitura ou pare o mapa ao vivo e atualize com ⌘R.",
                            ));
                            return;
                        }
                        if !item.in_bin()
                            && row(
                                ui,
                                {
                                    #[cfg(windows)]
                                    {
                                        tr("Move to Recycle Bin", "Mover para a Lixeira")
                                    }
                                    #[cfg(target_os = "macos")]
                                    {
                                        tr("Move to Trash", "Mover para a Lixeira")
                                    }
                                },
                                "trash",
                                false,
                            )
                        {
                            next = Next::Replace(Self::Confirm(item.clone(), Mode::Trash));
                        }
                        if row(
                            ui,
                            if item.bin_container() {
                                #[cfg(windows)]
                                {
                                    tr("Empty my Recycle Bin", "Esvaziar minha Lixeira")
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    tr("Empty Trash", "Esvaziar Lixeira")
                                }
                            } else {
                                tr("Delete permanently", "Excluir permanentemente")
                            },
                            "erase",
                            true,
                        ) {
                            next = Next::Replace(Self::Confirm(item.clone(), Mode::Erase));
                        }
                    });
                if response.should_close() {
                    Next::Close
                } else {
                    next
                }
            }
            Self::Confirm(t, mode) if allow_removal => {
                let erase = *mode == Mode::Erase;
                let mut cancel = false;
                let mut confirmed = false;
                let r=Modal::new(Id::new(("confirm_file",erase)))
                    .frame(Frame::popup(&ctx.style()).inner_margin(22).corner_radius(12.))
                    .show(ctx,|ui|{
                        ui.set_width(465.);
                        let title = if t.bin_container() {
                            #[cfg(windows)]
                            {
                                tr("Empty my Recycle Bin?", "Esvaziar minha Lixeira?")
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr("Empty Trash?", "Esvaziar Lixeira?")
                            }
                        } else if erase {
                            tr("Delete permanently?", "Excluir permanentemente?")
                        } else {
                            #[cfg(windows)]
                            {
                                tr("Move to Recycle Bin?", "Mover para a Lixeira?")
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr("Move to Trash?", "Mover para a Lixeira?")
                            }
                        };
                        ui.label(RichText::new(title).font(font(22.,true)).color(if erase{c.danger}else{c.ink}));
                        ui.add_space(11.);
                        path_card(ui,t);
                        ui.add_space(11.);
                        if t.is_dir && !t.bin_container(){
                           ui.label(tr("Includes the contents of this folder. Close apps that may change them.","Inclui o conteúdo da pasta. Feche apps que possam alterá-lo."));
                           ui.add_space(6.);
                        }
                        let warning = if t.bin_container() {
                            #[cfg(windows)]
                            {
                                tr("Permanently removes your scanned files and folders in the Recycle Bin on this drive. Other accounts and system folders stay intact.","Apaga de vez os seus arquivos e pastas encontrados na Lixeira desta unidade. Preserva as outras contas e as pastas do sistema.")
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr("Permanently removes items in the Trash.","Apaga de vez os itens na Lixeira.")
                            }
                        } else if erase && t.in_bin() {
                            tr("Only this item and its restore record, if present, will be deleted. This cannot be undone.","Só este item e seu registro de restauração, se houver, serão excluídos. Não é possível desfazer.")
                        } else if erase {
                            #[cfg(windows)]
                            {
                                tr("This skips the Recycle Bin and cannot be undone.","O item não passará pela Lixeira. Essa ação não pode ser desfeita.")
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr("This skips the Trash and cannot be undone.","O item não passará pela Lixeira. Essa ação não pode ser desfeita.")
                            }
                        } else {
                            #[cfg(windows)]
                            {
                                tr("You can restore this item from the Recycle Bin. It will still use disk space until removed from the bin.","Você poderá restaurar o item pela Lixeira do Windows. O espaço só será liberado quando ele for excluído de lá.")
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr("You can restore this item from the Trash. It will still use disk space until removed from the Trash.","Você poderá restaurar o item pela Lixeira. O espaço só será liberado quando ele for excluído de lá.")
                            }
                        };
                        ui.label(warning);
                        ui.add_space(17.);
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                           let action = if t.bin_container() {
                               #[cfg(windows)]
                               {
                                   tr("Empty Recycle Bin","Esvaziar Lixeira")
                               }
                               #[cfg(target_os = "macos")]
                               {
                                   tr("Empty Trash","Esvaziar Lixeira")
                               }
                           } else if erase {
                               tr("Delete permanently","Excluir permanentemente")
                           } else {
                               #[cfg(windows)]
                               {
                                   tr("Move to Recycle Bin","Mover para a Lixeira")
                               }
                               #[cfg(target_os = "macos")]
                               {
                                   tr("Move to Trash","Mover para a Lixeira")
                               }
                           };
                           confirmed=button_for(ui,action,erase);
                           cancel=ui.add_sized([95.,36.],Button::new(tr("Cancel","Cancelar"))).clicked();
                        });
                    });
                if cancel || r.should_close() {
                    Next::Close
                } else if confirmed {
                    Next::Replace(Self::begin(t.clone(), *mode))
                } else {
                    Next::Keep
                }
            }
            Self::Confirm(..) => Next::Close,
            Self::Working(rx, t, mode) => match rx.try_recv() {
                Ok(Ok(used)) => Next::Updated(
                    if *mode == Mode::Trash {
                        #[cfg(windows)]
                        {
                            tr("Moved to Recycle Bin", "Item enviado à Lixeira")
                        }
                        #[cfg(target_os = "macos")]
                        {
                            tr("Moved to Trash", "Item enviado à Lixeira")
                        }
                    } else {
                        tr("Deleted permanently", "Item excluído permanentemente")
                    },
                    used,
                ),
                Ok(Err(msg)) => Next::Replace(Self::Error(t.clone(), *mode, msg)),
                Err(mpsc::TryRecvError::Disconnected) => Next::Replace(Self::Error(
                    t.clone(),
                    *mode,
                    tr(
                        "The operation was interrupted.",
                        "A operação foi interrompida.",
                    )
                    .into(),
                )),
                Err(mpsc::TryRecvError::Empty) => {
                    Modal::new(Id::new("working")).show(ctx, |ui| {
                        if t.bin_container() {
                            ui.spinner();
                            #[cfg(windows)]
                            ui.label(tr("Emptying your Recycle Bin…", "Esvaziando sua Lixeira…"));
                            #[cfg(target_os = "macos")]
                            ui.label(tr("Emptying Trash…", "Esvaziando Lixeira…"));
                            return;
                        }
                        if *mode == Mode::Erase && t.is_dir && t.count > 0 {
                            use std::sync::atomic::Ordering::Relaxed;
                            let total = t.count as usize;
                            let checked = t.progress.checked.load(Relaxed);
                            let removed = t.progress.deleted.load(Relaxed);
                            let (title, count) = if checked < total {
                                (tr("Checking files", "Verificando arquivos"), checked)
                            } else {
                                (tr("Deleting files", "Excluindo arquivos"), removed)
                            };
                            ui.set_width(320.);
                            ui.label(format!("{title}   {count} / {total}"));
                            ui.add(ProgressBar::new(count as f32 / total as f32));
                            return;
                        }
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(if *mode == Mode::Trash {
                                #[cfg(windows)]
                                {
                                    tr("Moving to Recycle Bin…", "Movendo para a Lixeira…")
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    tr("Moving to Trash…", "Movendo para a Lixeira…")
                                }
                            } else {
                                tr("Deleting permanently…", "Excluindo permanentemente…")
                            });
                        });
                    });
                    ctx.request_repaint_after(Duration::from_millis(60));
                    Next::Keep
                }
            },
            Self::Error(t, mode, why) => {
                let mut next = Next::Keep;
                let r = Modal::new(Id::new("operation_error"))
                    .frame(Frame::popup(&ctx.style()).inner_margin(20))
                    .show(ctx, |ui| {
                        ui.set_width(464.);
                        ui.heading(if *mode == Mode::Trash {
                            #[cfg(windows)]
                            {
                                tr(
                                    "Could not confirm move to Recycle Bin",
                                    "Não foi possível confirmar a reciclagem",
                                )
                            }
                            #[cfg(target_os = "macos")]
                            {
                                tr(
                                    "Could not move to Trash",
                                    "Não foi possível mover para a Lixeira",
                                )
                            }
                        } else {
                            tr("Deletion stopped", "Exclusão interrompida")
                        });
                        ui.add_space(9.);
                        path_card(ui, t);
                        ui.add_space(9.);
                        ui.label(why.as_str());
                        ui.add_space(14.);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let retry = allow_removal
                                && *mode == Mode::Erase
                                && t.progress
                                    .can_retry
                                    .load(std::sync::atomic::Ordering::Relaxed);
                            let close = if retry {
                                tr("Cancel", "Cancelar")
                            } else {
                                tr("Close", "Fechar")
                            };
                            if ui.add_sized([105., 34.], Button::new(close)).clicked() {
                                next = Next::Review;
                            } else if retry
                                && button_for(ui, tr("Try again", "Tentar novamente"), false)
                            {
                                // Retry the exact confirmed target, with all identity and
                                // open-file checks. Never reselect by path.
                                next = Next::Replace(Self::begin(t.clone(), *mode));
                            }
                        });
                    });
                if r.should_close() {
                    self.dismiss()
                } else {
                    next
                }
            }
        }
    }
}
pub fn notice(ctx: &Context, msg: &str, t: Instant) {
    if t.elapsed() >= Duration::from_secs(4) {
        return;
    }
    let c = colors(ctx.style().visuals.dark_mode);
    Area::new(Id::new("file_notice"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0., -56.))
        .order(Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            Frame::popup(ui.style())
                .fill(c.panel)
                .inner_margin(Margin::symmetric(15, 9))
                .corner_radius(8.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                        icon(ui.painter(), icon_r, "check", c.blue);
                        ui.label(RichText::new(msg).font(font(15., true)));
                    });
                });
        });
    ctx.request_repaint_after(Duration::from_secs(4).saturating_sub(t.elapsed()));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn render(ctx: &Context, d: &mut FileDialog, events: Vec<Event>) -> Next {
        let mut result = Next::Keep;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(rect(0., 0., 700., 470.)),
                events,
                ..Default::default()
            },
            |ctx| {
                result = d.show(ctx, true);
            },
        );
        result
    }
    #[test]
    fn interruption_reports_error_without_forcing_a_rescan() {
        let ctx = Context::default();
        fonts(&ctx);
        for disconnect in [false, true] {
            let (tx, rx) = mpsc::channel();
            if !disconnect {
                tx.send(Err("synthetic failure".into())).unwrap();
            }
            drop(tx);
            let mut working = FileDialog::Working(rx, Target::default(), Mode::Erase);
            assert!(matches!(working.dismiss(), Next::Keep));
            let Next::Replace(error) = render(&ctx, &mut working, vec![]) else {
                panic!("expected interruption report");
            };
            assert!(matches!(error.dismiss(), Next::Review));
        }
    }
    #[test]
    fn menu_routes_separately_and_escape_cancels_both() {
        for (dir, y, mode) in [
            (1, 200., Mode::Trash),
            (1, 236., Mode::Erase),
            (0, 162., Mode::Trash),
            (0, 200., Mode::Erase),
        ] {
            let ctx = Context::default();
            fonts(&ctx);
            let t = Target {
                path: "fixture".into(),
                id: 0,
                is_dir: dir != 0,
                size: 1024,
                count: 1,
                tree: Default::default(),
                progress: Default::default(),
            };
            let mut d = FileDialog::Menu {
                item: t,
                dir,
                at: pos2(10., 10.),
            };
            let pos = pos2(85., y);
            for _ in 0..4 {
                render(&ctx, &mut d, vec![Event::PointerMoved(pos)]);
            }
            let click = |pressed| {
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]
            };
            render(&ctx, &mut d, click(true));
            let Next::Replace(mut modal) = render(&ctx, &mut d, click(false)) else {
                panic!("expected confirmation, dir={dir}, y={y}")
            };
            assert!(matches!(modal,FileDialog::Confirm(_,m) if m==mode));
            for _ in 0..2 {
                render(&ctx, &mut modal, vec![]);
            }
            let esc = Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            assert!(matches!(render(&ctx, &mut modal, vec![esc]), Next::Close));
        }
    }
}
