pub use crate::lang::{decimal, files, pt, tr};
use eframe::egui::*;
use std::path::PathBuf;
#[cfg(windows)]
use std::ptr::null_mut;
#[cfg(windows)]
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
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub paper: Color32,
    pub panel: Color32,
    pub ink: Color32,
    pub sub: Color32,
    pub blue: Color32,
    pub line: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub danger: Color32,
}
pub fn colors(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            paper: rgb(13, 18, 27),
            panel: rgb(22, 29, 42),
            ink: rgb(235, 241, 252),
            sub: rgb(170, 188, 210),
            blue: rgb(127, 184, 255),
            line: rgb(54, 70, 94),
            raised: rgb(34, 46, 65),
            hover: rgb(42, 63, 91),
            accent: rgb(48, 102, 215),
            danger: rgb(255, 145, 145),
        }
    } else {
        Palette {
            dark,
            paper: PAPER,
            panel: WHITE,
            ink: INK,
            sub: SUB,
            blue: BLUE,
            line: LINE,
            raised: rgb(235, 242, 253),
            hover: rgb(220, 234, 255),
            accent: BLUE,
            danger: rgb(168, 36, 52),
        }
    }
}
pub fn settings_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return dirs::config_dir().map(|p| p.join("com.macleaner.app").join("theme.txt"));
    #[cfg(windows)]
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Atlas").join("theme.txt"))
}
pub fn preferred_dark() -> bool {
    settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_none_or(|s| s.trim() != "light")
}
pub fn switch_theme(ui: &Ui, r: Rect, dark: bool) -> bool {
    let c = colors(dark);
    let p = ui.painter();
    let res = ui
        .interact(r, Id::new("toggle_theme"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let active = res.hovered() || res.has_focus();
    let bg = if active { c.hover } else { c.panel };
    p.rect_filled(r, 7., bg);
    if res.has_focus() {
        border(p, r, 7, c.blue);
    }
    let o = r.center();
    if dark {
        let sun = if active { c.blue } else { c.sub };
        p.circle_stroke(o, 4.3, Stroke::new(1.6_f32, sun));
        for i in 0..8 {
            let v = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
            p.line_segment([o + v * 6.7, o + v * 9.2], Stroke::new(1.5_f32, sun));
        }
    } else {
        p.circle_filled(o, 8.6, c.blue);
        p.circle_filled(o + vec2(3.6, -3.6), 7.4, bg);
    }
    res.on_hover_text(if dark {
        tr("Light mode", "Usar tema claro")
    } else {
        tr("Dark mode", "Usar tema escuro")
    })
    .clicked()
}
pub fn tool(ui: &Ui, r: Rect, glyph: &str, help: &str) -> bool {
    let c = colors(ui.visuals().dark_mode);
    let resp = ui
        .interact(r, ui.id().with(("tool", glyph)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let high = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    if high {
        p.rect_filled(r, 6., c.hover);
    }
    if resp.has_focus() {
        border(p, r, 6, c.blue);
    }
    let fg = if high { c.blue } else { c.sub };
    if glyph == "language" {
        label(
            p,
            r.center() - vec2(0., 1.),
            Align2::CENTER_CENTER,
            tr("EN", "PT"),
            14.,
            true,
            fg,
        );
    } else {
        icon(
            p,
            Rect::from_center_size(r.center(), Vec2::splat(19.)),
            glyph,
            fg,
        );
    }
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, help));
    resp.on_hover_text(help).clicked()
}
pub fn fonts(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let mut fallback = f.families[&FontFamily::Proportional].clone();
    #[cfg(target_os = "macos")]
    let paths = [
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    ];
    #[cfg(windows)]
    let paths = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\seguisb.ttf",
    ];
    if let Ok(b) = std::fs::read(paths[0]) {
        f.font_data
            .insert("Segoe".into(), FontData::from_owned(b).into());
        fallback.insert(0, "Segoe".into());
        f.families
            .insert(FontFamily::Proportional, fallback.clone());
    }
    #[cfg(target_os = "macos")]
    if !f.font_data.contains_key("Segoe") {
        if let Ok(b) = std::fs::read("/System/Library/Fonts/Helvetica.ttc") {
            f.font_data
                .insert("Segoe".into(), FontData::from_owned(b).into());
            fallback.insert(0, "Segoe".into());
            f.families
                .insert(FontFamily::Proportional, fallback.clone());
        }
    }
    if let Ok(b) = std::fs::read(paths[1]) {
        f.font_data
            .insert("Semibold".into(), FontData::from_owned(b).into());
        fallback.insert(0, "Semibold".into());
    }
    f.families
        .insert(FontFamily::Name("strong".into()), fallback);
    ctx.set_fonts(f);
    apply_theme(ctx, preferred_dark());
}
pub fn apply_theme(ctx: &Context, dark: bool) {
    let c = colors(dark);
    ctx.style_mut(|s| {
        s.visuals = if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        s.visuals.panel_fill = c.paper;
        s.visuals.window_fill = c.panel;
        s.visuals.override_text_color = Some(c.ink);
        s.visuals.selection.bg_fill = if dark {
            rgb(40, 79, 132)
        } else {
            rgb(187, 215, 255)
        };
        s.visuals.hyperlink_color = c.blue;
        s.spacing.button_padding = vec2(12., 7.);
        s.interaction.tooltip_delay = 0.48;
        s.text_styles.insert(TextStyle::Heading, font(18., true));
        s.text_styles.insert(TextStyle::Body, font(14., false));
        s.text_styles.insert(TextStyle::Button, font(14., true));
        s.visuals.widgets.noninteractive.bg_fill = c.raised;
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line);
        s.visuals.widgets.inactive.weak_bg_fill = c.raised;
        s.visuals.widgets.hovered.weak_bg_fill = c.hover;
        s.visuals.window_corner_radius = CornerRadius::same(10);
        s.visuals.window_stroke = Stroke::new(1.0_f32, c.line);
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
            return format!("{} {u}", decimal(a.trim_end_matches(".0")));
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
        return tr("<0.1%", "<0,1%").into();
    }
    if part < total && pct >= 99.95 {
        return tr(">99.9%", ">99,9%").into();
    }
    format!("{}%", decimal(format!("{pct:.1}").trim_end_matches(".0")))
}
pub fn group(n: u64) -> String {
    let mut s = n.to_string();
    let mut i = s.len();
    while i > 3 {
        i -= 3;
        s.insert(i, if pt() { '.' } else { ',' });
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
            let primary = c;
            for (x, y, w, h, col) in [
                (0., 0., 10., 24., primary),
                (12., 0., 12., 10., rgb(85, 150, 255)),
                (12., 12., 12., 12., rgb(31, 61, 134)),
            ] {
                p.rect_filled(Rect::from_min_max(a(x, y), a(x + w, y + h)), 2., col);
            }
        }
        "warning" => {
            path(&[(12., 3.), (22., 21.), (2., 21.), (12., 3.)]);
            path(&[(12., 9.), (12., 14.)]);
            p.circle_filled(a(12., 17.), 1., c);
        }
        "info" => {
            p.circle_stroke(r.center(), r.width() * 0.41, l);
            path(&[(12., 10.), (12., 17.)]);
            p.circle_filled(a(12., 7.), 1., c);
        }
        "copy" => {
            p.rect_stroke(
                Rect::from_min_max(a(8., 8.), a(21., 21.)),
                2.,
                l,
                StrokeKind::Middle,
            );
            path(&[(5., 16.), (3., 16.), (3., 3.), (16., 3.), (16., 5.)]);
        }
        "trash" | "erase" => {
            path(&[(3., 6.), (21., 6.)]);
            path(&[(9., 6.), (9., 3.), (15., 3.), (15., 6.)]);
            path(&[(5., 6.), (6., 21.), (18., 21.), (19., 6.)]);
            if name == "erase" {
                path(&[(9., 10.), (15., 17.)]);
                path(&[(15., 10.), (9., 17.)]);
            } else {
                for x in [10., 14.] {
                    path(&[(x, 10.), (x, 17.)]);
                }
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
        "search" => {
            p.circle_stroke(a(10., 10.), r.width() * 0.27, l);
            path(&[(15., 15.), (22., 22.)]);
        }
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
    let c = colors(ui.visuals().dark_mode);
    let resp = ui
        .interact(r, ui.id().with((glyph, txt)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, txt));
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
        (true, false) => (c.accent, WHITE),
        (false, true) => (c.hover, c.blue),
        _ => (c.panel, c.ink),
    };
    p.rect_filled(r, 6., bg);
    if !primary {
        border(p, r, 6, if hover { c.blue } else { c.line });
    }
    if resp.has_focus() {
        border(p, r.expand(2.), 8, c.blue);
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
    resp.clicked()
}
#[derive(Clone, Default)]
pub struct Drive {
    pub path: PathBuf,
    pub title: String,
    pub capacity: u64,
    pub used: u64,
    #[cfg(windows)]
    pub fs: String,
}
#[cfg(windows)]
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
            title: format!("{} ({c}:)", tr("Drive", "Unidade")),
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
                    tr("Removable drive", "Disco removível")
                } else {
                    tr("Local Disk", "Disco local")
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
    let c = colors(ui.visuals().dark_mode);
    let vp = ui.max_rect();
    let w = (vp.width() - 64.).min(594.);
    let x = vp.center().x - w / 2.;
    let h = (disks.len() as f32 * 87. + 170.).min(vp.height() - 32.);
    let y = (vp.center().y - h / 2.).max(16.);
    let p = ui.painter().clone();
    icon(&p, rect(x, y, 24., 24.), "brand", c.blue);
    label(
        &p,
        pos2(x + 34., y + 10.),
        Align2::LEFT_CENTER,
        "Atlas",
        21.,
        true,
        c.ink,
    );
    label(
        &p,
        pos2(x, y + 47.),
        Align2::LEFT_TOP,
        tr("Select a drive", "Escolha um disco"),
        26.,
        true,
        c.ink,
    );
    let mut choice = None;
    let box_r = rect(x - 3., y + 100., w + 6., h - 158.);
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
                    p.rect_filled(r, 9., if active { c.hover } else { c.panel });
                    border(p, r, 9, if active { c.blue } else { c.line });
                    let center = r.left_center() + vec2(37., 0.);
                    p.rect_filled(
                        Rect::from_center_size(center, Vec2::splat(44.)),
                        9.,
                        c.raised,
                    );
                    icon(
                        p,
                        Rect::from_center_size(
                            center - vec2(0., lift * 1.5),
                            vec2(26. + press * 2., 26. - press * 2. + lift),
                        ),
                        "drive",
                        c.blue,
                    );
                    let l = r.left() + 77.;
                    let right = r.right() - 52.;
                    fit(
                        p,
                        rect(l, r.top() + 10., right - l - 187., 27.),
                        &d.title,
                        17.,
                        true,
                        c.ink,
                        false,
                    );
                    let detail = if d.capacity > 0 {
                        format!(
                            "{} {} {}",
                            size(d.capacity - d.used),
                            tr("free of", "livres de"),
                            size(d.capacity)
                        )
                    } else {
                        tr("Select drive", "Selecionar unidade").into()
                    };
                    label(
                        p,
                        pos2(right, r.top() + 25.),
                        Align2::RIGHT_CENTER,
                        &detail,
                        14.,
                        false,
                        c.sub,
                    );
                    resp.widget_info(|| {
                        WidgetInfo::labeled(
                            WidgetType::Button,
                            true,
                            format!("{} · {}", d.title, detail),
                        )
                    });
                    let rail = rect(l, r.top() + 49., right - l, 5.);
                    p.rect_filled(rail, 3., c.line);
                    if d.capacity > 0 {
                        p.rect_filled(
                            Rect::from_min_size(
                                rail.min,
                                vec2(k * rail.width() * d.used as f32 / d.capacity as f32, 5.),
                            ),
                            3.,
                            c.blue,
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
                        if active { c.blue } else { c.sub },
                    );
                    let resp = resp.on_hover_text(format!(
                        "{}  ·  {} {}",
                        d.path.display(),
                        percent(d.used, d.capacity),
                        tr("used", "usados")
                    ));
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
        tr("Choose folder", "Escolher pasta"),
        true,
    ) {
        choice = Some(Some(Pick::Folder));
    }
    if cancel
        && (button(
            ui,
            rect(x + w - 114., y + h - 46., 114., 40.),
            "close",
            tr("Cancel", "Cancelar"),
            false,
        ) || ui.input(|i| i.key_pressed(Key::Escape)))
    {
        choice = Some(None)
    }
    choice
}
