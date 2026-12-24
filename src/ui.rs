pub use crate::lang::{decimal, files, pt, tr};
use eframe::egui::*;
use std::path::PathBuf;
#[cfg(windows)]
use std::ptr::null_mut;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::*;
pub const INK: Color32 = rgb(15, 23, 42);
pub const SUB: Color32 = rgb(71, 85, 105);
pub const BLUE: Color32 = rgb(37, 99, 235);
pub const PAPER: Color32 = rgb(248, 250, 252);
pub const LINE: Color32 = rgb(203, 213, 225);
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
            paper: rgb(16, 21, 30),
            panel: rgb(24, 31, 44),
            ink: rgb(241, 245, 249),
            sub: rgb(148, 163, 184),
            blue: rgb(94, 160, 255),
            line: rgb(42, 53, 72),
            raised: rgb(30, 40, 56),
            hover: rgb(37, 52, 76),
            accent: rgb(37, 99, 235),
            danger: rgb(248, 113, 113),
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
            raised: rgb(238, 242, 246),
            hover: rgb(226, 234, 248),
            accent: BLUE,
            danger: rgb(220, 38, 38),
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
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0., 1.);
    let lerp = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0., 255.) as u8
    };
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}
pub fn switch_theme(ui: &Ui, r: Rect, dark: bool) -> bool {
    let c = colors(dark);
    let p = ui.painter();
    let res = ui
        .interact(r, Id::new("toggle_theme"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let active = res.hovered() || res.has_focus();
    let anim = ui.style().animation_time;
    let hover_t = ui
        .ctx()
        .animate_bool_with_time(res.id.with("hover"), active, anim.min(0.14));
    let press_t = ui.ctx().animate_bool_with_time(
        res.id.with("press"),
        res.is_pointer_button_down_on(),
        anim.min(0.08),
    );
    let draw_r = r.shrink2(vec2(press_t * 1.4, press_t * 1.4));
    let bg = mix(c.panel, c.hover, hover_t);
    p.rect_filled(draw_r, 8., bg);
    if hover_t > 0.05 || res.has_focus() {
        border(
            p,
            draw_r,
            8,
            mix(
                c.line,
                c.blue,
                if res.has_focus() { 1. } else { hover_t * 0.7 },
            ),
        );
    }
    let o = draw_r.center();
    let rot = emath::Rot2::from_angle(if anim > 0. { hover_t * 0.3 } else { 0. });
    if dark {
        let sun = mix(c.sub, c.blue, hover_t);
        p.circle_stroke(o, 4.3, Stroke::new(1.6_f32, sun));
        for i in 0..8 {
            let v = rot * Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
            p.line_segment([o + v * 6.7, o + v * 9.2], Stroke::new(1.5_f32, sun));
        }
    } else {
        let moon = mix(c.sub, c.blue, 0.55 + hover_t * 0.45);
        p.circle_filled(o, 8.4, moon);
        let cut = rot * vec2(3.6, -3.6);
        p.circle_filled(o + cut, 7.2, bg);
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
    let anim = ui.style().animation_time;
    let hover_t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("hover"), high, anim.min(0.14));
    let press_t = ui.ctx().animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        anim.min(0.08),
    );
    let draw_r = r.shrink2(vec2(press_t * 1.4, press_t * 1.4));
    let p = ui.painter();
    if hover_t > 0.01 {
        let bg = Color32::from_rgba_unmultiplied(
            c.hover.r(),
            c.hover.g(),
            c.hover.b(),
            (c.hover.a() as f32 * hover_t) as u8,
        );
        p.rect_filled(draw_r, 8., bg);
    }
    if resp.has_focus() {
        border(p, draw_r, 8, c.blue);
    } else if hover_t > 0.1 {
        let stroke_col = Color32::from_rgba_unmultiplied(
            c.line.r(),
            c.line.g(),
            c.line.b(),
            (180. * hover_t) as u8,
        );
        border(p, draw_r, 8, stroke_col);
    }
    let fg = mix(c.sub, c.blue, hover_t);
    if glyph == "language" {
        label(
            p,
            draw_r.center() - vec2(0., 1.),
            Align2::CENTER_CENTER,
            tr("EN", "PT"),
            13.5,
            true,
            fg,
        );
    } else {
        icon(
            p,
            Rect::from_center_size(draw_r.center(), Vec2::splat(18.5 - press_t * 0.8)),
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
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNS.ttf",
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
        for alt in [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ] {
            if let Ok(b) = std::fs::read(alt) {
                f.font_data
                    .insert("Segoe".into(), FontData::from_owned(b).into());
                fallback.insert(0, "Segoe".into());
                f.families
                    .insert(FontFamily::Proportional, fallback.clone());
                break;
            }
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
            rgb(37, 74, 138)
        } else {
            rgb(191, 219, 254)
        };
        s.visuals.hyperlink_color = c.blue;
        s.spacing.button_padding = vec2(12., 7.);
        s.interaction.tooltip_delay = 0.32;
        s.text_styles.insert(TextStyle::Heading, font(18., true));
        s.text_styles.insert(TextStyle::Body, font(14., false));
        s.text_styles.insert(TextStyle::Button, font(14., true));
        s.visuals.widgets.noninteractive.bg_fill = c.raised;
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line);
        s.visuals.widgets.inactive.weak_bg_fill = c.raised;
        s.visuals.widgets.hovered.weak_bg_fill = c.hover;
        s.visuals.window_corner_radius = CornerRadius::same(12);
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
                (12., 0., 12., 10., rgb(94, 160, 255)),
                (12., 12., 12., 12., rgb(30, 64, 175)),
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
    let anim = ui.style().animation_time;
    let hover_t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("hover"), hover, anim.min(0.14));
    let pressed = ui.ctx().animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        anim.min(0.085),
    );
    let r = r.shrink2(vec2(pressed * 1.5, pressed * 1.1));
    let (bg, fg) = if primary {
        let hover_bg = if c.dark {
            rgb(59, 130, 246)
        } else {
            rgb(29, 78, 216)
        };
        (mix(c.accent, hover_bg, hover_t), WHITE)
    } else {
        (mix(c.panel, c.hover, hover_t), mix(c.ink, c.blue, hover_t))
    };
    p.rect_filled(r, 8., bg);
    if primary {
        p.line_segment(
            [r.left_top() + vec2(8., 0.5), r.right_top() + vec2(-8., 0.5)],
            Stroke::new(1.0_f32, Color32::from_white_alpha(38)),
        );
    } else {
        border(p, r, 8, mix(c.line, c.blue, hover_t));
    }
    if resp.has_focus() {
        border(p, r.expand(2.), 10, c.blue);
    }
    icon(
        p,
        Rect::from_center_size(pos2(r.left() + 19., r.center().y), Vec2::splat(16.5)),
        glyph,
        fg,
    );
    label(
        p,
        r.left_center() + vec2(34., -0.5),
        Align2::LEFT_CENTER,
        txt,
        13.5,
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
    let anim = ui.style().animation_time > 0.;

    // Multi-plane 2.5D cartographic parallax driven by smoothed pointer position.
    let ptr_norm = if anim {
        ui.input(|i| i.pointer.hover_pos())
            .map(|pos| {
                let half = (vp.size() * 0.5).max(Vec2::splat(1.));
                ((pos - vp.center()) / half).clamp(Vec2::splat(-1.), Vec2::splat(1.))
            })
            .unwrap_or(Vec2::ZERO)
    } else {
        Vec2::ZERO
    };
    let par_id = ui.id().with("chooser_parallax");
    let mut par = ui
        .ctx()
        .data_mut(|d| *d.get_temp_mut_or_insert_with(par_id, || Vec2::ZERO));
    if anim {
        let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.06);
        let k = 1. - (-dt * 8.5).exp();
        par += (ptr_norm - par) * k;
        if (ptr_norm - par).length() > 0.002 {
            ui.ctx().request_repaint();
        } else {
            par = ptr_norm;
        }
    } else {
        par = Vec2::ZERO;
    }
    ui.ctx().data_mut(|d| d.insert_temp(par_id, par));

    let bg_p = ui.painter_at(vp);
    // z-far plane (0.35x parallax, max +-5px): subtle coordinate grid.
    let far_off = par * -5.;
    let grid_alpha = if c.dark { 10 } else { 14 };
    let grid_stroke = Stroke::new(
        1.0_f32,
        Color32::from_rgba_unmultiplied(c.blue.r(), c.blue.g(), c.blue.b(), grid_alpha),
    );
    let step = 48.;
    let mut gx = vp.left() + (far_off.x % step) - step;
    while gx <= vp.right() + step {
        bg_p.line_segment([pos2(gx, vp.top()), pos2(gx, vp.bottom())], grid_stroke);
        gx += step;
    }
    let mut gy = vp.top() + (far_off.y % step) - step;
    while gy <= vp.bottom() + step {
        bg_p.line_segment([pos2(vp.left(), gy), pos2(vp.right(), gy)], grid_stroke);
        gy += step;
    }
    // z-mid plane (0.75x parallax, max +-11px): asymmetric topographic contour arcs.
    let mid_off = par * -11.;
    let topo_center = pos2(
        vp.right() - vp.width() * 0.16,
        vp.bottom() - vp.height() * 0.14,
    ) + mid_off;
    let base_r = vp.width().min(vp.height()) * 0.34;
    for (idx, mult) in [0.72_f32, 1.05, 1.42].iter().enumerate() {
        let alpha = if c.dark {
            18 - idx as u8 * 4
        } else {
            22 - idx as u8 * 5
        };
        bg_p.circle_stroke(
            topo_center,
            base_r * mult,
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(c.blue.r(), c.blue.g(), c.blue.b(), alpha),
            ),
        );
    }

    let w = (vp.width() - 64.).min(600.);
    let x = vp.center().x - w / 2.;
    let h = (disks.len() as f32 * 91. + 178.).min(vp.height() - 32.);
    let y = (vp.center().y - h / 2.).max(16.);
    let near_off = par * -2.5;
    let p = ui.painter().clone();
    icon(
        &p,
        rect(x + near_off.x * 0.4, y + near_off.y * 0.4, 24., 24.),
        "brand",
        c.blue,
    );
    label(
        &p,
        pos2(x + 34. + near_off.x * 0.4, y + 11. + near_off.y * 0.4),
        Align2::LEFT_CENTER,
        "Atlas",
        20.,
        true,
        c.ink,
    );
    label(
        &p,
        pos2(x + near_off.x * 0.6, y + 46. + near_off.y * 0.6),
        Align2::LEFT_TOP,
        tr("Select a drive", "Escolha um disco"),
        26.,
        true,
        c.ink,
    );
    let mut choice = None;
    let box_r = rect(x - 4., y + 100., w + 8., h - 158.);
    ui.scope_builder(UiBuilder::new().max_rect(box_r), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.;
                for (idx, d) in disks.iter().enumerate() {
                    let (outer, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 82.), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let active = resp.hovered() || resp.has_focus();
                    let t = ui.input(|i| i.time);
                    let id = ui.id().with("chooser_started");
                    let epoch = ui
                        .ctx()
                        .data_mut(|d| *d.get_temp_mut_or_insert_with(id, || t));
                    let entry = if anim {
                        ((t - epoch - 0.05 * idx.min(5) as f64) / 0.25).clamp(0., 1.) as f32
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
                        ui.style().animation_time.min(0.15),
                    );
                    let press = ui.ctx().animate_bool_with_time(
                        resp.id.with("press"),
                        resp.is_pointer_button_down_on(),
                        ui.style().animation_time.min(0.085),
                    );
                    let r = outer
                        .shrink2(vec2(4. + press * 2., 1. + press * 1.4))
                        .translate(vec2(near_off.x, near_off.y + (1. - k) * 10. - lift * 1.5));
                    let mut brush = ui.painter().clone();
                    brush.set_opacity(0.42 + k * 0.58);
                    let p = &brush;
                    let fill = mix(c.panel, c.hover, lift * 0.72);
                    p.rect_filled(r, 10., fill);
                    if lift > 0.05 {
                        p.line_segment(
                            [
                                r.left_top() + vec2(10., 0.8),
                                r.right_top() + vec2(-10., 0.8),
                            ],
                            Stroke::new(
                                1.0_f32,
                                Color32::from_white_alpha(
                                    ((if c.dark { 26 } else { 110 }) as f32 * lift) as u8,
                                ),
                            ),
                        );
                    }
                    border(p, r, 10, mix(c.line, c.blue, lift));
                    let center = r.left_center() + vec2(38., 0.);
                    p.rect_filled(
                        Rect::from_center_size(center, Vec2::splat(44.)),
                        9.,
                        mix(c.raised, c.panel, lift * 0.4),
                    );
                    icon(
                        p,
                        Rect::from_center_size(
                            center - vec2(0., lift * 1.2),
                            vec2(25. + press * 1.5, 25. - press * 1.5 + lift),
                        ),
                        "drive",
                        mix(c.sub, c.blue, 0.65 + lift * 0.35),
                    );
                    let l = r.left() + 78.;
                    let right = r.right() - 54.;
                    fit(
                        p,
                        rect(l, r.top() + 12., (right - l - 190.).max(40.), 26.),
                        &d.title,
                        16.5,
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
                        13.,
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
                    let ratio = if d.capacity > 0 {
                        (d.used as f32 / d.capacity as f32).clamp(0., 1.)
                    } else {
                        0.
                    };
                    let rail_color = if ratio >= 0.9 {
                        c.danger
                    } else if ratio >= 0.75 {
                        if c.dark {
                            rgb(245, 158, 11)
                        } else {
                            rgb(217, 119, 6)
                        }
                    } else {
                        c.blue
                    };
                    let pct_w = if d.capacity > 0 { 46. } else { 0. };
                    let rail = rect(l, r.top() + 52., (right - l - pct_w).max(32.), 6.);
                    p.rect_filled(rail, 3., c.line);
                    if d.capacity > 0 {
                        p.rect_filled(
                            Rect::from_min_size(rail.min, vec2(k * rail.width() * ratio, 6.)),
                            3.,
                            rail_color,
                        );
                        label(
                            p,
                            pos2(right, r.top() + 55.),
                            Align2::RIGHT_CENTER,
                            percent(d.used, d.capacity),
                            12.5,
                            true,
                            if ratio >= 0.75 { rail_color } else { c.sub },
                        );
                    }
                    icon(
                        p,
                        Rect::from_center_size(
                            r.right_center()
                                - vec2(26. - 4.5 * lift, 1.5 * (lift * std::f32::consts::PI).sin()),
                            Vec2::splat(17.),
                        ),
                        "arrow",
                        mix(c.sub, c.blue, lift),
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
        rect(x, y + h - 46., 158., 40.),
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
