//! Apply one confirmed Shell/handle operation to the existing scan. Branch
//! numbers are stable for the lifetime of a map, including after removal.
use super::{Location, Node, Tree, ROOT};
use std::{collections::HashSet, path::Path};

impl Tree {
    fn forget_link(&mut self, at: Location, node: &Node, touched: &mut HashSet<u64>) {
        if node.dir != 0 {
            return;
        }
        if let Some(group) = self.links.get_mut(&node.identity) {
            group.retain(|&entry| entry != at);
            touched.insert(node.identity);
        }
    }

    /// No filesystem enumeration. Only the selected subtree, its ancestors
    /// and known surviving hard-link aliases are affected.
    pub(crate) fn detach(
        &mut self,
        path: &Path,
        id: u64,
        directory: bool,
        parent_time: Option<i64>,
    ) -> Option<()> {
        if !self.complete || id == 0 {
            return None;
        }
        let relative = path.strip_prefix(&self.anchor.as_ref()?.base).ok()?;
        let mut dir = ROOT;
        let mut it = relative.iter().peekable();
        let slot = loop {
            let name = it.next()?;
            let entries = &self.branches.get(dir)?.nodes;
            let slot = entries.iter().position(|n| name == n.name.as_ref())?;
            let n = &entries[slot];
            if it.peek().is_none() {
                if n.identity != id || directory != (n.dir != 0) {
                    return None;
                }
                break slot;
            }
            if n.dir == 0 {
                return None;
            }
            dir = n.dir;
        };
        self.detach_slot(dir, slot, id, parent_time)
    }

    // Partial permanent removals report original slots, sorted from high
    // to low within each parent so swap_remove cannot invalidate pending work.
    pub(crate) fn detach_slot(
        &mut self,
        dir: usize,
        slot: usize,
        id: u64,
        parent_time: Option<i64>,
    ) -> Option<()> {
        let current = self.branches.get(dir)?.nodes.get(slot)?;
        if !self.complete || id == 0 || current.identity != id {
            return None;
        }
        let node = self.branches[dir].nodes.swap_remove(slot);
        let mut touched = HashSet::new();
        self.forget_link((dir, slot), &node, &mut touched);
        // swap_remove changes at most one surviving location. Repair the
        // backreference before walking the surviving aliases.
        if let Some(moved) = self.branches[dir].nodes.get(slot) {
            let child = moved.dir;
            if child != 0 {
                self.branches[child].parent = Some((dir, slot));
            } else if let Some(group) = self.links.get_mut(&moved.identity) {
                let old = (dir, self.branches[dir].nodes.len());
                if let Some(pos) = group.iter_mut().find(|p| **p == old) {
                    *pos = (dir, slot);
                }
            }
        }
        self.size -= node.size;
        self.files -= node.files;
        let mut up = dir;
        while let Some((parent, offset)) = self.branches[up].parent {
            let ancestor = &mut self.branches[parent].nodes[offset];
            if up == dir {
                if let Some(time) = parent_time {
                    ancestor.modified = time
                }
            }
            ancestor.size -= node.size;
            ancestor.files -= node.files;
            up = parent;
        }
        let mut todo = vec![];
        if node.dir != 0 {
            todo.push(node.dir);
        }
        while let Some(d) = todo.pop() {
            let removed = std::mem::take(&mut self.branches[d]);
            self.dirs -= 1;
            for (i, n) in removed.nodes.into_iter().enumerate() {
                if n.dir != 0 {
                    todo.push(n.dir)
                } else {
                    self.forget_link((d, i), &n, &mut touched)
                }
            }
        }
        for key in touched {
            let group = self.links.remove(&key).unwrap_or_default();
            if !group
                .iter()
                .any(|&(d, i)| self.branches[d].nodes[i].size > 0)
            {
                if let Some(&(d, i)) = group.first() {
                    let n = &mut self.branches[d].nodes[i];
                    if n.size == 0 && n.allocated > 0 {
                        let bytes = n.allocated;
                        n.size = bytes;
                        self.move_bytes(d, 0, bytes);
                    }
                }
            }
            if group.len() > 1 {
                self.links.insert(key, group);
            }
        }
        Some(())
    }
}
