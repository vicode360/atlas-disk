use eframe::egui::*;
use std::{path::PathBuf, ptr::null_mut};
use windows_sys::Win32::Storage::FileSystem::*;
pub const INK: Color32 = rgb(20, 37, 65);
pub const SUB: Color32 = rgb(75, 96, 125);
pub const BLUE: Color32 = rgb(29, 87, 208);
pub const PAPER: Color32 = rgb(244, 247, 252);
pub const LINE: Color32 = rgb(202, 215, 234);
pub const WHITE: Color32 = Color32::WHITE;
pub const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
pub fn fonts(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let mut fallback = f.families[&FontFamily::Proportional].clone();
    if let Ok(b) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        f.font_data
            .insert("Segoe".into(), FontData::from_owned(b).into());
        fallback.insert(0, "Segoe".into());
        f.families
            .insert(FontFamily::Proportional, fallback.clone());
    }
    if let Ok(b) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf") {
        f.font_data
            .insert("Semibold".into(), FontData::from_owned(b).into());
        fallback.insert(0, "Semibold".into());
    }
    f.families
        .insert(FontFamily::Name("strong".into()), fallback);
    ctx.set_fonts(f);
    ctx.style_mut(|s| {
        s.visuals = Visuals::light();
        s.visuals.panel_fill = PAPER;
        s.visuals.window_fill = WHITE;
        s.visuals.override_text_color = Some(INK);
        s.visuals.selection.bg_fill = rgb(187, 215, 255);
        s.spacing.button_padding = vec2(12., 7.);
        s.interaction.tooltip_delay = 0.32;
        s.text_styles.insert(TextStyle::Heading, font(18., true));
        s.text_styles.insert(TextStyle::Body, font(14., false));
        s.text_styles.insert(TextStyle::Button, font(14., true));
        s.visuals.widgets.noninteractive.bg_fill = rgb(234, 241, 252);
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        s.visuals.widgets.inactive.weak_bg_fill = rgb(232, 240, 255);
        s.visuals.widgets.hovered.weak_bg_fill = rgb(215, 230, 255);
        s.visuals.window_corner_radius = CornerRadius::same(10);
        s.visuals.window_stroke = Stroke::new(1.0_f32, LINE);
        s.spacing.window_margin = Margin::same(14);
    });
}
pub fn font(size: f32, bold: bool) -> FontId {
    if bold {
        FontId::new(size, FontFamily::Name("strong".into()))
    } else {
        FontId::proportional(size)
    }
}
pub fn label(
    p: &Painter,
    at: Pos2,
    a: Align2,
    s: impl ToString,
    pt: f32,
    bold: bool,
    c: Color32,
) -> Rect {
    p.text(at, a, s.to_string(), font(pt, bold), c)
}
pub fn fit(p: &Painter, r: Rect, s: &str, pt: f32, bold: bool, c: Color32, center: bool) {
    if r.width() < 8. || r.height() < pt {
        return;
    }
    let mut job = text::LayoutJob::simple_singleline(s.to_string(), font(pt, bold), c);
    job.wrap.max_width = r.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = p.layout_job(job);
    let x = if center {
        r.center().x - g.size().x / 2.
    } else {
        r.left()
    };
    p.with_clip_rect(r)
        .galley(pos2(x, r.center().y - g.size().y / 2.), g, c);
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn border(p: &Painter, r: Rect, round: u8, c: Color32) {
    p.rect_stroke(r, round, Stroke::new(1.0_f32, c), StrokeKind::Inside);
}
pub fn size(n: u64) -> String {
    let mut f = n as f64;
    for u in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if f < 1024. || u == "PB" {
            let a = if u == "B" || f >= 1000. {
                format!("{f:.0}")
            } else if f < 1.0 {
                format!("{f:.2}")
            } else {
                format!("{f:.1}")
            };
            return format!("{} {u}", a.trim_end_matches(".0").replace('.', ","));
        }
        f /= 1024.;
    }
    unreachable!()
}
pub fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return "—".into();
    }
    let pct = 100. * part as f64 / total as f64;
    if part > 0 && pct < 0.1 {
        return "<0,1%".into();
    }
    if part < total && pct >= 99.95 {
        return ">99,9%".into();
    }
    format!(
        "{}%",
        format!("{pct:.1}").trim_end_matches(".0").replace('.', ",")
    )
}
pub fn group(n: u64) -> String {
    let mut s = n.to_string();
    let mut i = s.len();
    while i > 3 {
        i -= 3;
        s.insert(i, '.');
    }
    s
}
pub fn icon(p: &Painter, r: Rect, name: &str, c: Color32) {
    let a = |x: f32, y: f32| r.min + vec2(x * r.width() / 24., y * r.height() / 24.);
    let l = Stroke::new(1.6_f32, c);
    let path = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| a(x, y)).collect(), l));
    };
    match name {
        "brand" => {
            for (x, y, w, h, col) in [
                (0., 0., 10., 24., BLUE),
                (12., 0., 12., 10., rgb(85, 150, 255)),
                (12., 12., 12., 12., rgb(31, 61, 134)),
            ] {
                p.rect_filled(Rect::from_min_max(a(x, y), a(x + w, y + h)), 2., col);
            }
        }
        "drive" => {
            path(&[(2., 14.), (5., 5.), (19., 5.), (22., 14.)]);
            p.rect_stroke(
                Rect::from_min_max(a(2., 13.), a(22., 20.)),
                2.,
                l,
                StrokeKind::Middle,
            );
            p.circle_filled(a(6., 16.5), 1.4, c);
            path(&[(14., 16.5), (19., 16.5)]);
        }
        "folder" => path(&[
            (2., 6.),
            (2., 4.),
            (9., 4.),
            (12., 7.),
            (22., 7.),
            (22., 20.),
            (2., 20.),
            (2., 6.),
        ]),
        "arrow" => {
            path(&[(4., 12.), (20., 12.)]);
            path(&[(13., 5.), (20., 12.), (13., 19.)]);
        }
        "refresh" => {
            let pts: Vec<_> = (0..30)
                .map(|i| {
                    let t = -0.7 + i as f32 * 0.181;
                    a(12. + 8. * t.cos(), 12. + 8. * t.sin())
                })
                .collect();
            p.add(Shape::line(pts, l));
            path(&[(19., 1.), (19., 8.), (12., 8.)]);
        }
        "stop" => {
            p.rect_filled(Rect::from_min_max(a(5., 5.), a(19., 19.)), 2., c);
        }
        "open" => path(&[(5., 9.), (12., 16.), (19., 9.)]),
        "close" => path(&[(9., 5.), (16., 12.), (9., 19.)]),
        "list" => {
            for y in [5., 12., 19.] {
                path(&[(3., y), (5., y)]);
                path(&[(8., y), (22., y)]);
            }
        }
        "check" => path(&[(3., 12.), (9., 18.), (21., 5.)]),
        _ => {}
    }
}
pub fn button(ui: &Ui, r: Rect, glyph: &str, txt: &str, primary: bool) -> bool {
    let resp = ui
        .interact(r, ui.id().with((glyph, txt)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let hover = resp.hovered() || resp.has_focus();
    let pressed = ui.ctx().animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        ui.style().animation_time.min(0.095),
    );
    let r = r.shrink2(vec2(pressed * 1.6, pressed * 1.2));
    let (bg, fg) = match (primary, hover) {
        (true, true) => (rgb(16, 66, 171), WHITE),
        (true, false) => (BLUE, WHITE),
        (false, true) => (rgb(226, 237, 255), BLUE),
        _ => (WHITE, INK),
    };
    p.rect_filled(r, 6., bg);
    if !primary {
        border(p, r, 6, if hover { BLUE } else { LINE });
    }
    if resp.has_focus() {
        border(p, r.expand(2.), 8, BLUE);
    }
    icon(
        p,
        Rect::from_center_size(pos2(r.left() + 19., r.center().y), Vec2::splat(17.)),
        glyph,
        fg,
    );
    label(
        p,
        r.left_center() + vec2(34., -1.),
        Align2::LEFT_CENTER,
        txt,
        14.,
        true,
        fg,
    );
    let clicked = resp.clicked();
    if glyph == "list" {
        resp.on_hover_text("Listar itens e filtrar por nome   ·   Ctrl+F");
    } else if glyph == "refresh" {
        resp.on_hover_text("Analisar novamente   ·   F5");
    }
    clicked
}
#[derive(Clone, Default)]
pub struct Drive {
    pub path: PathBuf,
    pub title: String,
    pub capacity: u64,
    pub used: u64,
    pub fs: String,
}
pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let c = (b'A' + i) as char;
        let path = format!("{c}:\\");
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        let mut d = Drive {
            path: path.clone().into(),
            title: format!("Unidade ({c}:)"),
            ..Default::default()
        };
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if matches!(kind, 2 | 3 | 6) {
            let mut name = [0u16; 261];
            let mut fs = [0u16; 64];
            let mut free = 0;
            unsafe {
                GetVolumeInformationW(
                    wide.as_ptr(),
                    name.as_mut_ptr(),
                    261,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    fs.as_mut_ptr(),
                    64,
                );
                GetDiskFreeSpaceExW(wide.as_ptr(), null_mut(), &mut d.capacity, &mut free);
            }
            d.used = d.capacity.saturating_sub(free);
            let clean = |arr: &[u16]| {
                String::from_utf16_lossy(arr)
                    .trim_end_matches('\0')
                    .to_string()
            };
            let name = clean(&name);
            d.fs = clean(&fs);
            let title = if name.is_empty() {
                if kind == 2 {
                    "Disco removível"
                } else {
                    "Disco local"
                }
            } else {
                &name
            };
            d.title = format!("{title} ({c}:)");
        }
        out.push(d);
    }
    out
}
pub enum Pick {
    Disk(Drive),
    Folder,
}
pub fn chooser(ui: &mut Ui, disks: &[Drive], cancel: bool) -> Option<Option<Pick>> {
    let vp = ui.max_rect();
    let w = (vp.width() - 64.).min(594.);
    let x = vp.center().x - w / 2.;
    let h = (disks.len() as f32 * 87. + 204.).min(vp.height() - 32.);
    let y = (vp.center().y - h / 2.).max(16.);
    let p = ui.painter().clone();
    icon(&p, rect(x, y, 24., 24.), "brand", BLUE);
    label(
        &p,
        pos2(x + 34., y + 10.),
        Align2::LEFT_CENTER,
        "Atlas",
        21.,
        true,
        INK,
    );
    label(
        &p,
        pos2(x, y + 48.),
        Align2::LEFT_TOP,
        "Escolha um disco ou uma pasta",
        30.,
        true,
        INK,
    );
    label(
        &p,
        pos2(x, y + 96.),
        Align2::LEFT_TOP,
        "Você também pode arrastar uma pasta para cá. A análise é somente leitura.",
        15.,
        false,
        SUB,
    );
    let mut choice = None;
    let box_r = rect(x - 3., y + 137., w + 6., h - 195.);
    ui.scope_builder(UiBuilder::new().max_rect(box_r), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.;
                for (idx, d) in disks.iter().enumerate() {
                    let (outer, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 78.), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let active = resp.hovered() || resp.has_focus();
                    let enabled = ui.style().animation_time > 0.;
                    let t = ui.input(|i| i.time);
                    let id = ui.id().with("chooser_started");
                    let epoch = ui
                        .ctx()
                        .data_mut(|d| *d.get_temp_mut_or_insert_with(id, || t));
                    let entry = if enabled {
                        ((t - epoch - 0.045 * idx.min(4) as f64) / 0.235).clamp(0., 1.) as f32
                    } else {
                        1.
                    };
                    if entry < 1. {
                        ui.ctx().request_repaint();
                    }
                    let k = 1. - (1. - entry).powi(3);
                    let lift = ui.ctx().animate_bool_with_time(
                        resp.id.with("lift"),
                        active,
                        ui.style().animation_time.min(0.145),
                    );
                    let press = ui.ctx().animate_bool_with_time(
                        resp.id.with("press"),
                        resp.is_pointer_button_down_on(),
                        ui.style().animation_time.min(0.09),
                    );
                    let r = outer
                        .shrink2(vec2(3. + press * 2., 1. + press * 1.3))
                        .translate(vec2(0., (1. - k) * 8. - lift));
                    let mut brush = ui.painter().clone();
                    brush.set_opacity(0.5 + k * 0.5);
                    let p = &brush;
                    p.rect_filled(r, 9., if active { rgb(236, 244, 255) } else { WHITE });
                    border(p, r, 9, if active { BLUE } else { LINE });
                    let center = r.left_center() + vec2(37., 0.);
                    p.rect_filled(
                        Rect::from_center_size(center, Vec2::splat(44.)),
                        9.,
                        rgb(230, 239, 255),
                    );
                    icon(
                        p,
                        Rect::from_center_size(
                            center - vec2(0., lift * 1.5),
                            vec2(26. + press * 2., 26. - press * 2. + lift),
                        ),
                        "drive",
                        BLUE,
                    );
                    let l = r.left() + 77.;
                    let right = r.right() - 52.;
                    fit(
                        p,
                        rect(l, r.top() + 10., right - l - 187., 27.),
                        &d.title,
                        17.,
                        true,
                        INK,
                        false,
                    );
                    let detail = if d.capacity > 0 {
                        format!(
                            "{} livres de {}",
                            size(d.capacity - d.used),
                            size(d.capacity)
                        )
                    } else {
                        "Selecionar unidade".into()
                    };
                    label(
                        p,
                        pos2(right, r.top() + 25.),
                        Align2::RIGHT_CENTER,
                        detail,
                        14.,
                        false,
                        SUB,
                    );
                    let rail = rect(l, r.top() + 49., right - l - 99., 6.);
                    p.rect_filled(rail, 3., rgb(224, 232, 245));
                    if d.capacity > 0 {
                        label(
                            p,
                            pos2(right, r.top() + 51.),
                            Align2::RIGHT_CENTER,
                            format!("{} usados", percent(d.used, d.capacity)),
                            13.,
                            true,
                            SUB,
                        );
                        p.rect_filled(
                            Rect::from_min_size(
                                rail.min,
                                vec2(k * rail.width() * d.used as f32 / d.capacity as f32, 6.),
                            ),
                            3.,
                            BLUE,
                        );
                    }
                    icon(
                        p,
                        Rect::from_center_size(
                            r.right_center()
                                - vec2(25. - 4. * lift, 2. * (lift * std::f32::consts::PI).sin()),
                            Vec2::splat(18.),
                        ),
                        "arrow",
                        if active { BLUE } else { SUB },
                    );
                    if resp.clicked() {
                        choice = Some(Some(Pick::Disk(d.clone())))
                    }
                }
            });
    });
    if button(
        ui,
        rect(x, y + h - 46., 155., 40.),
        "folder",
        "Escolher pasta",
        true,
    ) {
        choice = Some(Some(Pick::Folder));
    }
    if cancel
        && (button(
            ui,
            rect(x + w - 114., y + h - 46., 114., 40.),
            "close",
            "Cancelar",
            false,
        ) || ui.input(|i| i.key_pressed(Key::Escape)))
    {
        choice = Some(None)
    }
    choice
}
