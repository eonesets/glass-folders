// Кратко: прячет родные значки папок, у которых есть плитка. Если Проводник ещё не загрузил рабочий стол
// (автозапуск вместе с Windows), ждёт его и прячет папки потом, а не оставляет их видимыми.
//
// Why: autostart may run before Explorer lists the desktop. Icon spots are unknown then, and a folder
// without a spot used to stay visible next to its tile for the whole run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::ComponentHandle;
use windows::Win32::Foundation::POINT;

use crate::{desk, g, guard, model, plat};

/// One look at the Explorer desktop per this time while some spots are unknown.
const POLL: Duration = Duration::from_millis(500);
/// Looks after Explorer's desktop view is up. Still not listed -> it never will be (already hidden, demo desktop).
const LISTED_POLLS: u32 = 10;
/// Looks in total (~60 s), also when there is no Explorer desktop at all.
const MAX_POLLS: u32 = 120;

/// Real run (not a test, icons not kept on purpose): tiled folders' own desktop icons are hidden.
pub(crate) fn hides_icons() -> bool {
    std::env::var("GF_SCRIPT").is_err() && std::env::var("GF_KEEP_ICONS").is_err()
}

/// Home spot (icon place to restore on quit) per folder: where Explorer has the icon.
/// `give_up` = do not wait for Explorer any more: unlisted folders get their tile spot.
fn home_spots(folders: &[(PathBuf, POINT)], native: &HashMap<PathBuf, POINT>, give_up: bool) -> HashMap<PathBuf, POINT> {
    folders
        .iter()
        .filter_map(|(d, tile)| Some((d.clone(), native.get(d).copied().or(give_up.then_some(*tile))?)))
        .collect()
}

/// Spots saved first (a killed run gets them back), then icons hidden, guard process started once.
fn hide(homes: HashMap<PathBuf, POINT>) {
    if homes.is_empty() {
        return;
    }
    {
        let mut s = g().set.borrow_mut();
        s.homes.extend(homes.iter().map(|(d, p)| (d.to_string_lossy().into_owned(), [p.x, p.y])));
        model::save_settings(&s);
    }
    for (d, p) in &homes {
        desk::hide_folder(d, *p);
    }
    if !g().guard_on.replace(true) {
        guard::start();
    }
}

/// Tiled folders whose own icon is not hidden yet, with the spot of their tile.
fn pending() -> Vec<(PathBuf, POINT)> {
    let s = g().set.borrow();
    g().tiles
        .borrow()
        .iter()
        .filter(|(d, _)| !s.homes.contains_key(&*d.to_string_lossy()))
        .filter_map(|(d, t)| plat::rect_of(t.window()).map(|r| (d.clone(), POINT { x: r.left, y: r.top })))
        .collect()
}

/// App start: hide what Explorer already listed (`native`), keep looking for the rest. Call once.
pub(crate) fn start(native: &HashMap<PathBuf, POINT>) {
    if !hides_icons() {
        return;
    }
    g().set.borrow_mut().homes.clear(); // left by a killed run, already restored and merged into `native`
    hide(home_spots(&pending(), native, false));
    poll_later(0, 0);
}

/// The only retry chain: next look is scheduled by the previous one, ends when nothing is pending.
fn poll_later(polls: u32, listed: u32) {
    if pending().is_empty() {
        return;
    }
    slint::Timer::single_shot(POLL, move || {
        let view = desk::icon_positions();
        let (polls, listed) = (polls + 1, listed + view.is_some() as u32);
        let give_up = polls >= MAX_POLLS || listed >= LISTED_POLLS;
        hide(home_spots(&pending(), &view.unwrap_or_default(), give_up));
        if !give_up {
            poll_later(polls, listed);
        }
    });
}

/// Tile made while running: its folder icon goes away at once (unknown spot -> tile spot).
pub(crate) fn hide_new(dir: &Path, native: &HashMap<PathBuf, POINT>) {
    if hides_icons() {
        let new: Vec<_> = pending().into_iter().filter(|(d, _)| model::same_path(d, dir)).collect();
        hide(home_spots(&new, native, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // catches: autostart before Explorer is ready -> folder dropped as "no spot" and left visible forever,
    // or its real icon spot replaced by the tile spot too early
    #[test]
    fn unlisted_folder_waits_then_falls_back_to_tile_spot() {
        let (a, b) = (PathBuf::from(r"C:\d\A"), PathBuf::from(r"C:\d\B"));
        let folders = [(a.clone(), POINT { x: 1, y: 2 }), (b.clone(), POINT { x: 3, y: 4 })];
        let native = HashMap::from([(a.clone(), POINT { x: 50, y: 60 })]);

        let first = home_spots(&folders, &native, false);
        assert_eq!(first, HashMap::from([(a.clone(), POINT { x: 50, y: 60 })]));

        let last = home_spots(&folders, &native, true);
        assert_eq!(last, HashMap::from([(a, POINT { x: 50, y: 60 }), (b, POINT { x: 3, y: 4 })]));
    }
}
