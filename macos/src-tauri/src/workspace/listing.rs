//! Virtualized folder contents browser and top-1000 large files list.
use crate::{
    file_ui::FileDialog as ItemDialog,
    map::path_of,
    removal::Target,
    reveal,
    scan::{Node, Tree, ROOT},
    ui::*,
    workspace::details::Job,
};
use eframe::egui::*;
use std::{cmp::Reverse, collections::BinaryHeap, path::PathBuf, time::Duration};

const MAX_LARGE_FILES: usize = 1000;

struct LargeEntry {
    dir: usize,
    slot: usize,
    node: Node,
    parent: PathBuf,
}

#[derive(Default)]
pub struct Listing {
    pub dir: usize,
    pub query: String,
    pub order: Vec<usize>,
    cached: String,
    rev: usize,
    entries: Vec<Node>,
    parent: Option<usize>,
    path: PathBuf,
    large: Option<Vec<LargeEntry>>,
    pub focus: bool,
}

impl Listing {
    pub fn for_dir(dir: usize, focus: bool) -> Self {
        Self {
            dir,
            focus,
            rev: usize::MAX,
            ..Default::default()
        }
    }

    pub fn for_large(tree: &Tree, root: &std::path::Path) -> Self {
        let mut heap = BinaryHeap::new();
        for (d, branch) in tree.branches.iter().enumerate() {
            for (slot, node) in branch.nodes.iter().enumerate() {
                if node.dir == 0 && node.size > 0 {
                    let row = Reverse((node.size, d, slot));
                    if heap.len() < MAX_LARGE_FILES {
                        heap.push(row);
                    } else if heap.peek().is_some_and(|min| *min > row) {
                        heap.pop();
                        heap.push(row);
                    }
                }
            }
        }
        let rows = heap.into_sorted_vec();
        let entries = rows
            .into_iter()
            .filter_map(|Reverse((_, d, slot))| {
                let node = tree.branches.get(d)?.nodes.get(slot)?.clone();
                let parent = path_of(tree, root, d);
                Some(LargeEntry {
                    dir: d,
                    slot,
                    node,
                    parent,
                })
            })
            .collect();
        Self {
            dir: ROOT,
            large: Some(entries),
            rev: tree.dirs,
            focus: true,
            ..Default::default()
        }
    }

    pub fn is_large(&self) -> bool {
        self.large.is_some()
    }

    pub fn invalidate(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.rev = usize::MAX;
    }

    pub fn refresh_after_removal(&mut self, tree: &Tree, root: &std::path::Path) -> bool {
        if self.large.is_some() {
            let query = self.query.clone();
            *self = Self::for_large(tree, root);
            self.query = query;
            self.focus = false;
            return true;
        }
        if self.dir != ROOT
            && tree
                .branches
                .get(self.dir)
                .is_none_or(|b| b.parent.is_none())
        {
            return false;
        }
        self.invalidate();
        true
    }

    pub fn show(&mut self, ctx: &Context, job: &mut Job, menu: &mut Option<ItemDialog>) -> bool {
        let c = colors(ctx.style().visuals.dark_mode);
        let mut showing = true;
        let mut dest = None;
        let mut reveal_file = None;
        let mut changed = false;

        if self.large.is_none() {
            let d = self.dir;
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
                            if old.size != n.size || old.files != n.files || old.name != n.name {
                                changed = true;
                                old.clone_from(n);
                            }
                        }
                    }
                    self.rev = job.dirs;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(35));
                }
            }
        } else if self.cached != self.query || self.order.is_empty() {
            changed = true;
        }

        let is_large = self.large.is_some();
        let title = if is_large {
            tr("Large files", "Arquivos grandes")
        } else {
            tr("Files", "Conteúdo")
        };
        let max_h = (ctx.screen_rect().height() - 145.).clamp(240., 460.);

        Window::new(title)
            .id(Id::new("items"))
            .open(&mut showing)
            .collapsible(false)
            .default_pos(pos2((ctx.screen_rect().width() - 550.).max(10.) / 2., 64.))
            .default_width(510.)
            .default_height(max_h)
            .min_width(340.)
            .show(ctx, |ui| {
                if is_large {
                    ui.label(
                        RichText::new(tr(
                            "Largest allocated files in this scan. Right-click for actions.",
                            "Maiores arquivos alocados desta análise. Botão direito para ações.",
                        ))
                        .color(c.sub),
                    );
                } else {
                    let path = &self.path;
                    ui.horizontal(|ui| {
                        if let Some(up) = self.parent {
                            if ui.button(tr("Up", "Pasta acima")).clicked() {
                                dest = Some(up);
                            }
                        }
                        ui.add(
                            Label::new(
                                RichText::new(path.display().to_string()).font(font(15., true)),
                            )
                            .truncate(),
                        )
                        .on_hover_text(path.display().to_string());
                    });
                    ui.add_space(6.);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Open in Finder", "Abrir no Finder")).clicked() {
                            reveal(path, false);
                        }
                        if ui.button(tr("Copy path", "Copiar caminho")).clicked() {
                            ctx.copy_text(path.display().to_string());
                        }
                    });
                }

                ui.add_space(6.);
                let search = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .margin(Margin::symmetric(10, 7))
                        .background_color(c.paper)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr("Filter by name   ·   ⌘F", "Filtrar por nome   ·   ⌘F")),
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
                    self.cached.clone_from(&self.query);
                    let q = self.query.trim().to_lowercase();
                    if let Some(large) = &self.large {
                        self.order = (0..large.len())
                            .filter(|&i| {
                                q.is_empty() || large[i].node.name.to_lowercase().contains(&q)
                            })
                            .collect();
                        self.order
                            .sort_unstable_by_key(|&i| Reverse(large[i].node.size));
                    } else {
                        self.order = (0..self.entries.len())
                            .filter(|&i| {
                                q.is_empty() || self.entries[i].name.to_lowercase().contains(&q)
                            })
                            .collect();
                        self.order
                            .sort_unstable_by_key(|&i| Reverse(self.entries[i].size));
                    }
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

                let salt = if is_large {
                    Id::new(("large_list", &self.cached))
                } else {
                    Id::new(("dir_list", self.dir, &self.cached))
                };
                ScrollArea::vertical()
                    .id_salt(salt)
                    .auto_shrink([false, false])
                    .show_rows(ui, 29., self.order.len(), |ui, range| {
                        for row_idx in range {
                            let idx = self.order[row_idx];
                            let (parent, node) = if let Some(large) = &self.large {
                                let item = &large[idx];
                                let _ = (item.dir, item.slot);
                                (&item.parent, &item.node)
                            } else {
                                (&self.path, &self.entries[idx])
                            };
                            let (r, rs) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 29.),
                                Sense::click(),
                            );
                            if rs.hovered() || rs.has_focus() {
                                ui.painter().rect_filled(r, 4., c.hover);
                            }
                            if rs.secondary_clicked() {
                                *menu = Some(ItemDialog::menu(
                                    Target::from_entry(parent, node, &job.data),
                                    node.dir,
                                    ctx,
                                ));
                            }
                            if rs.clicked() {
                                if node.dir > 0 {
                                    dest = Some(node.dir);
                                } else {
                                    reveal_file = Some(parent.join(&*node.name));
                                }
                            }
                            let left_pad = if node.dir > 0 {
                                icon(
                                    ui.painter(),
                                    Rect::from_center_size(
                                        r.left_center() + vec2(12., 0.),
                                        Vec2::splat(16.),
                                    ),
                                    "folder",
                                    c.blue,
                                );
                                28.
                            } else {
                                8.
                            };
                            fit(
                                ui.painter(),
                                rect(
                                    r.left() + left_pad,
                                    r.top(),
                                    r.width() - left_pad - 96.,
                                    29.,
                                ),
                                &node.name,
                                14.,
                                false,
                                c.ink,
                                false,
                            );
                            label(
                                ui.painter(),
                                r.right_center() - vec2(6., 0.),
                                Align2::RIGHT_CENTER,
                                size(node.size),
                                14.,
                                true,
                                c.sub,
                            );
                            let full_path = parent.join(&*node.name);
                            rs.on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}\n{} bytes",
                                    full_path.display(),
                                    group(node.size)
                                ));
                        }
                    });
            });

        if let Some(file) = reveal_file {
            reveal(&file, true);
        }
        if let Some(dir) = dest {
            *self = Self::for_dir(dir, false);
        }
        showing && !ctx.input(|i| i.key_pressed(Key::Escape))
    }
}
