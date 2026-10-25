//! The browse menus of a Rekordbox stick: which categories (Artist, Album,
//! Genre...) and sort options a player offers and in what order, the
//! default right-hand column, and the names of the eight colour comments.
//! Rekordbox's "Category", "Sort", "Column" and "Color" preferences.
//!
//! A stick holds them twice, once per format: in `exportLibrary.db`
//! (OneLibrary, read by newer players) and in `export.pdb` (read by older
//! ones: tables 0x11 categories and 0x12 sorts, 8-byte rows). Both are
//! written together so every player sees the same menus. In the old format
//! a category row is `menu id, category id, code | hidden bit, position`
//! and a sort row `menu id, sort id, hidden flag | position << 8, 0`; only
//! those fields change, rows are never added or removed, and a table that
//! doesn't have exactly the rows of the new format is refused.

use std::path::Path;

use rbox::one_library::OneLibrary;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

const DB: &str = "PIONEER/rekordbox/exportLibrary.db";
const PDB: &str = "PIONEER/rekordbox/export.pdb";

/// A category or sort option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: i32,
    pub name: String,
    /// Offered by the player (else it's in the "inactive" list).
    pub visible: bool,
    /// Rekordbox won't let it be switched off (Track, Playlist, ...).
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorName {
    pub id: i32,
    pub name: String,
}

/// Everything in the four pages. Entries are in the player's order: the
/// visible ones first (in their order), then the inactive ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Menus {
    pub categories: Vec<Entry>,
    pub sorts: Vec<Entry>,
    /// The sort option shown as the default right-hand column (`None`:
    /// "Not specified").
    pub right_column: Option<i32>,
    pub colors: Vec<ColorName>,
}

// Menu kinds Rekordbox greys out (can't be switched off).
const LOCKED_CATEGORIES: [i32; 5] = [131, 132, 149, 145, 144];
const LOCKED_SORTS: [i32; 2] = [161, 162];

fn clean(name: &str) -> String {
    name.replace(['\u{FFFA}', '\u{FFFB}'], "")
}

/// Open a snapshot of the stick's database (with its write log, which may
/// hold changes Rekordbox hasn't merged yet) in `dir`.
fn open_snapshot(stick: &Path, dir: &Path) -> Result<OneLibrary> {
    let from = stick.join(DB);
    if !from.is_file() {
        return Err(Error::NotFound(from));
    }
    for suffix in ["", "-wal", "-shm"] {
        let mut name = from.clone().into_os_string();
        name.push(suffix);
        let src = std::path::PathBuf::from(name);
        if src.is_file() {
            let mut to = dir.join("exportLibrary.db").into_os_string();
            to.push(suffix);
            std::fs::copy(&src, to)?;
        }
    }
    Ok(OneLibrary::new(dir.join("exportLibrary.db"))?)
}

fn ordered(mut rows: Vec<(i32, i32, bool, String, i32)>, locked: &[i32]) -> Vec<Entry> {
    // (id, seq, visible, name, kind)
    rows.sort_by_key(|r| (!r.2, if r.2 { r.1 } else { r.0 }, r.0));
    rows.into_iter()
        .map(|(id, _, visible, name, kind)| Entry {
            id,
            name,
            visible,
            locked: locked.contains(&kind),
        })
        .collect()
}

/// Read the menus of the stick mounted at `stick`.
pub fn read(stick: &Path) -> Result<Menus> {
    let tmp = tempfile::tempdir()?;
    let db = open_snapshot(stick, tmp.path())?;
    let items: std::collections::HashMap<i32, (String, i32)> = db
        .get_menu_items()?
        .into_iter()
        .map(|m| (m.id, (clean(&m.name), m.kind)))
        .collect();
    let info = |menu: i32| items.get(&menu).cloned().unwrap_or_default();
    let categories = ordered(
        db.get_categories()?
            .into_iter()
            .map(|c| {
                let (name, kind) = info(c.menu_item_id);
                (c.id, c.seq, c.is_visible != 0, name, kind)
            })
            .collect(),
        &LOCKED_CATEGORIES,
    );
    let sorts_raw = db.get_sorts()?;
    let right_column = sorts_raw
        .iter()
        .find(|s| s.is_selected_as_sub_column != 0)
        .map(|s| s.id);
    let sorts = ordered(
        sorts_raw
            .into_iter()
            .map(|s| {
                let (name, kind) = info(s.menu_item_id);
                (s.id, s.seq, s.is_visible != 0, name, kind)
            })
            .collect(),
        &LOCKED_SORTS,
    );
    let mut colors: Vec<ColorName> = db
        .get_colors()?
        .into_iter()
        .map(|c| ColorName {
            id: c.id,
            name: c.name,
        })
        .collect();
    colors.sort_by_key(|c| c.id);
    Ok(Menus {
        categories,
        sorts,
        right_column,
        colors,
    })
}

// ---- the old format (export.pdb) ----

const PAGE: usize = 4096;
const CATEGORY_TABLE: u32 = 17;
const SORT_TABLE: u32 = 18;

/// Absolute byte offsets of the live rows of a table whose rows are all
/// 8 bytes (categories and sorts).
fn table_rows(data: &[u8], table: u32) -> Result<Vec<usize>> {
    let bad = |why: &str| Error::Prefs(format!("export.pdb: {why}"));
    if data.len() < PAGE * 2 || data.len() % PAGE != 0 {
        return Err(bad("unexpected size"));
    }
    let u32at = |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    // Page 0 lists the tables: (type, empty page, first page, last page).
    let count = u32at(8) as usize;
    let (mut page, last) = (0..count.min(40))
        .map(|i| 0x1c + i * 16)
        .find(|&o| o + 16 <= PAGE && u32at(o) == table)
        .map(|o| (u32at(o + 8) as usize, u32at(o + 12) as usize))
        .ok_or_else(|| bad("table missing"))?;
    let mut out = Vec::new();
    for _ in 0..4096 {
        let start = page * PAGE;
        if start + PAGE > data.len() {
            return Err(bad("page out of range"));
        }
        let p = &data[start..start + PAGE];
        let rows = p[0x18] as usize;
        // Pages of data have flag 0x24 or similar; empty ones 0x64 with 0 rows.
        for i in 0..rows {
            let (group, k) = (i / 16, i % 16);
            let base = PAGE - group * 0x24;
            let at = base
                .checked_sub(4 + 2 * (k + 1))
                .ok_or_else(|| bad("row index"))?;
            let off = u16::from_le_bytes([p[at], p[at + 1]]) as usize;
            // Presence flag of this row.
            let flags = u16::from_le_bytes([p[base - 4], p[base - 3]]);
            if flags & (1 << k) == 0 {
                continue;
            }
            if 0x28 + off + 8 > PAGE {
                return Err(bad("row out of page"));
            }
            out.push(start + 0x28 + off);
        }
        if page == last {
            break;
        }
        page = u32::from_le_bytes([p[12], p[13], p[14], p[15]]) as usize;
    }
    Ok(out)
}

fn u16at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

const COLOR_TABLE: u32 = 6;

/// Page numbers (first, last) of a table.
fn table_pages(data: &[u8], table: u32) -> Result<(usize, usize)> {
    let u32at = |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    let count = u32at(8) as usize;
    (0..count.min(40))
        .map(|i| 0x1c + i * 16)
        .find(|&o| o + 16 <= PAGE && u32at(o) == table)
        .map(|o| (u32at(o + 8) as usize, u32at(o + 12) as usize))
        .ok_or_else(|| Error::Prefs("export.pdb: table missing".into()))
}

/// Rewrite the colour names (table 6, one data page of 8 rows) in place.
/// The rows change length with the name, so the page's rows are laid out
/// again, as the stick exporter does; page header sizes follow.
fn apply_colors(data: &mut [u8], colors: &[ColorName]) -> Result<()> {
    let bad = |why: &str| Error::Prefs(format!("export.pdb: colours: {why}"));
    let (first, last) = table_pages(data, COLOR_TABLE)?;
    let page = (first..=last)
        .find(|&pg| data[pg * PAGE + 0x18] > 0)
        .ok_or_else(|| bad("no data page"))?;
    let base = page * PAGE;
    let rows = data[base + 0x18] as usize;
    if rows != colors.len() || rows > 16 {
        return Err(bad("unexpected number of colours"));
    }
    // The existing ids, in row order.
    let mut ids = Vec::new();
    for k in 0..rows {
        let at = base + PAGE - 4 - 2 * (k + 1);
        let off = u16::from_le_bytes([data[at], data[at + 1]]) as usize;
        ids.push(u8::try_from(data[base + 0x28 + off + 4]).map_err(|_| bad("row"))?);
    }
    let mut heap: Vec<u8> = Vec::new();
    let mut offsets = Vec::new();
    for id in &ids {
        let name = colors
            .iter()
            .find(|c| c.id == i32::from(*id))
            .ok_or_else(|| bad("a colour is missing"))?;
        offsets.push(heap.len() as u16);
        heap.extend(baken_export::pdb::rows::color(*id, name.name.trim()));
        while heap.len() % 4 != 0 {
            heap.push(0);
        }
    }
    let total = u16::from_le_bytes([data[base + 0x1c], data[base + 0x1d]]) as usize
        + u16::from_le_bytes([data[base + 0x1e], data[base + 0x1f]]) as usize;
    if heap.len() > total {
        return Err(bad("names too long for the page"));
    }
    // Clear the heap, lay the rows down, rewrite the index.
    data[base + 0x28..base + PAGE - 0x24].fill(0);
    data[base + 0x28..base + 0x28 + heap.len()].copy_from_slice(&heap);
    for (k, off) in offsets.iter().enumerate() {
        let at = base + PAGE - 4 - 2 * (k + 1);
        data[at..at + 2].copy_from_slice(&off.to_le_bytes());
    }
    data[base + 0x1e..base + 0x20].copy_from_slice(&(heap.len() as u16).to_le_bytes());
    data[base + 0x1c..base + 0x1e].copy_from_slice(&((total - heap.len()) as u16).to_le_bytes());
    Ok(())
}

/// Apply the menus to a copy of `export.pdb`'s bytes. Refuses (without
/// changing anything) when a table doesn't match the new format's ids.
fn apply_to_pdb(data: &mut [u8], menus: &Menus) -> Result<()> {
    let bad = |why: String| Error::Prefs(format!("export.pdb: {why}"));
    for (table, entries) in [
        (CATEGORY_TABLE, &menus.categories),
        (SORT_TABLE, &menus.sorts),
    ] {
        let rows = table_rows(data, table)?;
        let mut ids: Vec<i32> = entries.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        let mut have: Vec<i32> = rows
            .iter()
            .map(|&r| i32::from(u16at(data, r + 2)))
            .collect();
        have.sort_unstable();
        if have != ids {
            return Err(bad(format!(
                "its menu table {table} doesn't match the stick's other database ({} rows against {}); export to the stick again first",
                have.len(),
                ids.len()
            )));
        }
        for &row in &rows {
            let id = i32::from(u16at(data, row + 2));
            let order = entries.iter().position(|e| e.id == id).unwrap_or(0);
            let entry = &entries[order];
            let seq = if entry.visible {
                entries.iter().take(order + 1).filter(|e| e.visible).count() as u16
            } else {
                0
            };
            if table == CATEGORY_TABLE {
                // Bit 0 of the high byte: hidden. Position at bytes 6-7.
                let hidden = u16::from(!entry.visible);
                let c = (u16at(data, row + 4) & !0x0100) | (hidden << 8);
                data[row + 4..row + 6].copy_from_slice(&c.to_le_bytes());
                data[row + 6..row + 8].copy_from_slice(&seq.to_le_bytes());
            } else {
                let c: u16 = if entry.visible { seq << 8 } else { 1 };
                data[row + 4..row + 6].copy_from_slice(&c.to_le_bytes());
                data[row + 6..row + 8].copy_from_slice(&0u16.to_le_bytes());
            }
        }
    }
    Ok(())
}

impl Menus {
    /// The order the stick can hold: the visible entries as given, then the
    /// inactive ones by id (their order isn't kept anywhere).
    pub fn normalised(&self) -> Menus {
        let sort = |list: &[Entry]| {
            let mut out: Vec<Entry> = list.iter().filter(|e| e.visible).cloned().collect();
            let mut off: Vec<Entry> = list.iter().filter(|e| !e.visible).cloned().collect();
            off.sort_by_key(|e| e.id);
            out.extend(off);
            out
        };
        let mut colors = self.colors.clone();
        colors.sort_by_key(|c| c.id);
        Menus {
            categories: sort(&self.categories),
            sorts: sort(&self.sorts),
            right_column: self.right_column,
            colors,
        }
    }
}

/// Check `menus` against the stick's current ones: same entries, locked
/// ones still visible.
fn validate(current: &Menus, menus: &Menus) -> Result<()> {
    let same = |a: &[Entry], b: &[Entry]| {
        let mut x: Vec<i32> = a.iter().map(|e| e.id).collect();
        let mut y: Vec<i32> = b.iter().map(|e| e.id).collect();
        x.sort_unstable();
        y.sort_unstable();
        x == y
    };
    if !same(&current.categories, &menus.categories) || !same(&current.sorts, &menus.sorts) {
        return Err(Error::Prefs(
            "the menus changed since they were read".into(),
        ));
    }
    for list in [&menus.categories, &menus.sorts] {
        if let Some(e) = list.iter().find(|e| e.locked && !e.visible) {
            return Err(Error::Prefs(format!("{} can't be switched off", e.name)));
        }
    }
    if let Some(r) = menus.right_column
        && !menus.sorts.iter().any(|s| s.id == r)
    {
        return Err(Error::Prefs("unknown default column".into()));
    }
    if menus
        .colors
        .iter()
        .any(|c| c.name.trim().is_empty() || c.name.len() > 24)
    {
        return Err(Error::Prefs("colour names need 1 to 24 characters".into()));
    }
    Ok(())
}

/// Write `menus` to the stick, both formats, after checking them. The
/// caller backs the files up first (`backup_files`) and makes sure
/// Rekordbox is closed.
pub fn write(stick: &Path, menus: &Menus) -> Result<()> {
    validate(&read(stick)?, menus)?;

    // The old format first, in memory.
    let pdb_path = stick.join(PDB);
    let mut pdb = std::fs::read(&pdb_path)?;
    apply_to_pdb(&mut pdb, menus)?;
    apply_colors(&mut pdb, &menus.colors)?;

    // The new format: change a copy, then read it back.
    let tmp = tempfile::tempdir()?;
    {
        let db = open_snapshot(stick, tmp.path())?;
        for (pos, e) in menus.categories.iter().enumerate() {
            let mut row = db
                .get_category_by_id(e.id)?
                .ok_or_else(|| Error::Prefs("a category is missing".into()))?;
            row.is_visible = i32::from(e.visible);
            row.seq = if e.visible {
                menus
                    .categories
                    .iter()
                    .take(pos + 1)
                    .filter(|x| x.visible)
                    .count() as i32
            } else {
                0
            };
            db.update_category(row)?;
        }
        for (pos, e) in menus.sorts.iter().enumerate() {
            let mut row = db
                .get_sort_by_id(e.id)?
                .ok_or_else(|| Error::Prefs("a sort option is missing".into()))?;
            row.is_visible = i32::from(e.visible);
            row.seq = if e.visible {
                menus
                    .sorts
                    .iter()
                    .take(pos + 1)
                    .filter(|x| x.visible)
                    .count() as i32
            } else {
                0
            };
            row.is_selected_as_sub_column = i32::from(menus.right_column == Some(e.id));
            db.update_sort(row)?;
        }
        for c in &menus.colors {
            let mut row = db
                .get_color_by_id(c.id)?
                .ok_or_else(|| Error::Prefs("a colour is missing".into()))?;
            row.name = c.name.trim().to_string();
            db.update_color(row)?;
        }
    }
    let new_db = tmp.path().join("exportLibrary.db");
    if tmp.path().join("exportLibrary.db-wal").exists() {
        return Err(Error::Prefs(
            "the new database wasn't closed cleanly".into(),
        ));
    }
    // It must read back as what was asked for.
    let back = read_from(tmp.path())?;
    if back != menus.normalised() {
        return Err(Error::Prefs(
            "the new database doesn't read back as intended".into(),
        ));
    }

    // Both ready: swap them in (a temporary file beside each, then rename),
    // and drop the old write log, whose changes are in the new file.
    let swap = |from: &[u8], to: &Path| -> Result<()> {
        use std::io::Write;
        let mut tmp_name = to.as_os_str().to_owned();
        tmp_name.push(".opencrate-tmp");
        let tmp_path = std::path::PathBuf::from(tmp_name);
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(from)?;
        f.sync_all()?;
        std::fs::rename(&tmp_path, to)?;
        Ok(())
    };
    swap(&pdb, &pdb_path)?;
    swap(&std::fs::read(&new_db)?, &stick.join(DB))?;
    for suffix in ["-wal", "-shm"] {
        let mut name = stick.join(DB).into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }
    log::info!(
        "player settings: wrote the stick's category / sort / colour menus ({})",
        stick.display()
    );
    Ok(())
}

/// [`read`] for a folder that holds `exportLibrary.db` directly.
fn read_from(dir: &Path) -> Result<Menus> {
    let fake = tempfile::tempdir()?;
    let target = fake.path().join(DB);
    std::fs::create_dir_all(target.parent().unwrap())?;
    std::fs::copy(dir.join("exportLibrary.db"), &target)?;
    read(fake.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of a real stick's `PIONEER/rekordbox` files, from the folder
    /// named by `KRATE_STICK_FIXTURE` (which holds `PIONEER/rekordbox/`);
    /// the test is skipped without it.
    fn fixture() -> Option<tempfile::TempDir> {
        let from = std::path::PathBuf::from(std::env::var_os("KRATE_STICK_FIXTURE")?);
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("PIONEER/rekordbox");
        std::fs::create_dir_all(&to).unwrap();
        for f in ["export.pdb", "exportExt.pdb", "exportLibrary.db"] {
            std::fs::copy(from.join("PIONEER/rekordbox").join(f), to.join(f)).unwrap();
        }
        Some(tmp)
    }

    #[test]
    fn writing_the_menus_as_they_are_changes_nothing() {
        let Some(stick) = fixture() else { return };
        let before_pdb = std::fs::read(stick.path().join(PDB)).unwrap();
        let menus = read(stick.path()).unwrap();
        write(stick.path(), &menus).unwrap();
        assert_eq!(std::fs::read(stick.path().join(PDB)).unwrap(), before_pdb);
        assert_eq!(read(stick.path()).unwrap(), menus);
    }

    #[test]
    fn a_changed_order_reads_back_in_both_formats() {
        let Some(stick) = fixture() else { return };
        let mut menus = read(stick.path()).unwrap();
        // Genre on (last), Date Added off, Album before Artist.
        let genre = menus
            .categories
            .iter()
            .position(|c| c.name == "GENRE")
            .unwrap();
        let mut g = menus.categories.remove(genre);
        g.visible = true;
        let last_visible = menus.categories.iter().rposition(|c| c.visible).unwrap();
        menus.categories.insert(last_visible + 1, g);
        let date = menus
            .categories
            .iter()
            .position(|c| c.name == "DATE ADDED")
            .unwrap();
        menus.categories[date].visible = false;
        let album = menus
            .categories
            .iter()
            .position(|c| c.name == "ALBUM")
            .unwrap();
        let a = menus.categories.remove(album);
        menus.categories.insert(0, a);
        menus.right_column = menus.sorts.iter().find(|s| s.name == "BPM").map(|s| s.id);
        menus.colors[0].name = "Hot Pink".into();
        write(stick.path(), &menus).unwrap();
        let back = read(stick.path()).unwrap();
        assert_eq!(
            back.categories
                .iter()
                .filter(|c| c.visible)
                .map(|c| c.name.as_str())
                .next(),
            Some("ALBUM")
        );
        assert_eq!(back, menus.normalised());
        // The old format agrees: its ids and positions match.
        let data = std::fs::read(stick.path().join(PDB)).unwrap();
        let db = std::panic::catch_unwind(|| rekordbox_pdb::Database::from_bytes(data.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(
            db.colors.iter().map(|c| c.name.as_str()).next(),
            Some("Hot Pink")
        );
        assert_eq!(db.colors.len(), 8);
        let rows = table_rows(&data, CATEGORY_TABLE).unwrap();
        let mut visible: Vec<(u16, i32)> = rows
            .iter()
            .filter(|&&r| u16at(&data, r + 4) & 0x100 == 0)
            .map(|&r| (u16at(&data, r + 6), i32::from(u16at(&data, r + 2))))
            .collect();
        visible.sort();
        let expected: Vec<i32> = menus
            .categories
            .iter()
            .filter(|c| c.visible)
            .map(|c| c.id)
            .collect();
        assert_eq!(visible.iter().map(|v| v.1).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_damaged_menu_table_is_refused() {
        let Some(stick) = fixture() else { return };
        let menus = read(stick.path()).unwrap();
        let mut data = std::fs::read(stick.path().join(PDB)).unwrap();
        let rows = table_rows(&data, CATEGORY_TABLE).unwrap();
        // Make one row point at a category that doesn't exist.
        data[rows[0] + 2] = 0x77;
        assert!(apply_to_pdb(&mut data, &menus).is_err());
    }
}
