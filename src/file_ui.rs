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
    Working(mpsc::Receiver<Result<(), String>>, Target, Mode),
    Error(Target, Mode, String),
}
pub enum Next {
    Keep,
    Close,
    Replace(FileDialog),
    List(usize),
    Refresh(&'static str),
}
fn row(ui: &mut Ui, label: &str, glyph: &str, danger: bool) -> bool {
    let c = colors(ui.visuals().dark_mode);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::click());
    let selected = resp.hovered() || resp.has_focus();
    let fg = if danger { c.danger } else { c.ink };
    if selected {
        ui.painter().rect_filled(
            r,
            5.,
            if danger {
                if c.dark {
                    rgb(71, 36, 48)
                } else {
                    rgb(254, 227, 228)
                }
            } else {
                c.hover
            },
        );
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
    let fill = if danger { rgb(182, 44, 61) } else { c.accent };
    ui.add(
        Button::new(RichText::new(title).color(WHITE).font(font(14., true)))
            .min_size(vec2(122., 36.))
            .fill(fill)
            .corner_radius(6.),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}
fn path_card(ui: &mut Ui, t: &Target) {
    let c = colors(ui.visuals().dark_mode);
    Frame::NONE
        .fill(c.paper)
        .corner_radius(7.)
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
            Self::Error(..) => Next::Refresh(tr("Rescanning.", "Atualizando o mapa.")),
            Self::Working(..) => Next::Keep,
            _ => Next::Close,
        }
    }
    fn begin(t: Target, mode: Mode) -> Self {
        let (tx, rx) = mpsc::channel();
        let item = t.clone();
        let portuguese = pt();
        std::thread::spawn(move || {
            crate::lang::set(portuguese);
            let _ = tx.send(item.apply(mode));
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
                                tr("Open in Explorer", "Abrir no Explorador")
                            } else {
                                tr("Show in Explorer", "Localizar no Explorador")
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
                            ui.label(tr(
                                "Stop live updates and press F5 to remove items.",
                                "Para remover itens, desative o mapa ao vivo e pressione F5.",
                            ));
                            return;
                        }
                        if row(
                            ui,
                            tr("Recycle Bin unavailable", "Lixeira indisponível"),
                            "trash",
                            false,
                        ) {
                            next = Next::Replace(Self::Confirm(item.clone(), Mode::Trash));
                        }
                        if row(
                            ui,
                            tr("Delete permanently", "Excluir permanentemente"),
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
                if *mode == Mode::Trash {
                    let mut close = false;
                    let response = Modal::new(Id::new("recycle_unavailable"))
                        .frame(
                            Frame::popup(&ctx.style())
                                .inner_margin(22)
                                .corner_radius(12.),
                        )
                        .show(ctx, |ui| {
                            ui.set_width(465.);
                            ui.heading(tr("Recycle Bin unavailable", "Lixeira indisponível"));
                            ui.add_space(11.);
                            path_card(ui, t);
                            ui.add_space(11.);
                            ui.label(crate::removal::recycle::unavailable());
                            ui.add_space(12.);
                            close = ui.button(tr("Close", "Fechar")).clicked();
                        });
                    return if close || response.should_close() {
                        Next::Close
                    } else {
                        Next::Keep
                    };
                }
                let mut cancel = false;
                let mut confirmed = false;
                let r=Modal::new(Id::new("confirm_erase"))
                    .frame(Frame::popup(&ctx.style()).inner_margin(22).corner_radius(12.))
                    .show(ctx,|ui|{
                        ui.set_width(465.);
                        let title=tr("Delete permanently?","Excluir permanentemente?");
                        ui.label(RichText::new(title).font(font(22.,true)).color(c.danger));
                        ui.add_space(11.);
                        path_card(ui,t);
                        ui.add_space(11.);
                        if t.is_dir{
                           ui.label(tr("Includes the scanned contents. Added, missing or replaced entries stop deletion.","Inclui o conteúdo analisado. Entradas novas, ausentes ou substituídas interrompem a exclusão."));
                           ui.add_space(6.);
                        }
                        ui.label(tr("This skips the Recycle Bin and cannot be undone.","O item não passará pela Lixeira. Essa ação não pode ser desfeita."));
                        ui.add_space(17.);
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                           let action=tr("Delete permanently","Excluir permanentemente");
                           confirmed=button_for(ui,action,true);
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
                Ok(Ok(())) => Next::Refresh(if *mode == Mode::Trash {
                    tr("Moved to Recycle Bin", "Item enviado à Lixeira")
                } else {
                    tr("Deleted permanently", "Item excluído permanentemente")
                }),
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
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(if *mode == Mode::Trash {
                                tr("Moving to Recycle Bin…", "Movendo para a Lixeira…")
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
                            tr(
                                "Could not confirm move to Recycle Bin",
                                "Não foi possível confirmar a reciclagem",
                            )
                        } else {
                            tr(
                                "Could not complete deletion",
                                "Não foi possível concluir a exclusão",
                            )
                        });
                        ui.add_space(9.);
                        path_card(ui, t);
                        ui.add_space(9.);
                        ui.label(why.as_str());
                        ui.label(
                            RichText::new(tr(
                                "Closing this message will refresh the map.",
                                "Ao fechar esta mensagem, o mapa será atualizado.",
                            ))
                            .color(c.sub),
                        );
                        ui.add_space(14.);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(tr("Close and rescan", "Fechar e atualizar"))
                                .clicked()
                            {
                                next = Next::Refresh(tr("Rescanning…", "Atualizando o mapa…"));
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
    fn interrupted_worker_or_error_is_refreshed_on_dismissal() {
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
            assert!(matches!(error.dismiss(), Next::Refresh(_)));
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
