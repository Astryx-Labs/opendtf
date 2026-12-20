//! The Text tool's font picker as plain data: which fonts the open list
//! shows for a query, and how the keyboard moves through them. The view
//! draws it (`view_edit::font_picker`); the state applies the highlighted
//! font live to the selected text (`State::font_step`).

use std::path::{Path, PathBuf};

use crate::textart::FontEntry;

/// Recently used fonts shown above the full list when nothing is typed.
pub const RECENT_SHOWN: usize = 5;
/// Rows the open list draws at most (the rest is reached by typing).
pub const MAX_ROWS: usize = 200;

/// One row of the open list: an index into the installed fonts, and
/// whether it's in the "Recent" section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub font: usize,
    pub recent: bool,
}

/// The open list for `query`: with no query, the recent fonts (newest
/// first) then every installed font by name; otherwise every font whose
/// name contains each typed word, case-insensitive.
pub fn rows(all: &[FontEntry], recent: &[(PathBuf, u32)], query: &str) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut out = Vec::new();
    if words.is_empty() {
        for (p, f) in recent.iter().take(RECENT_SHOWN) {
            if let Some(i) = find(all, p, *f) {
                out.push(Row {
                    font: i,
                    recent: true,
                });
            }
        }
    }
    let mut hits: Vec<usize> = (0..all.len())
        .filter(|&i| {
            let n = all[i].name.to_lowercase();
            words.iter().all(|w| n.contains(w))
        })
        .collect();
    hits.sort_by(|&a, &b| {
        all[a]
            .name
            .to_lowercase()
            .cmp(&all[b].name.to_lowercase())
            .then(a.cmp(&b))
    });
    out.extend(hits.into_iter().map(|font| Row {
        font,
        recent: false,
    }));
    out.truncate(MAX_ROWS);
    out
}

/// The installed font at `path` / `face`.
pub fn find(all: &[FontEntry], path: &Path, face: u32) -> Option<usize> {
    all.iter().position(|e| e.path == path && e.face == face)
}

/// The highlight after an arrow key: `delta` rows down (negative = up),
/// clamped to the list. With nothing highlighted, Down starts at the top
/// and Up at the bottom. `None` for an empty list.
pub fn step(cur: Option<usize>, len: usize, delta: i32) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len as i64 - 1;
    let next = match cur {
        Some(c) => (c as i64 + delta as i64).clamp(0, last),
        None if delta < 0 => last,
        None => 0,
    };
    Some(next as usize)
}

/// The row showing the current font: in the full list when it's there
/// (so Up/Down continue from it), else in "Recent".
pub fn current_row(
    rows: &[Row],
    all: &[FontEntry],
    path: Option<&Path>,
    face: u32,
) -> Option<usize> {
    let i = find(all, path?, face)?;
    rows.iter()
        .position(|r| r.font == i && !r.recent)
        .or_else(|| rows.iter().position(|r| r.font == i))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Vec<FontEntry> {
        [
            "Times New Roman",
            "Arial Bold",
            "arial",
            "Georgia",
            "Arial Black",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| FontEntry {
            name: n.to_string(),
            path: PathBuf::from(format!("/f/{i}.ttf")),
            face: 0,
        })
        .collect()
    }

    #[test]
    fn no_query_lists_recent_first_then_everything_by_name() {
        let all = fonts();
        let recent = vec![
            (PathBuf::from("/f/3.ttf"), 0),
            (PathBuf::from("/gone.ttf"), 0),
        ];
        let r = rows(&all, &recent, "");
        assert_eq!(
            r[0],
            Row {
                font: 3,
                recent: true
            },
            "Georgia, recent"
        );
        let names: Vec<&str> = r[1..].iter().map(|r| all[r.font].name.as_str()).collect();
        assert_eq!(
            names,
            [
                "arial",
                "Arial Black",
                "Arial Bold",
                "Georgia",
                "Times New Roman"
            ]
        );
    }

    #[test]
    fn typing_filters_by_every_word_case_insensitively() {
        let all = fonts();
        let names = |q: &str| -> Vec<String> {
            rows(&all, &[(PathBuf::from("/f/3.ttf"), 0)], q)
                .iter()
                .map(|r| all[r.font].name.clone())
                .collect()
        };
        assert_eq!(names("ARIAL"), ["arial", "Arial Black", "Arial Bold"]);
        assert_eq!(names("bold arial"), ["Arial Bold"]);
        assert!(names("comic").is_empty());
        // Recent fonts only show without a query.
        assert!(!rows(&all, &[(PathBuf::from("/f/3.ttf"), 0)], "geo")[0].recent);
    }

    #[test]
    fn arrows_move_and_clamp() {
        assert_eq!(step(None, 5, 1), Some(0));
        assert_eq!(step(None, 5, -1), Some(4));
        assert_eq!(step(Some(2), 5, 1), Some(3));
        assert_eq!(step(Some(4), 5, 1), Some(4));
        assert_eq!(step(Some(0), 5, -1), Some(0));
        assert_eq!(step(Some(1), 0, 1), None);
    }

    #[test]
    fn the_current_font_is_found_in_the_full_list() {
        let all = fonts();
        let recent = vec![(PathBuf::from("/f/1.ttf"), 0)];
        let r = rows(&all, &recent, "");
        let at = current_row(&r, &all, Some(Path::new("/f/1.ttf")), 0).unwrap();
        assert!(!r[at].recent && all[r[at].font].name == "Arial Bold");
        assert_eq!(current_row(&r, &all, None, 0), None);
    }
}
