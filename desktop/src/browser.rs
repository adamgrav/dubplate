//! Lightweight directory listings are independent of the tag scanner.
//! Expanding a folder never opens an audio file or replaces the selection.
use crate::{
    State,
    jobs::{Job, Lane},
};
use dubplate_engine::{media, tools::Cancel};
use rune::{Key, KeyEvent, Tx, Waker};
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const HEIGHT: f32 = 26.;

pub struct Node {
    pub key: String,
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
}
fn node_key(path: &Path, folder: bool) -> String {
    let mut hash = DefaultHasher::new();
    (path, folder).hash(&mut hash);
    format!("entry-{:x}", hash.finish())
}
impl Node {
    fn new(path: PathBuf, folder: bool) -> Arc<Self> {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        Arc::new(Self {
            key: node_key(&path, folder),
            path,
            name,
            folder,
        })
    }
}

#[derive(Default)]
struct Branch {
    children: Vec<Arc<Node>>,
    error: Option<String>,
}

fn read(directory: &Path, cancel: &Cancel) -> io::Result<Branch> {
    if !fs::symlink_metadata(directory)?.is_dir() {
        return Err(io::Error::other("Cannot browse a file or symbolic link"));
    }
    let mut branch = Branch::default();
    for entry in fs::read_dir(directory)? {
        if cancel.cancelled() {
            break;
        }
        let entry = entry?;
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            branch.error = Some("Some items could not be read".into());
            continue;
        };
        if kind.is_dir() || (kind.is_file() && media::demuxer(&entry.path()).is_some()) {
            branch.children.push(Node::new(entry.path(), kind.is_dir()));
        }
    }
    branch.children.sort_by(|a, b| {
        b.folder.cmp(&a.folder).then_with(|| {
            media::filename_order(a.path.file_name().unwrap(), b.path.file_name().unwrap())
        })
    });
    Ok(branch)
}

pub struct Row {
    pub node: Arc<Node>,
    pub depth: usize,
}

#[derive(Default)]
pub struct Browser {
    roots: Vec<Arc<Node>>,
    open: HashMap<PathBuf, Branch>,
    jobs: HashMap<PathBuf, Option<Job<Branch>>>,
    pub rows: Vec<Row>,
    pub current: Option<PathBuf>,
    pub scroll: f32,
    pub focused: bool,
    pub cursor: Option<PathBuf>,
    pending_reveal: Option<PathBuf>,
}
impl Browser {
    pub fn parent(&self) -> Option<&Path> {
        if self.roots.len() != 1 {
            return None;
        }
        self.roots[0]
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
    }
    pub fn expanded(&self, path: &Path) -> bool {
        self.open.contains_key(path)
    }
    pub fn hint(&self, path: &Path, folders_only: bool) -> Option<&str> {
        let branch = self.open.get(path)?;
        if self.jobs.contains_key(path) {
            return Some("Reading…");
        }
        if let Some(error) = &branch.error {
            return Some(error);
        }
        if folders_only && !branch.children.first().is_some_and(|e| e.folder) {
            return Some("No subfolders");
        }
        if branch.children.is_empty() {
            return Some("No audio or subfolders");
        }
        None
    }

    fn load(&mut self, folder: &Path, wake: &Waker) {
        self.open.entry(folder.to_owned()).or_default();
        let path = folder.to_owned();
        self.jobs.insert(
            path.clone(),
            Some(Job::launch(Lane::Browser, wake, move |out| {
                let result = read(&path, &out.cancel).unwrap_or_else(|e| Branch {
                    error: Some(e.to_string()),
                    ..Default::default()
                });
                out.send(result);
            })),
        );
    }

    pub fn show(
        &mut self,
        paths: &[PathBuf],
        demo: bool,
        folders_only: bool,
        wake: &Waker,
    ) -> bool {
        // Keep the surrounding tree when navigating through an expanded folder.
        let mut folders = Vec::new();
        let mut seen = HashSet::new();
        for path in paths {
            let parent = path.parent();
            if parent.is_some_and(|p| seen.contains(p)) {
                continue;
            }
            let dir = if path.is_file() {
                parent.unwrap_or(path)
            } else {
                path.as_path()
            };
            if seen.insert(dir) {
                folders.push(dir);
            }
        }
        let Some(&first) = folders.first() else {
            return false;
        };
        self.pending_reveal = None;
        self.current = Some(first.to_path_buf());
        let keep = !demo
            && paths.len() == 1
            && self
                .rows
                .iter()
                .any(|r| r.node.folder && r.node.path == first);
        if !keep {
            self.scroll = 0.;
            self.jobs.clear();
            self.open.clear();
            self.roots.clear();
            self.cursor = None;
            // Do not list the same path twice when parent and child are both dropped.
            for path in folders {
                if path.ancestors().skip(1).any(|p| seen.contains(p)) {
                    continue;
                }
                self.roots.push(Node::new(path.to_owned(), true));
                self.load(path, wake);
            }
        } else {
            self.load(first, wake);
        }
        self.flatten(folders_only);
        !keep
    }

    pub fn refresh(&mut self, wake: &Waker) {
        for path in self.open.keys().cloned().collect::<Vec<_>>() {
            self.load(&path, wake);
        }
    }
    // Position an album below its preceding sibling, with room for its
    // tracks. For a virtual list, this works even before the row is mounted.
    fn show_near(&mut self, path: &Path, tx: &mut Tx) {
        for parent in path.ancestors() {
            if let Some(pos) = self.rows.iter().position(|r| r.node.path == parent) {
                self.cursor = Some(parent.to_owned());
                tx.scroll_to_instant("file-tree", 0., pos.saturating_sub(1) as f32 * HEIGHT);
                break;
            }
        }
    }

    pub fn poll(&mut self, folders_only: bool, tx: &mut Tx) -> bool {
        if self.jobs.is_empty() {
            return false;
        }
        let mut changed = false;
        self.jobs.retain(|path, job| {
            let result = Job::drain(job, 2).pop();
            if result.is_some() || job.is_none() {
                let branch = result.unwrap_or_else(|| Branch {
                    error: Some("Folder read interrupted".into()),
                    ..Default::default()
                });
                self.open.insert(path.clone(), branch);
                changed = true;
                false
            } else {
                true
            }
        });
        if changed {
            self.flatten(folders_only);
            if let Some(path) = self
                .pending_reveal
                .take_if(|path| path.parent().is_none_or(|p| !self.jobs.contains_key(p)))
                && self.cursor.as_ref() == Some(&path)
            {
                self.show_near(&path, tx);
            }
        }
        changed
    }

    pub fn flatten(&mut self, folders_only: bool) {
        self.rows.clear();
        let mut stack: Vec<_> = self.roots.iter().rev().map(|n| (n, 0)).collect();
        let mut visible = HashSet::new();
        while let Some((node, depth)) = stack.pop() {
            if folders_only && !node.folder {
                continue;
            }
            self.rows.push(Row {
                node: node.clone(),
                depth,
            });
            if node.folder
                && let Some(branch) = self.open.get(&node.path)
            {
                visible.insert(node.path.clone());
                stack.extend(branch.children.iter().rev().map(|child| (child, depth + 1)));
            }
        }
        self.jobs.retain(|p, _| visible.contains(p));
        self.open.retain(|p, _| visible.contains(p));
    }

    pub fn toggle(&mut self, path: &Path, folders_only: bool, wake: &Waker) {
        self.cursor = Some(path.to_owned());
        if self.open.remove(path).is_none() {
            self.load(path, wake);
        }
        self.flatten(folders_only);
    }
    #[cfg(any(test, feature = "snapshots"))]
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
}

impl State {
    pub fn reveal_current(&mut self, tx: &mut Tx) {
        if self.prefs.show_side
            && !self.prefs.folders_only
            && let Some(row) = self.library.current()
            && row.path.parent().is_some_and(|p| self.browser.expanded(p))
        {
            self.browser.cursor = Some(row.path.clone());
            tx.scroll_into_view_in("file-tree", node_key(&row.path, false));
        }
    }
    pub fn parent_folder(&mut self, tx: &mut Tx) {
        if self.library.demo {
            return;
        }
        let Some(parent) = self.browser.parent().map(Path::to_owned) else {
            return;
        };
        let b = &mut self.browser;
        let child = std::mem::replace(&mut b.roots, vec![Node::new(parent.clone(), true)]);
        b.pending_reveal = child.first().map(|n| n.path.clone());
        b.open.insert(
            parent.clone(),
            Branch {
                children: child,
                error: None,
            },
        );
        b.load(&parent, &self.wake);
        b.cursor.clone_from(&b.pending_reveal);
        b.flatten(self.prefs.folders_only);
        tx.scroll_to_instant("file-tree", 0., 0.);
        tx.instant();
    }
    pub fn favorite(&mut self, tx: &mut Tx) {
        let Some(path) = self.browser.current.clone().filter(|_| !self.library.demo) else {
            return;
        };
        let list = &mut self.prefs.favorites;
        if list.contains(&path) {
            list.retain(|p| p != &path);
        } else {
            list.insert(0, path);
            self.prefs.hide_favorites = false;
        }
        self.persist();
        tx.instant();
    }
    pub fn folders_only(&mut self, tx: &mut Tx) {
        self.prefs.folders_only = !self.prefs.folders_only;
        self.browser.flatten(self.prefs.folders_only);
        if let Some(path) = self
            .library
            .current()
            .map(|r| r.path.clone())
            .or_else(|| self.browser.current.clone())
        {
            self.browser.show_near(&path, tx);
        }
        self.persist();
        tx.instant();
    }
    pub fn tree_toggle(&mut self, path: &Path, tx: &mut Tx) {
        self.browser
            .toggle(path, self.prefs.folders_only, &self.wake);
        tx.instant();
    }
    pub fn tree_open(&mut self, node: &Node, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.poll_edits();
        self.browser.cursor = Some(node.path.clone());
        if node.folder {
            if self.library.demo {
                self.demo(tx);
            } else {
                self.open(vec![node.path.clone()], false, tx);
            }
        } else if let Some(&i) = self.library.index.get(&node.path) {
            if !self.library.order.contains(&i) {
                self.search = rune::TextEdit::new("");
                self.library.query.clear();
                self.library.rebuild();
            }
            // A Shift-click in the tree follows the displayed filenames.
            // Only include tracks visible in the table for the open album.
            let order = tx.mods().shift.then(|| {
                let mut visible = vec![false; self.library.rows.len()];
                for &index in &self.library.order {
                    visible[index] = true;
                }
                self.browser
                    .rows
                    .iter()
                    .filter(|r| !r.node.folder)
                    .filter_map(|r| self.library.index.get(&r.node.path).copied())
                    .filter(|&i| visible[i])
                    .collect::<Vec<_>>()
            });
            self.select_in(i, order.as_deref(), tx);
            if let Some(pos) = self.library.order.iter().position(|&n| n == i) {
                tx.scroll_to_instant(
                    "viewport",
                    0.,
                    pos.saturating_sub(2) as f32 * crate::ui::ROW_HEIGHT,
                );
            }
        } else if let Some(parent) = node.path.parent() {
            self.open(vec![parent.to_path_buf()], self.library.demo, tx);
            self.library.focus_on_discovery(node.path.clone());
        }
        tx.blur();
        tx.instant();
    }

    pub fn tree_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.mods != rune::Mods::NONE {
            return false;
        }
        let b = &self.browser;
        if b.rows.is_empty() {
            return false;
        }
        let index = b
            .rows
            .iter()
            .position(|r| Some(&r.node.path) == b.cursor.as_ref())
            .unwrap_or(0);
        let row = &b.rows[index];
        let node = row.node.clone();
        let next = match ev.key {
            Key::Up => index.saturating_sub(1),
            Key::Down => (index + 1).min(b.rows.len() - 1),
            Key::Home => 0,
            Key::End => b.rows.len() - 1,
            Key::Left if !b.expanded(&node.path) => b.rows[..index]
                .iter()
                .rposition(|r| r.depth < row.depth)
                .unwrap_or(index),
            Key::Right if b.expanded(&node.path) => {
                if b.rows.get(index + 1).is_some_and(|r| r.depth > row.depth) {
                    index + 1
                } else {
                    index
                }
            }
            Key::Left | Key::Right if node.folder => {
                self.tree_toggle(&node.path, tx);
                return true;
            }
            Key::Right => return true,
            Key::Enter => {
                self.tree_open(&node, tx);
                return true;
            }
            Key::Escape => {
                tx.blur();
                return true;
            }
            _ => return false,
        };
        let row = &b.rows[next];
        if next.abs_diff(index) > 1 {
            tx.scroll_to_instant("file-tree", 0., next.saturating_sub(1) as f32 * HEIGHT);
        }
        tx.scroll_into_view(row.node.key.clone());
        self.browser.cursor = Some(row.node.path.clone());
        tx.instant();
        true
    }
}
