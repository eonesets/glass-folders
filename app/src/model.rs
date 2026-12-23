// Кратко: чтение папки со стола (группы = подпапки), настройки в .glassfolder.json, раскладка групп по сетке.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Fluent-ish palette, 10 colors (same as mockup).
pub const PAL: [&str; 10] = [
    "#0078d4", "#00b7c3", "#10893e", "#8cbd18", "#ffb900", "#f7630c", "#e81123", "#e3008c",
    "#8764b8", "#7a7574",
];

pub const CELL: f32 = 76.0; // square slot
pub const GAP: f32 = 8.0;
pub const PITCH: f32 = CELL + GAP; // one grid step, same inside and between groups
// Panel grid: columns = PITCH, rows = half PITCH. Group of r slot rows = 2r+1 grid rows
// (extra half row = header 30 + bottom pad 12). So groups align on a free canvas.
pub const ROW: f32 = PITCH / 2.0;
pub const HEAD: f32 = 30.0; // group header (app.slint uses the same)

pub const LOOSE: &str = "سایر";
/// Pre-Persian configs keyed the loose (root) group as "Разное".
const LEGACY_LOOSE: &str = "Разное";
const CFG: &str = ".glassfolder.json";
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Config {
    pub color: Option<String>,
    pub cols: Option<u32>,
    pub order: Vec<String>,
    pub groups: BTreeMap<String, GroupCfg>,
    /// Tile on desktop: [x, y, w, h] physical px. None = auto place, default size.
    pub tile: Option<[i32; 4]>,
    /// launch count by item file name (tile shows most used first)
    pub uses: BTreeMap<String, u32>,
    /// Pinned open on the desktop: panel top-left [x, y] physical px (tile hidden). None = not pinned.
    pub pin: Option<[i32; 2]>,
    /// Group plates shown in the panel: 1..=4. None = 4 (min with group count).
    pub plates: Option<u32>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct GroupCfg {
    /// size in slots (cols x rows). None = auto from item count.
    pub w: Option<u32>,
    pub h: Option<u32>,
    pub color: Option<String>,
    /// place on panel grid: column, half-row. None = auto (first free spot).
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// item order by file name; unlisted items follow alphabetically.
    pub items: Vec<String>,
}

pub struct Group {
    pub name: String,
    pub dir: PathBuf,
    pub items: Vec<PathBuf>,
}

pub struct Folder {
    pub name: String,
    pub dir: PathBuf,
    pub cfg: Config,
    pub groups: Vec<Group>,
}

impl Folder {
    /// None = colorless (default). Color only when user picks one.
    pub fn tint(&self) -> Option<String> {
        self.cfg.color.clone()
    }
    pub fn group_tint(&self, i: usize) -> Option<String> {
        let g = &self.groups[i];
        self.cfg.groups.get(&g.name).and_then(|c| c.color.clone())
    }
    /// All items, most launched first; ties keep panel order (stable sort).
    pub fn top_items(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self.groups.iter().flat_map(|g| g.items.iter().cloned()).collect();
        let n = |p: &PathBuf| file_name(p).and_then(|k| self.cfg.uses.get(&k).copied()).unwrap_or(0);
        v.sort_by_key(|p| std::cmp::Reverse(n(p)));
        v
    }
}

/// +1 launch of `item` (inside folder `root`). Fresh cfg from disk, so nothing else is lost.
pub fn bump_use(root: &Path, item: &Path) {
    let Some(k) = file_name(item) else { return };
    let mut cfg = load_cfg(root);
    *cfg.uses.entry(k).or_insert(0) += 1;
    let _ = save_cfg(root, &cfg);
}

/// Shortcut renamed / gone: its launch count and place in its group follow the new name (None = forget).
pub fn rekey_item(root: &Path, old: &str, new: Option<&str>) {
    let mut cfg = load_cfg(root);
    if let Some(n) = cfg.uses.remove(old) {
        if let Some(new) = new {
            cfg.uses.insert(new.to_string(), n);
        }
    }
    for g in cfg.groups.values_mut() {
        if let Some(i) = g.items.iter().position(|k| k == old) {
            match new {
                Some(new) => g.items[i] = new.to_string(),
                None => {
                    g.items.remove(i);
                }
            }
        }
    }
    let _ = save_cfg(root, &cfg);
}

fn is_hidden(p: &Path) -> bool {
    fs::metadata(p)
        .map(|m| m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0)
        .unwrap_or(true)
}

fn is_item(p: &Path) -> bool {
    if p.is_dir() {
        return true;
    }
    let name = file_name(p).unwrap_or_default();
    !name.is_empty()
        && !name.eq_ignore_ascii_case(CFG)
        && !name.eq_ignore_ascii_case("desktop.ini")
        && !name.eq_ignore_ascii_case("thumbs.db")
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| !is_hidden(p)).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| name_of(p).to_lowercase());
    v
}

pub fn name_of(p: &Path) -> String {
    if p.is_dir() {
        p.file_name()
    } else {
        p.file_stem()
    }
    .map(|s| s.to_string_lossy().into_owned())
    .unwrap_or_default()
}

/// Folders on Desktop = widgets.
pub fn list_folders(desktop: &Path) -> Vec<PathBuf> {
    sorted_entries(desktop).into_iter().filter(|p| p.is_dir()).collect()
}

pub fn scan(dir: &Path) -> Folder {
    let cfg = load_cfg(dir);
    let mut groups = Vec::new();
    let mut loose = Vec::new();
    for p in sorted_entries(dir) {
        if p.is_dir() {
            let items: Vec<PathBuf> = sorted_entries(&p).into_iter().filter(|q| is_item(q)).collect();
            groups.push(Group { name: name_of(&p), dir: p, items });
        } else if is_item(&p) {
            loose.push(p);
        }
    }
    if !loose.is_empty() {
        groups.push(Group { name: LOOSE.into(), dir: dir.to_path_buf(), items: loose });
    }
    // Saved order first, then the rest as scanned (loose group already last).
    let rank = |g: &Group| cfg.order.iter().position(|n| *n == g.name).unwrap_or(usize::MAX);
    groups.sort_by_key(|g| rank(g));
    // user item order inside each group (stable sort keeps alphabetical for the rest)
    for g in &mut groups {
        if let Some(order) = cfg.groups.get(&g.name).map(|c| &c.items).filter(|o| !o.is_empty()) {
            g.items.sort_by_key(|p| order.iter().position(|n| Some(n.as_str()) == file_name(p).as_deref()).unwrap_or(usize::MAX));
        }
    }
    Folder { name: name_of(dir), dir: dir.to_path_buf(), cfg, groups }
}

pub fn load_cfg(dir: &Path) -> Config {
    let mut cfg: Config = fs::read_to_string(dir.join(CFG))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    cfg.migrate_legacy_loose();
    cfg
}

/// Write config as hidden file. Existing hidden file: truncate in place
/// (CREATE_ALWAYS fails on hidden files on Windows).
pub fn save_cfg(dir: &Path, cfg: &Config) -> std::io::Result<()> {
    let path = dir.join(CFG);
    let json = serde_json::to_string_pretty(cfg)?;
    let mut f = if path.exists() {
        fs::OpenOptions::new().write(true).truncate(true).open(&path)?
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(FILE_ATTRIBUTE_HIDDEN)
            .open(&path)?
    };
    f.write_all(json.as_bytes())
}

impl Config {
    /// Old configs saved the loose group under "Разное": keep its place/size/order as `LOOSE`.
    fn migrate_legacy_loose(&mut self) {
        for n in self.order.iter_mut().filter(|n| *n == LEGACY_LOOSE) {
            *n = LOOSE.to_string();
        }
        if let Some(c) = self.groups.remove(LEGACY_LOOSE) {
            self.groups.entry(LOOSE.to_string()).or_insert(c);
        }
    }
    /// Group folder renamed on disk: keep its color/size and place in order.
    pub fn rename_group(&mut self, old: &str, new: &str) {
        if let Some(c) = self.groups.remove(old) {
            self.groups.insert(new.to_string(), c);
        }
        for n in self.order.iter_mut().filter(|n| *n == old) {
            *n = new.to_string();
        }
    }
    /// Group folder gone: drop its settings (a later folder with same name starts clean).
    pub fn forget_group(&mut self, name: &str) {
        self.groups.remove(name);
        self.order.retain(|n| n != name);
    }
}

// ---------- file ops (drag in panel) ----------

/// Name of a freshly created group folder, in the UI language.
pub fn new_group_name(en: bool) -> &'static str {
    if en { "New group" } else { "گروه جدید" }
}

/// "name" for n = 1, else "name (n)" + optional extension.
fn numbered(stem: &str, ext: Option<&str>, n: u32) -> String {
    let base = if n == 1 { stem.to_string() } else { format!("{stem} ({n})") };
    match ext {
        Some(e) => format!("{base}.{e}"),
        None => base,
    }
}

/// Rename/move without ever replacing an existing target (std::fs::rename replaces files on Windows).
fn move_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_COPY_ALLOWED};
    unsafe { MoveFileExW(&HSTRING::from(src.as_os_str()), &HSTRING::from(dst.as_os_str()), MOVEFILE_COPY_ALLOWED) }
        .map_err(|e| std::io::Error::from_raw_os_error((e.code().0 & 0xffff) as i32))
}

/// Move `src` (file or dir) into `dst_dir`. Name taken -> " (2)", " (3)"... Returns new path.
pub fn move_into(src: &Path, dst_dir: &Path) -> std::io::Result<PathBuf> {
    if src.parent() == Some(dst_dir) {
        return Ok(src.to_path_buf());
    }
    let (stem, ext) = if src.is_dir() {
        (src.file_name(), None)
    } else {
        (src.file_stem(), src.extension().map(|e| e.to_string_lossy().into_owned()))
    };
    let stem = stem.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match move_unique(src, dst_dir, &stem, ext.as_deref(), |_| true) {
        Ok(p) => Ok(p),
        Err(e) if e.raw_os_error() == Some(17) && src.is_dir() => {
            let copied = copy_into(src, dst_dir)?;
            if let Err(rm_err) = fs::remove_dir_all(src) {
                let _ = fs::remove_dir_all(&copied);
                return Err(rm_err);
            }
            Ok(copied)
        }
        Err(e) => Err(e),
    }
}

/// Try target names stem, "stem (2)"... in dir until one is free. `ok` filters names we must not use.
fn move_unique(src: &Path, dir: &Path, stem: &str, ext: Option<&str>, ok: impl Fn(&str) -> bool) -> std::io::Result<PathBuf> {
    for n in 1..1000 {
        let name = numbered(stem, ext, n);
        if !ok(&name) {
            continue;
        }
        let dst = dir.join(&name);
        match move_no_replace(src, &dst) {
            Ok(()) => return Ok(dst),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"))
}

/// Create empty subfolder "New group" / "گروه جدید" (or " (2)"...) in `root`. Returns its name.
pub fn create_group(root: &Path, en: bool) -> std::io::Result<String> {
    for n in 1..1000 {
        let name = numbered(new_group_name(en), None, n);
        if name == LOOSE {
            continue;
        }
        match fs::create_dir(root.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"))
}

/// Rename group folder `old` in `root`. Name taken -> " (2)"... Returns final name.
/// `LOOSE` (the localized loose-group name) is reserved (= root files), never used as folder name.
pub fn rename_group(root: &Path, old: &str, new: &str) -> std::io::Result<String> {
    let dst = move_unique(&root.join(old), root, new, None, |n| n != LOOSE)?;
    Ok(name_of(&dst))
}

/// Remove `dir` only if it holds nothing at all (hidden files included). Returns true if removed.
pub fn remove_if_empty(dir: &Path) -> bool {
    let empty = fs::read_dir(dir).map(|mut rd| rd.next().is_none()).unwrap_or(false);
    // remove_dir (RemoveDirectoryW) also refuses non-empty dirs: second safety net
    empty && fs::remove_dir(dir).is_ok()
}

// ---------- external drop (files dragged in from Explorer / the desktop) ----------

/// Absolute path as lowercase components (Windows paths are case-insensitive). "." / ".." resolved.
fn norm(p: &Path) -> Vec<String> {
    use std::path::Component;
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut v: Vec<String> = Vec::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                v.pop();
            }
            c => v.push(c.as_os_str().to_string_lossy().to_lowercase()),
        }
    }
    v
}

/// Same file system path (case-insensitive).
pub fn same_path(a: &Path, b: &Path) -> bool {
    norm(a) == norm(b)
}

/// `src` may go into `dst_dir`: not the folder itself, not one of its own subfolders.
/// Compares whole path components ("Work" is not an ancestor of "Work2").
pub fn can_drop_into(src: &Path, dst_dir: &Path) -> bool {
    let (s, d) = (norm(src), norm(dst_dir));
    !(d.len() >= s.len() && d[..s.len()] == s[..])
}

/// (stem, extension) used for " (2)" numbering: folders keep their whole name.
fn split_name(src: &Path) -> (String, Option<String>) {
    let s = |o: Option<&std::ffi::OsStr>| o.map(|s| s.to_string_lossy().into_owned());
    if src.is_dir() {
        (s(src.file_name()).unwrap_or_default(), None)
    } else {
        (s(src.file_stem()).unwrap_or_default(), s(src.extension()))
    }
}

/// Copy `src` (file or whole folder) into `dst_dir`. Name taken -> " (2)", " (3)"...; never overwrites,
/// also when copying into its own folder. Source untouched. Returns the new path.
pub fn copy_into(src: &Path, dst_dir: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if !can_drop_into(src, dst_dir) {
        return Err(Error::new(ErrorKind::InvalidInput, "folder into itself"));
    }
    let is_dir = src.is_dir();
    let (stem, ext) = split_name(src);
    for n in 1..1000 {
        let dst = dst_dir.join(numbered(&stem, ext.as_deref(), n));
        // claim the name first (create_new / create_dir fail if it exists): no race, no overwrite
        let claimed = if is_dir {
            fs::create_dir(&dst)
        } else {
            fs::OpenOptions::new().write(true).create_new(true).open(&dst).map(|_| ())
        };
        match claimed {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        let done = if is_dir { copy_tree(src, &dst) } else { fs::copy(src, &dst).map(|_| ()) };
        return match done {
            Ok(()) => Ok(dst),
            Err(e) => {
                // half copy: take it back (only what we just made)
                let _ = if is_dir { fs::remove_dir_all(&dst) } else { fs::remove_file(&dst) };
                Err(e)
            }
        };
    }
    Err(Error::new(ErrorKind::AlreadyExists, "no free name"))
}

/// Copy the contents of folder `src` into existing folder `dst`. Linked folders (junctions) skipped.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    for e in fs::read_dir(src)? {
        let e = e?;
        let (from, to) = (e.path(), dst.join(e.file_name()));
        let t = e.file_type()?;
        if t.is_symlink() {
            if from.is_file() {
                fs::copy(&from, &to)?;
            }
        } else if t.is_dir() {
            fs::create_dir(&to)?;
            copy_tree(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Desktop folder (tile) that holds folder `dir`: `dir` itself or its ancestor right under `desktop`.
fn desk_root(dir: &Path, desktop: &Path) -> Option<PathBuf> {
    let (d, k) = (norm(dir), norm(desktop));
    if d.len() <= k.len() || d[..k.len()] != k[..] {
        return None;
    }
    // original spelling of that component (absolute() also resolves "..", like norm)
    let abs = std::path::absolute(dir).ok()?;
    Some(desktop.join(abs.components().nth(k.len())?))
}

#[derive(Debug, Default, Clone)]
pub struct DropResult {
    pub moved: Vec<PathBuf>,
    pub needs_shell: Vec<PathBuf>,
}

pub fn is_shell_fallback_err(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(e.raw_os_error(), Some(5 | 17 | 32))
}

/// Files / folders dragged in from outside (Explorer, the desktop) dropped into `dst_dir`.
/// Move (copy = false) or copy each source; skips missing ones and a folder into itself / its subfolder.
/// Move within its own folder = no-op. A shortcut moved out of a desktop folder takes its launch count
/// along (under its final name); the source folder forgets it (order, emptied group).
/// Returns moved paths and items that need an elevated/Shell move fallback (`needs_shell`).
pub fn external_drop_ex(srcs: &[PathBuf], dst_dir: &Path, desktop: &Path, copy: bool) -> DropResult {
    let mut res = DropResult::default();
    for src in srcs {
        if fs::symlink_metadata(src).is_err() || !can_drop_into(src, dst_dir) {
            continue;
        }
        if copy {
            match copy_into(src, dst_dir) {
                Ok(p) => res.moved.push(p),
                Err(e) => eprintln!("glass-folders: copy {} -> {}: {e}", src.display(), dst_dir.display()),
            }
            continue;
        }
        let parent = src.parent().map(Path::to_path_buf).unwrap_or_default();
        if same_path(&parent, dst_dir) {
            res.moved.push(src.clone()); // already there
            continue;
        }
        let moved = match move_into(src, dst_dir) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("glass-folders: move {} -> {}: {e}", src.display(), dst_dir.display());
                if is_shell_fallback_err(&e) {
                    res.needs_shell.push(src.clone());
                }
                continue;
            }
        };
        carry_uses(&parent, src, &moved, dst_dir, desktop);
        res.moved.push(moved);
    }
    res
}

/// Files / folders dragged in from outside (Explorer, the desktop) dropped into `dst_dir`.
/// Returns where each accepted item is now (see `external_drop_ex` for shell-fallback items).
#[cfg(test)]
pub fn external_drop(srcs: &[PathBuf], dst_dir: &Path, desktop: &Path, copy: bool) -> Vec<PathBuf> {
    external_drop_ex(srcs, dst_dir, desktop, copy).moved
}

/// After `src` (in folder `parent`) moved to `moved` (in `dst_dir`): launch count + group order follow.
fn carry_uses(parent: &Path, src: &Path, moved: &Path, dst_dir: &Path, desktop: &Path) {
    let Some(src_root) = desk_root(parent, desktop) else { return }; // loose desktop file: no count
    let old = file_name(src).unwrap_or_default();
    let new = file_name(moved).unwrap_or_default();
    let dst_root = desk_root(dst_dir, desktop);
    let same_root = dst_root.as_deref().is_some_and(|d| same_path(d, &src_root));
    let mut cfg = load_cfg(&src_root);
    let n = if same_root { cfg.uses.get(&old).copied() } else { cfg.uses.remove(&old) };
    if same_root {
        if let (Some(n), true) = (n, old != new) {
            cfg.uses.remove(&old);
            cfg.uses.insert(new.clone(), n);
        }
    }
    // source group (a direct subfolder of the folder, or its loose items) forgets the item
    let in_group = parent.parent().is_some_and(|pp| same_path(pp, &src_root));
    let gname = if in_group { name_of(parent) } else { LOOSE.to_string() };
    if let Some(gc) = cfg.groups.get_mut(&gname) {
        gc.items.retain(|k| *k != old);
    }
    if in_group && remove_if_empty(parent) {
        cfg.forget_group(&gname);
    }
    let _ = save_cfg(&src_root, &cfg);
    if let (false, Some(dr), Some(n)) = (same_root, dst_root, n) {
        let mut c = load_cfg(&dr);
        *c.uses.entry(new).or_insert(0) += n;
        let _ = save_cfg(&dr, &c);
    }
}

// ---------- desktop folder sync (watcher) ----------

/// Desktop folders vs tiles. added = new visible folders, removed = tiles whose folder is gone,
/// kept = tiles still there (hidden ones too: the app hides tiled folders itself).
#[derive(Debug, Default, Clone)]
pub struct FolderDiff {
    pub added: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
}

/// What changed on the desktop since tiles `current` were made. User-hidden folders never become tiles.
pub fn sync_plan(desktop: &Path, current: &[PathBuf]) -> FolderDiff {
    let cur: Vec<Vec<String>> = current.iter().map(|p| norm(p)).collect();
    let mut d = FolderDiff::default();
    for p in current {
        if p.is_dir() {
            d.kept.push(p.clone());
        } else {
            d.removed.push(p.clone());
        }
    }
    // list_folders: visible folders only, sorted like the start-up tiles
    d.added = list_folders(desktop).into_iter().filter(|p| !cur.contains(&norm(p))).collect();
    d
}

/// Watcher: change of `rel` (relative to the desktop) is our own config file -> no resync.
pub fn ignored_change(rel: &Path) -> bool {
    rel.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(CFG))
}

/// User-typed folder name -> valid Windows name. Empty = invalid.
pub fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c)).collect();
    s.trim().trim_end_matches(['.', ' ']).to_string()
}

/// App-wide settings (not per folder): %APPDATA%/glass-folders/settings.json
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// shortcut names under icons (panel)
    pub labels: bool,
    /// group titles (panel). Off: only the color dot stays.
    pub names: bool,
    /// group color dots (panel). Off with names off: plain plates.
    pub dots: bool,
    /// 0 dense .. 2 clear
    pub glass: i32,
    /// groups pulled to: 0 nowhere (free), 1 top-left, 2 top-right
    pub gravity: i32,
    /// desktop tiles land on the icon grid (else free place)
    pub snap: bool,
    /// folder name + color dot in the panel header
    pub ptitle: bool,
    /// folder name under the desktop tile. Off: tile shrinks to square cells.
    pub tnames: bool,
    /// folder icons parked away by a running app: path -> home spot [x, y] (screen px).
    /// Non-empty at start = last run was killed -> put them back.
    pub homes: BTreeMap<String, [i32; 2]>,
    /// icon size: 0 small, 1 medium, 2 large = zoom of panels and tiles (ZOOM)
    pub isize: i32,
    /// UI language: 0 Persian, 1 English. Default: Windows UI language (Persian -> 0, else 1).
    pub lang: i32,
    /// v1.2: note formatting toolbar pops up while a note is edited. Default on.
    #[serde(default = "default_true")]
    pub note_toolbar: bool,
    /// Desktop sidebar edge: 0 left, 1 top, 2 right (attached mode).
    #[serde(default)]
    pub sidebar_pos: i32,
    /// Sidebar floats freely on the desktop instead of docking to an edge.
    #[serde(default)]
    pub sidebar_floating: bool,
    /// Collapsed sidebar shows pinned app icons (on) or only a thin strip (off).
    #[serde(default = "default_true")]
    pub sidebar_icons: bool,
    /// Floating sidebar home: top-left [x, y] physical px of the collapsed pill. None = default spot.
    #[serde(default)]
    pub sidebar_float_pos: Option<[i32; 2]>,
    /// Shortcuts explicitly pinned to the sidebar (paths, first existing ones win).
    #[serde(default)]
    pub sidebar_pins: Vec<String>,
    /// Shortcuts removed from the sidebar (never shown, even if most launched).
    #[serde(default)]
    pub sidebar_hidden: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// Window zoom per icon size setting.
pub const ZOOM: [f32; 3] = [0.85, 1.0, 1.2];

impl Settings {
    pub fn zoom(&self) -> f32 {
        ZOOM[self.isize.clamp(0, 2) as usize]
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings { labels: true, names: true, dots: true, glass: 1, gravity: 1, snap: true, ptitle: true, tnames: true, homes: BTreeMap::new(), isize: 1, lang: sys_lang(), note_toolbar: true, sidebar_pos: 0, sidebar_floating: false, sidebar_icons: true, sidebar_float_pos: None, sidebar_pins: Vec::new(), sidebar_hidden: Vec::new() }
    }
}

/// Windows UI language -> 0 Persian, 1 English (anything not Persian).
fn sys_lang() -> i32 {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x3ff == 0x29 { 0 } else { 1 } // 0x29 = LANG_PERSIAN
}

impl Settings {
    pub fn en(&self) -> bool {
        self.lang == 1
    }
}

fn settings_path() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("glass-folders").join("settings.json")
}

pub fn load_settings() -> Settings {
    fs::read_to_string(settings_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_settings(s: &Settings) {
    let p = settings_path();
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    if let Ok(j) = serde_json::to_string_pretty(s) {
        let _ = fs::write(p, j);
    }
}

// ---------- v1.2 Block B: pinned folder chrome (header) auto-collapse ----------
// Pinned folder chrome (auto-collapse header). Tests: chrome_tests.rs.

/// Panel paddings (logical px). Open = same as app.slint Panel (pad 16, header 48); closed = thin frame.
const CHROME_PAD: f32 = 16.0;
const CHROME_TOP: f32 = 48.0;
const FRAME_PAD: f32 = 10.0;
const SETTINGS_PAGE: i32 = 1;
const FOLDER_PAGE: i32 = 0;

/// Input events for the pinned-panel header (chrome) state machine.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeEvent {
    /// click on empty space / thin frame of the panel
    ClickEmpty,
    /// click on a shortcut slot (launches)
    ClickSlot,
    /// window lost focus (no modal menu / rename / "+" popup open)
    Deactivate,
    Escape,
    /// pin button: new pinned state
    TogglePin(bool),
    /// gear: settings page
    OpenSettings,
}

/// Next (chrome_open, page) of a folder panel after `ev`. `pinned` = state before the event.
/// Unpinned folders always keep their header (they close on focus loss instead).
#[allow(dead_code)]
pub fn pinned_chrome_next_state(pinned: bool, chrome_open: bool, page: i32, ev: ChromeEvent) -> (bool, i32) {
    let (open, page) = match ev {
        ChromeEvent::ClickSlot => (chrome_open, page),
        ChromeEvent::ClickEmpty => (true, page),
        ChromeEvent::Deactivate => (false, FOLDER_PAGE),
        ChromeEvent::Escape if page == SETTINGS_PAGE => (true, FOLDER_PAGE),
        ChromeEvent::Escape => (false, FOLDER_PAGE),
        ChromeEvent::OpenSettings => (true, SETTINGS_PAGE),
        // pin button lives in the open header: keep it open (and the page) until focus leaves
        ChromeEvent::TogglePin(_) => (true, page),
    };
    let still_pinned = match ev {
        ChromeEvent::TogglePin(on) => on,
        _ => pinned,
    };
    (open || !still_pinned, page)
}

/// Window rect (physical px) of a pinned panel whose groups' top-left stays at `anchor_groups_origin` (physical px).
/// grid_w / grid_h / min_w = logical px. Chrome open: pad 16, top 48 (+32 w, +64 h, w >= min_w).
/// Chrome closed: thin frame pad 10 all sides. Result clamped into `wa`.
#[allow(dead_code)]
pub fn pinned_chrome_geometry(
    anchor_groups_origin: [i32; 2],
    grid_w: f32,
    grid_h: f32,
    min_w: f32,
    scale: f32,
    chrome_open: bool,
    wa: windows::Win32::Foundation::RECT,
) -> windows::Win32::Foundation::RECT {
    let px = |v: f32| (v * scale).round() as i32;
    let (side, top, w, h) = if chrome_open {
        (CHROME_PAD, CHROME_TOP, (grid_w + 2.0 * CHROME_PAD).max(min_w), grid_h + CHROME_TOP + CHROME_PAD)
    } else {
        (FRAME_PAD, FRAME_PAD, grid_w + 2.0 * FRAME_PAD, grid_h + 2.0 * FRAME_PAD)
    };
    let (w, h) = (px(w), px(h));
    // clamp moves the window, never shrinks it (unless it is bigger than the work area)
    let fit = |start: i32, size: i32, lo: i32, hi: i32| start.min(hi - size).max(lo);
    let left = fit(anchor_groups_origin[0] - px(side), w, wa.left, wa.right);
    let top = fit(anchor_groups_origin[1] - px(top), h, wa.top, wa.bottom);
    windows::Win32::Foundation::RECT { left, top, right: left + w, bottom: top + h }
}

/// Optional hex -> (color, has_color). No color = transparent.
pub fn tint(hex: &Option<String>) -> (slint::Color, bool) {
    match hex {
        Some(h) => (color(h), true),
        None => (slint::Color::from_argb_u8(0, 0, 0, 0), false),
    }
}

pub fn color(hex: &str) -> slint::Color {
    let h = hex.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0x0078d4);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn hex(c: slint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}


/// File name with extension (key in GroupCfg.items).
pub fn file_name(p: &Path) -> Option<String> {
    p.file_name().map(|s| s.to_string_lossy().into_owned())
}

// ---------- layout: free grid of groups ----------

thread_local! {
    /// Half-rows of group header: 1 (title / dot shown) or 0 (plain plate, hugs its slots).
    static HDR: std::cell::Cell<i32> = const { std::cell::Cell::new(1) };
}

/// Groups have a header row (title or dot) or not. Changes GRect height for a slot count.
pub fn set_header(on: bool) {
    HDR.with(|h| h.set(i32::from(on)));
}

/// Group rect on the panel grid. x, w in columns; y, h in half-rows (h = 2 * slot rows + head).
/// `head` = half-rows of plate header: 1 when the title/dot row is shown, 0 for a merged or plain plate.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub head: i32,
}

impl GRect {
    pub fn slots(w: i32, rows: i32, x: i32, y: i32) -> GRect {
        GRect::slots_h(w, rows, x, y, HDR.with(|h| h.get()))
    }
    pub fn slots_h(w: i32, rows: i32, x: i32, y: i32, head: i32) -> GRect {
        GRect { x, y, w, h: 2 * rows + head, head }
    }
    pub fn rows(&self) -> i32 {
        (self.h - self.head) / 2
    }
    pub fn hits(&self, o: &GRect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
    /// pixel rect (x, y, w, h) inside the panel grid area
    pub fn px(&self) -> [f32; 4] {
        [self.x as f32 * PITCH, self.y as f32 * ROW, self.w as f32 * PITCH - GAP, self.h as f32 * ROW - GAP]
    }
}

/// Overlaps -> push groups down until none overlap. `first` keeps its place (the one being dragged);
/// the rest go top-to-bottom, each moved just below whatever it hits. Never moves anything up.
pub fn resolve(r: &mut [GRect], first: Option<usize>) {
    let mut order: Vec<usize> = (0..r.len()).filter(|&i| Some(i) != first).collect();
    order.sort_by_key(|&i| (r[i].y, r[i].x));
    let mut placed: Vec<usize> = first.into_iter().collect();
    for i in order {
        while let Some(b) = placed.iter().filter(|&&p| r[p].hits(&r[i])).map(|&p| r[p].y + r[p].h).max() {
            r[i].y = b;
        }
        placed.push(i);
    }
}

/// Grid extent (cols, half-rows) of all rects.
pub fn extent(r: &[GRect]) -> (i32, i32) {
    r.iter().fold((0, 0), |(c, h), g| (c.max(g.x + g.w), h.max(g.y + g.h)))
}

/// Near-square size that fits n items, width/rows capped (default 3x3: 8 shortcuts + more).
pub fn auto_size(n: usize, maxw: u32, maxh: u32) -> (u32, u32) {
    let n = n.max(1) as f64;
    let w = (n.sqrt().ceil() as u32).clamp(1, maxw.max(1));
    let h = ((n / w as f64).ceil() as u32).clamp(1, maxh.max(1));
    (w, h)
}

/// Auto grid: 3 columns × 3 rows = 9 cells by default; with more than 9 items the last cell
/// becomes "+N / بیشتر" (8 shortcuts shown, the rest unfold). Saved w/h override it.
const AUTO_COLS: u32 = 3;
const AUTO_ROWS: u32 = 3;
const AUTO_COLS_MAX: u32 = 12;

/// Smallest capacity of a folded plate (slots, including the "+N" cell when it overflows):
/// a box must show at least 3 shortcuts, never just a "+N" cell or 1-2 icons + "+N".
pub fn min_capacity(n_items: usize) -> i32 {
    if n_items <= 3 {
        n_items.max(1) as i32
    } else {
        4
    }
}

/// Grow a saved w x rows plate up to `min_capacity` (grow the smaller side first, width on ties),
/// so resizing/config can never produce a box with fewer than 3 shortcuts visible.
pub fn grow_to_min(mut w: i32, mut rows: i32, n_items: usize) -> (i32, i32) {
    let min = min_capacity(n_items);
    while w * rows < min {
        if w <= rows {
            w += 1;
        } else {
            rows += 1;
        }
    }
    (w, rows)
}

/// Number of plates a folder shows: 1..=4 (default 4), never more than its groups.
pub fn plate_count(cfg: &Config, groups: usize) -> usize {
    if groups == 0 {
        return 0;
    }
    cfg.plates.unwrap_or(4).clamp(1, 4).min(groups as u32) as usize
}

/// Groups per plate (in folder order). One plate per group when the count >= group count;
/// otherwise `plate_count` contiguous plates balancing item counts (DP, deterministic).
pub fn plates(f: &Folder) -> Vec<Vec<usize>> {
    let n = f.groups.len();
    if n == 0 {
        return Vec::new();
    }
    let k = plate_count(&f.cfg, n);
    if k >= n {
        return (0..n).map(|i| vec![i]).collect();
    }
    let w: Vec<usize> = f.groups.iter().map(|g| g.items.len().max(1)).collect();
    let mut pre = vec![0usize; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i] + w[i];
    }
    // best[c][i] = (max chunk weight, sum of squared chunk weights) for first i groups in c plates
    let inf = (usize::MAX, usize::MAX);
    let mut best = vec![vec![inf; n + 1]; k + 1];
    let mut cut = vec![vec![0usize; n + 1]; k + 1];
    best[0][0] = (0, 0);
    for c in 1..=k {
        for i in c..=n {
            for j in (c - 1)..i {
                let (m, s) = best[c - 1][j];
                if m == usize::MAX {
                    continue;
                }
                let cw = pre[i] - pre[j];
                let cand = (m.max(cw), s + cw * cw);
                if cand < best[c][i] {
                    best[c][i] = cand;
                    cut[c][i] = j;
                }
            }
        }
    }
    let mut out = vec![Vec::new(); k];
    let mut i = n;
    for c in (1..=k).rev() {
        let j = cut[c][i];
        out[c - 1] = (j..i).collect();
        i = j;
    }
    out
}

/// Rects of all plates: saved place/size, else auto size + first free spot.
#[cfg(test)]
pub fn layout(f: &Folder, gravity: i32) -> Vec<GRect> {
    let p = plates(f);
    layout_plates(f, &p, gravity)
}

/// Rects of the given plates (see `plates`): a single-group plate uses that group's saved
/// place/size/header; a merged plate (several groups, no title) uses its first group's keys.
pub fn layout_plates(f: &Folder, plates: &[Vec<usize>], gravity: i32) -> Vec<GRect> {
    let total: usize = plates
        .iter()
        .map(|m| m.iter().map(|&gi| f.groups[gi].items.len()).sum::<usize>().max(1))
        .sum();
    let cols = f.cfg.cols.unwrap_or_else(|| ((total as f64 * 1.6).sqrt().round() as u32).clamp(4, AUTO_COLS_MAX)) as i32;
    let mut rects = Vec::new();
    let mut placed = Vec::new(); // plates with saved place
    for (i, members) in plates.iter().enumerate() {
        let Some(&first) = members.first() else { continue };
        let n_items: usize = members.iter().map(|&gi| f.groups[gi].items.len()).sum();
        let c = f.cfg.groups.get(&f.groups[first].name);
        // panel hugs its groups: no padding to a minimum width
        let (aw, ah) = auto_size(n_items, AUTO_COLS, AUTO_ROWS);
        // saved size never wider / taller than its items need (old builds padded to 3 cols -> empty cells)
        let n = n_items.max(1) as u32;
        let w = c.and_then(|c| c.w).unwrap_or(aw).clamp(1, n) as i32;
        let h = c.and_then(|c| c.h).unwrap_or(ah).clamp(1, n.div_ceil(w as u32)) as i32;
        let (w, h) = grow_to_min(w, h, n_items);
        // a folder with a single plate has nothing to be placed relative to: never keep stale
        // coords from an earlier multi-plate layout (they left empty columns/rows around the box)
        let pos = if plates.len() == 1 { None } else { c.and_then(|c| c.x.zip(c.y)) };
        let (x, y) = pos.unwrap_or((-1, -1));
        if pos.is_some() {
            placed.push(i);
        }
        let head = if members.len() > 1 { 0 } else { HDR.with(|h| h.get()) };
        rects.push(GRect::slots_h(w, h, x.max(0), y.max(0), head));
    }
    // saved ones: fix overlaps (a group may have grown since)
    let mut fixed: Vec<GRect> = placed.iter().map(|&i| rects[i]).collect();
    resolve(&mut fixed, None);
    for (k, &i) in placed.iter().enumerate() {
        rects[i] = fixed[k];
    }
    // others: first free spot, row by row
    for i in 0..rects.len() {
        if placed.contains(&i) {
            continue;
        }
        let mut r = rects[i];
        let span = cols.max(r.w);
        'find: for y in 0.. {
            for x in 0..=span - r.w {
                r.x = x;
                r.y = y;
                if !fixed.iter().any(|o| o.hits(&r)) {
                    break 'find;
                }
            }
        }
        rects[i] = r;
        fixed.push(r);
        placed.push(i);
    }
    settle(&mut rects, gravity);
    rects
}

/// Gravity: 0 none, 1 top-left, 2 top-right. Each group slides up as far as it can, then sideways;
/// repeat until nothing moves. Right edge for top-right = current extent. Never creates overlaps.
pub fn settle(r: &mut [GRect], gravity: i32) {
    if gravity == 0 {
        return;
    }
    let right = extent(r).0;
    let dx = if gravity == 2 { 1 } else { -1 };
    let free = |r: &[GRect], i: usize, g: GRect| {
        g.x >= 0 && g.y >= 0 && g.x + g.w <= right && !r.iter().enumerate().any(|(j, o)| j != i && o.hits(&g))
    };
    for _ in 0..64 {
        let mut moved = false;
        let mut order: Vec<usize> = (0..r.len()).collect();
        order.sort_by_key(|&i| (r[i].y, r[i].x * -dx));
        for i in order {
            for step in [(0, -1), (dx, 0)] {
                loop {
                    let g = GRect { x: r[i].x + step.0, y: r[i].y + step.1, ..r[i] };
                    if !free(r, i, g) {
                        break;
                    }
                    r[i] = g;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
}

/// Plate nearest the panel's bottom-left corner (owner of the bottom-left resize grip).
pub fn left_grip(r: &[GRect]) -> Option<usize> {
    let (_, gh) = extent(r);
    let bottom = gh as f32 * ROW - GAP;
    r.iter()
        .enumerate()
        .min_by(|(i, a), (j, b)| {
            let dist = |g: &GRect| {
                let dx = g.x as f32 * PITCH;
                let dy = (g.y + g.h) as f32 * ROW - GAP - bottom;
                dx * dx + dy * dy
            };
            dist(a).partial_cmp(&dist(b)).unwrap_or(std::cmp::Ordering::Equal).then(i.cmp(j))
        })
        .map(|(i, _)| i)
}

/// Panel grid size in px for rects (+ extra free cols / half-rows). No minimum: the window hugs the
/// groups (header buttons keep it >= PANEL_MIN_W, see app.slint).
pub fn grid_px(r: &[GRect], extra_c: i32, extra_r: i32) -> (f32, f32) {
    let (c, h) = extent(r);
    let c = (c + extra_c).max(1);
    let h = (h + extra_r).max(3); // smallest group: 1 slot row = 3 half-rows
    (c as f32 * PITCH - GAP, h as f32 * ROW - GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> GRect {
        GRect { x, y, w, h, head: HDR.with(|h| h.get()) }
    }

    #[test]
    fn top_items_by_uses() {
        let items = |v: &[&str]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut f = Folder { name: "x".into(), dir: "x".into(), cfg: Config::default(), groups: vec![] };
        f.groups.push(Group { name: "a".into(), dir: "a".into(), items: items(&["a/one.lnk", "a/two.lnk"]) });
        f.groups.push(Group { name: "b".into(), dir: "b".into(), items: items(&["b/three.lnk", "b/four.lnk"]) });
        f.cfg.uses.insert("four.lnk".into(), 5);
        f.cfg.uses.insert("two.lnk".into(), 2);
        assert_eq!(f.top_items(), items(&["b/four.lnk", "a/two.lnk", "a/one.lnk", "b/three.lnk"]));
    }

    #[test]
    fn settle_top_left() {
        let mut v = vec![r(0, 0, 2, 3), r(4, 6, 1, 3), r(1, 9, 1, 3)];
        settle(&mut v, 1);
        // up first (third one stops under the first), then left
        assert_eq!(v, vec![r(0, 0, 2, 3), r(2, 0, 1, 3), r(0, 3, 1, 3)]);
    }

    #[test]
    fn settle_top_right() {
        // right edge = extent (5 cols)
        let mut v = vec![r(0, 0, 2, 3), r(4, 6, 1, 3)];
        settle(&mut v, 2);
        // mirror of top-left: first slides to the right edge, second stops under it
        assert_eq!(v, vec![r(3, 0, 2, 3), r(4, 3, 1, 3)]);
    }

    #[test]
    fn settle_none_keeps() {
        let mut v = vec![r(3, 5, 2, 3)];
        settle(&mut v, 0);
        assert_eq!(v, vec![r(3, 5, 2, 3)]);
    }

    #[test]
    fn settle_no_overlap() {
        let mut v = vec![r(0, 0, 3, 5), r(0, 5, 1, 3), r(2, 9, 2, 3), r(5, 2, 1, 7)];
        settle(&mut v, 1);
        for i in 0..v.len() {
            for j in 0..i {
                assert!(!v[i].hits(&v[j]), "{:?} hits {:?}", v[i], v[j]);
            }
        }
    }

    fn folder_with(groups: &[(&str, usize)]) -> Folder {
        let mk = |name: &str, n: usize| Group {
            name: name.into(),
            dir: PathBuf::from(name),
            items: (0..n).map(|i| PathBuf::from(format!("{name}/{i}.lnk"))).collect(),
        };
        Folder {
            name: "x".into(),
            dir: "x".into(),
            cfg: Config::default(),
            groups: groups.iter().map(|(name, n)| mk(name, *n)).collect(),
        }
    }

    #[test]
    fn plates_merge_by_count_balancing_items() {
        let mut f = folder_with(&[("a", 2), ("b", 1), ("c", 1)]);
        // default 4 -> min(4, groups) = one plate per group
        assert_eq!(plates(&f), vec![vec![0], vec![1], vec![2]]);
        f.cfg.plates = Some(2);
        assert_eq!(plates(&f), vec![vec![0], vec![1, 2]]);
        f.cfg.plates = Some(1);
        assert_eq!(plates(&f), vec![vec![0, 1, 2]]);
        f.groups.clear();
        assert!(plates(&f).is_empty());
    }

    #[test]
    fn auto_grid_defaults_to_3x3_so_8_items_and_more() {
        let f = folder_with(&[("a", 14)]);
        let r = layout(&f, 0);
        assert_eq!(r.len(), 1);
        // 3x3 cells = 9 slots: 8 shortcuts + "+6" in the last cell
        assert_eq!((r[0].w, r[0].rows()), (3, 3));
        // small groups still hug their items (2 items = 2x1)
        let f = folder_with(&[("a", 2)]);
        let r = layout(&f, 0);
        assert_eq!((r[0].w, r[0].rows()), (2, 1));
        // saved size still wins over the 3x3 default
        let mut f = folder_with(&[("a", 14)]);
        f.cfg.groups.insert("a".into(), GroupCfg { w: Some(4), h: Some(2), ..Default::default() });
        let r = layout(&f, 0);
        assert_eq!((r[0].w, r[0].rows()), (4, 2));
    }

    #[test]
    fn merged_plate_layout_has_no_header() {
        let mut f = folder_with(&[("a", 2), ("b", 1), ("c", 1)]);
        f.cfg.plates = Some(1);
        let r = layout(&f, 0);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].head, r[0].w, r[0].rows(), r[0].h), (0, 2, 2, 4));
        // single-group plates keep the header half-row
        f.cfg.plates = None;
        let r = layout(&f, 0);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|g| g.head == 1));
        assert_eq!(r[0].rows(), 1);
    }

    #[test]
    fn left_grip_picks_plate_nearest_panel_bottom_left() {
        let r = |x, y, w, h| GRect { x, y, w, h, head: 1 };
        assert_eq!(left_grip(&[r(0, 0, 2, 3), r(2, 0, 1, 3), r(3, 0, 1, 3)]), Some(0));
        assert_eq!(left_grip(&[r(0, 0, 1, 3), r(0, 3, 1, 3)]), Some(1));
        assert_eq!(left_grip(&[r(0, 0, 1, 3), r(4, 0, 1, 6)]), Some(0));
        assert_eq!(left_grip(&[]), None);
    }

    #[test]
    fn folded_plate_always_shows_at_least_3_shortcuts() {
        // 14 items (the reported one-box Demo): a stale 1x1 saves no longer gives a lone "+14"
        let mut f = folder_with(&[("Apps", 4), ("Games", 3), ("Work", 4), ("Misc", 3)]);
        f.cfg.plates = Some(1);
        f.cfg.groups.insert(
            "Apps".into(),
            GroupCfg { w: Some(1), h: Some(1), x: Some(1), y: Some(0), ..Default::default() },
        );
        let r = layout(&f, 0);
        assert_eq!((r[0].x, r[0].y, r[0].w, r[0].rows()), (0, 0, 2, 2)); // 3 shortcuts + "+11"
        assert_eq!(r[0].x, 0, "single plate is anchored at the panel corner, no empty left column");
        // minimizing a plate with 4+ items snaps back to 2x2
        f.cfg.groups.get_mut("Apps").unwrap().w = Some(1);
        f.cfg.groups.get_mut("Apps").unwrap().h = Some(2);
        let r = layout(&f, 0);
        assert_eq!((r[0].w, r[0].rows()), (2, 2));
        // a plate with 3 items still fits all 3 (2x2); with 2 items 2x1 shows both
        assert_eq!(grow_to_min(1, 1, 3), (2, 2));
        assert_eq!(grow_to_min(1, 1, 2), (2, 1));
        assert_eq!(grow_to_min(1, 3, 14), (2, 3)); // 2x3 = 6 cells -> 5 shortcuts + "+N"
        assert_eq!(grow_to_min(2, 2, 14), (2, 2));
        // a single-group plate with saved x/y also anchors at 0,0
        let mut f = folder_with(&[("a", 5)]);
        f.cfg.groups.insert("a".into(), GroupCfg { x: Some(3), y: Some(4), ..Default::default() });
        let r = layout(&f, 0);
        assert_eq!((r[0].x, r[0].y), (0, 0));
        // several plates keep their saved positions
        let mut f = folder_with(&[("a", 2), ("b", 2)]);
        f.cfg.groups.insert("b".into(), GroupCfg { x: Some(3), y: Some(0), ..Default::default() });
        let r = layout(&f, 0);
        assert_eq!((r[1].x, r[1].y), (3, 0));
    }

    #[test]
    fn legacy_loose_group_cfg_migrates() {
        let legacy = LEGACY_LOOSE;
        let json = format!(r#"{{"order":["Docs","{legacy}"],"groups":{{"{legacy}":{{"x":3,"y":6,"w":2}}}}}}"#);
        let mut c: Config = serde_json::from_str(&json).unwrap();
        c.migrate_legacy_loose();
        assert_eq!(c.order, vec!["Docs".to_string(), LOOSE.to_string()]);
        let g = c.groups.get(LOOSE).expect("loose group kept");
        assert_eq!((g.x, g.y, g.w), (Some(3), Some(6), Some(2)));
        assert!(c.groups.get(legacy).is_none());
    }
}
